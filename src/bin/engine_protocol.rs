//! TempleRust COM1 protocol v1 client — Rust port of engine/protocol.py.
//! @TH1 -> @TR1 framing, CRC32, sequence validation.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

pub const PROTOCOL_VERSION: &str = "TR1";
pub const MAX_LINE: usize = 512;
pub const DEFAULT_TIMEOUT: f64 = 10.0;

pub fn crc32(data: &[u8]) -> u32 {
    crate::crypto::crc32(data)
}

pub fn build_request(seq: u64, command: &str, args: &str) -> Vec<u8> {
    let mut s = format!("@TH1 {}", seq);
    s.push(' ');
    s.push_str(command);
    if !args.is_empty() {
        s.push(' ');
        s.push_str(args);
    }
    s.push('\n');
    s.into_bytes()
}

pub fn build_response(seq: u64, status: &str, rtype: &str, payload: &str) -> Vec<u8> {
    let prefix = format!("@TR1 {} {} {} {}", seq, status, rtype, payload);
    let mut out = prefix.clone().into_bytes();
    out.extend_from_slice(format!(" {:08x}\n", crc32(prefix.as_bytes())).as_bytes());
    out
}

#[derive(Debug, Clone)]
pub struct ProtocolFrame {
    pub raw: Vec<u8>,
    pub seq: u64,
    pub status: String,
    pub rtype: String,
    pub payload: String,
    pub crc32: String,
    pub crc_ok: bool,
}

pub fn parse_frame(line: &[u8]) -> Option<ProtocolFrame> {
    let mut end = line.len();
    while end > 0 && (line[end-1] == b'\r' || line[end-1] == b'\n') { end -= 1; }
    let body = &line[..end];
    if !body.starts_with(b"@TR1 ") {
        return None;
    }
    let idx = body.iter().rposition(|&b| b == b' ')?;
    if idx == 0 {
        return None;
    }
    let prefix = &body[..idx];
    let crc_hex = std::str::from_utf8(&body[idx + 1..]).ok()?;
    if crc_hex.len() != 8 {
        return None;
    }
    let expected = u32::from_str_radix(crc_hex, 16).ok()?;
    let crc_ok = expected == crc32(prefix);
    if !crc_ok {
        return None;
    }
    let text = std::str::from_utf8(body).ok()?;
    let fields: Vec<&str> = text.split(' ').collect();
    if fields.len() < 6 {
        return None;
    }
    let seq = fields[1].parse::<u64>().ok()?;
    let status = fields[2].to_string();
    let rtype = fields[3].to_string();
    let payload = fields[4..fields.len() - 1].join(" ");
    Some(ProtocolFrame {
        raw: line.to_vec(),
        seq,
        status,
        rtype,
        payload,
        crc32: crc_hex.to_string(),
        crc_ok,
    })
}

pub fn state_fields(frame: &ProtocolFrame) -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    for kv in frame.payload.split(' ') {
        if let Some((k, v)) = kv.split_once('=') {
            out.insert(k.to_string(), v.to_string());
        }
    }
    out
}

pub struct TempleClient {
    pub sock: UnixStream,
    pub buf: Vec<u8>,
    pub seq: u64,
    pub invalid_frames: u64,
    pub stale_frames: u64,
    pub timeout_count: u64,
    pub timeout: Duration,
}

impl TempleClient {
    pub fn connect(path: &str, timeout_secs: f64) -> std::io::Result<Self> {
        let sock = UnixStream::connect(path)?;
        sock.set_read_timeout(Some(Duration::from_millis(200)))?;
        let mut client = TempleClient {
            sock,
            buf: Vec::new(),
            seq: 0,
            invalid_frames: 0,
            stale_frames: 0,
            timeout_count: 0,
            timeout: Duration::from_secs_f64(timeout_secs),
        };
        client.wait_for_prompt(Duration::from_secs(15));
        client.sock.set_read_timeout(Some(client.timeout))?;
        Ok(client)
    }

    fn wait_for_prompt(&mut self, limit: Duration) {
        let start = Instant::now();
        let mut buf = Vec::new();
        while start.elapsed() < limit && !buf.windows(5).any(|w| w == b"holy>") {
            let mut tmp = [0u8; 4096];
            match self.sock.read(&mut tmp) {
                Ok(0) => break,
                Ok(n) => buf.extend_from_slice(&tmp[..n]),
                Err(_) => continue,
            }
        }
        if let Some(idx) = buf.windows(5).rposition(|w| w == b"holy>") {
            let tail = &buf[idx + 5..];
            self.buf = if tail.iter().all(|b| b.is_ascii_whitespace()) {
                Vec::new()
            } else {
                tail.to_vec()
            };
        }
    }

    pub fn set_timeout(&mut self, timeout_secs: f64) -> std::io::Result<()> {
        self.timeout = Duration::from_secs_f64(timeout_secs);
        self.sock.set_read_timeout(Some(self.timeout))
    }

    pub fn seq_counter(&mut self) -> u64 {
        self.seq += 1;
        self.seq
    }

    pub fn send(&mut self, seq: Option<u64>, command: &str, args: &str) -> Option<ProtocolFrame> {
        let seq = seq.unwrap_or_else(|| self.seq_counter());
        let deadline = Instant::now() + self.timeout;
        if self.sock.write_all(&build_request(seq, command, args)).is_err() {
            self.invalid_frames += 1;
            return None;
        }
        loop {
            let raw = match self.recv_until(deadline) {
                Ok(raw) => raw,
                Err(_) => {
                    self.invalid_frames += 1;
                    return None;
                }
            };
            let frame = match parse_frame(&raw) {
                Some(f) => f,
                None => {
                    self.invalid_frames += 1;
                    return None;
                }
            };
            if frame.seq < seq {
                self.stale_frames += 1;
                continue;
            }
            if frame.seq != seq {
                self.invalid_frames += 1;
                return None;
            }
            return Some(frame);
        }
    }

    pub fn recv_until(&mut self, deadline: Instant) -> std::io::Result<Vec<u8>> {
        loop {
            if let Some(pos) = self.buf.iter().position(|&b| b == b'\n') {
                let mut line: Vec<u8> = self.buf.drain(..=pos).collect();
                if line.starts_with(b"holy> ") {
                    line.drain(..6);
                }
                if line.starts_with(b"@TR1") {
                    return Ok(line);
                }
                continue;
            }
            if Instant::now() > deadline {
                self.timeout_count += 1;
                return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "COM1 response timeout"));
            }
            let mut tmp = [0u8; 4096];
            match self.sock.read(&mut tmp) {
                Ok(0) => return Err(std::io::Error::new(std::io::ErrorKind::ConnectionReset, "QEMU closed serial stream")),
                Ok(n) => self.buf.extend_from_slice(&tmp[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::TimedOut || e.kind() == std::io::ErrorKind::WouldBlock => {
                    self.timeout_count += 1;
                    return Err(e);
                }
                Err(e) => return Err(e),
            }
        }
    }

    pub fn recv(&mut self) -> std::io::Result<Vec<u8>> {
        self.recv_until(Instant::now() + self.timeout)
    }
}
