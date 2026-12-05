//! Standalone overnight fly logger — pure Rust port of tools/overnight_logger.py.
//!
//! Same CLI: `overnight_logger [hours] [interval_secs] [socket]`.
//! Talks to the TempleRust COM1 Unix socket, writes the same 14-column CSV,
//! and prints the same `[OVERNIGHT]` lines as the Python tool.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

/// Python `parse_hex`: strip an optional 0x prefix, try hex, then decimal, else 0.
fn parse_hex(val: &str) -> i64 {
    let mut v = val.trim();
    if let Some(rest) = v.strip_prefix("0x").or_else(|| v.strip_prefix("0X")) {
        v = rest;
    }
    if let Ok(n) = i64::from_str_radix(v, 16) {
        return n;
    }
    v.parse::<i64>().unwrap_or(0)
}

fn mood_code(v: &str) -> i64 {
    match v {
        "calm" => 0,
        "alert" => 2,
        "drowsy" => 3,
        _ => 1, // curious + unknown
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct FlyStatus {
    tick: i64,
    x: i64,
    y: i64,
    tx: i64,
    ty: i64,
    mood: i64,
    energy: i64,
    crc: i64,
}

fn parse_status(text: &str) -> FlyStatus {
    let mut s = FlyStatus::default();
    for line in text.lines() {
        let line = line.trim();
        if !line.starts_with("[FLY] on=") {
            continue;
        }
        for tok in line.split_whitespace() {
            if let Some(v) = tok.strip_prefix("x=") {
                s.x = parse_hex(v);
            } else if let Some(v) = tok.strip_prefix("y=") {
                s.y = parse_hex(v);
            } else if let Some(v) = tok.strip_prefix("tx=") {
                s.tx = parse_hex(v);
            } else if let Some(v) = tok.strip_prefix("ty=") {
                s.ty = parse_hex(v);
            } else if let Some(v) = tok.strip_prefix("tick=") {
                s.tick = parse_hex(v);
            } else if let Some(v) = tok.strip_prefix("energy=") {
                s.energy = parse_hex(v);
            } else if let Some(v) = tok.strip_prefix("crc=") {
                // The Python tool defends against a double-prefix from the guest.
                s.crc = parse_hex(&v.replace("0x0x", "0x"));
            } else if let Some(v) = tok.strip_prefix("mood=") {
                s.mood = mood_code(v);
            }
        }
    }
    s
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct FlySense {
    tsc_delta: i64,
    luma: i64,
    motion: i64,
    serial: i64,
}

fn parse_sense(text: &str) -> FlySense {
    let mut s = FlySense::default();
    for line in text.lines() {
        let line = line.trim();
        if !line.starts_with("[FLY] sense") {
            continue;
        }
        for tok in line.split_whitespace() {
            let (key, v) = match tok.split_once('=') {
                Some(kv) => kv,
                None => continue,
            };
            match key {
                "tsc_delta" => s.tsc_delta = parse_hex(v),
                "luma" => s.luma = parse_hex(v),
                "motion" => s.motion = parse_hex(v),
                "serial" => s.serial = parse_hex(v),
                _ => {}
            }
        }
    }
    s
}

fn csv_field(v: &str) -> String {
    if v.contains(',') || v.contains('"') || v.contains('\n') || v.contains('\r') {
        format!("\"{}\"", v.replace('"', "\"\""))
    } else {
        v.to_string()
    }
}

fn csv_row(ts_ms: i64, st: FlyStatus, se: FlySense) -> String {
    let cols = [
        ts_ms.to_string(),
        st.tick.to_string(),
        st.x.to_string(),
        st.y.to_string(),
        st.tx.to_string(),
        st.ty.to_string(),
        st.mood.to_string(),
        st.energy.to_string(),
        se.tsc_delta.to_string(),
        se.luma.to_string(),
        se.motion.to_string(),
        se.serial.to_string(),
        st.crc.to_string(),
        String::new(), // spikes — reserved, always empty (as in the Python tool)
    ];
    cols.iter().map(|c| csv_field(c)).collect::<Vec<_>>().join(",")
}

/// Read everything currently buffered on the socket until `timeout` elapses,
/// mirroring the Python `drain()` helper (last 65536 bytes kept on overflow).
fn drain(s: &mut UnixStream, timeout: Duration) -> String {
    let _ = s.set_read_timeout(Some(timeout));
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match s.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if buf.len() > 65536 {
                    let keep = buf.split_off(buf.len() - 65536);
                    buf = keep;
                }
            }
            Err(_) => break, // timeout or any other error ends the drain
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

fn send_cmd(s: &mut UnixStream, cmd: &str) -> String {
    if s.write_all(format!("{}\n", cmd).as_bytes()).is_err() {
        return String::new();
    }
    let _ = s.flush();
    std::thread::sleep(Duration::from_millis(120));
    drain(s, Duration::from_millis(150))
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let hours: f64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(8.0);
    let interval: u64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(10);
    let sock_path = args
        .get(3)
        .cloned()
        .unwrap_or_else(|| "/tmp/temple-com1.sock".to_string());

    let ts = now_millis();
    let csv_path = format!("/tmp/fly-overnight-{}.csv", ts);
    println!(
        "[OVERNIGHT] logging to {} for {}h interval {}s socket={}",
        csv_path, hours, interval, sock_path
    );

    let mut s = match UnixStream::connect(&sock_path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("connect {}: {}", sock_path, e);
            std::process::exit(1);
        }
    };
    let _ = s.set_read_timeout(Some(Duration::from_millis(200)));
    drain(&mut s, Duration::from_millis(300));

    let start = now_secs();
    let end = start + hours * 3600.0;
    let mut samples: u64 = 0;
    let mut crc_changes: u64 = 0;
    let mut prev_crc: Option<i64> = None;

    let mut f = match std::fs::File::create(&csv_path) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("create {}: {}", csv_path, e);
            std::process::exit(1);
        }
    };
    if writeln!(
        f,
        "timestamp_ms,tick,x,y,tx,ty,mood,energy,tsc_delta,luma,motion,serial,crc,spikes"
    )
    .is_err()
    {
        eprintln!("write header {}: {}", csv_path, "I/O error");
        std::process::exit(1);
    }
    let _ = f.flush();

    while now_secs() < end {
        let status = send_cmd(&mut s, "fly status");
        let sense = send_cmd(&mut s, "fly sense");
        let st = parse_status(&status);
        let se = parse_sense(&sense);

        if let Some(prev) = prev_crc {
            if st.crc != prev {
                crc_changes += 1;
            }
        }
        prev_crc = Some(st.crc);

        let row = csv_row(now_millis(), st, se);
        if writeln!(f, "{}", row).is_err() {
            eprintln!("write row {}: I/O error", csv_path);
            break;
        }
        let _ = f.flush();
        samples += 1;

        if samples % 6 == 0 {
            let elapsed = (now_secs() - start) / 3600.0;
            println!(
                "[OVERNIGHT] {:.2}h samples={} pos=({},{}) mood={} tsc={} motion={} crc_changes={}",
                elapsed, samples, st.x, st.y, st.mood, se.tsc_delta, se.motion, crc_changes
            );
        }
        std::thread::sleep(Duration::from_secs(interval));
    }

    println!(
        "[OVERNIGHT] COMPLETE samples={} crc_changes={}",
        samples, crc_changes
    );
    println!("[OVERNIGHT] CSV: {}", csv_path);
    println!("Analyze: target/debug/tool_analyze_overnight {}", csv_path);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_hex_matches_python() {
        assert_eq!(parse_hex("0x1f"), 31);
        assert_eq!(parse_hex("0X2A"), 42);
        assert_eq!(parse_hex("17"), 23); // Python int("17", 16) == 23
        assert_eq!(parse_hex("0x0x7"), 0); // Python int("0x7",16) fails -> 0
        assert_eq!(parse_hex("garbage"), 0);
        assert_eq!(parse_hex(" -3 "), -3);
    }

    #[test]
    fn parse_status_line() {
        let text = "holy> fly status\n[FLY] on=1 x=0x12 y=0x34 tx=0x56 ty=0x78 tick=0x9a mood=alert energy=0x64 crc=0x0xDEAD\n";
        let s = parse_status(text);
        assert_eq!(
            s,
            FlyStatus {
                tick: 154,
                x: 18,
                y: 52,
                tx: 86,
                ty: 120,
                mood: 2,
                energy: 100,
                crc: 57005,
            }
        );
    }

    #[test]
    fn parse_sense_line() {
        let text = "[FLY] sense tsc_delta=0x2 luma=0x2d motion=0xc serial=0x7\n";
        let s = parse_sense(text);
        assert_eq!(s, FlySense { tsc_delta: 2, luma: 45, motion: 12, serial: 7 });
    }

    #[test]
    fn csv_schema_and_quoting() {
        assert_eq!(
            csv_row(
                1,
                FlyStatus { tick: 2, x: 3, y: 4, tx: 5, ty: 6, mood: 1, energy: 7, crc: 8 },
                FlySense { tsc_delta: 9, luma: 10, motion: 11, serial: 12 }
            ),
            "1,2,3,4,5,6,1,7,9,10,11,12,8,"
        );
        assert_eq!(csv_field("a,b"), "\"a,b\"");
        assert_eq!(csv_field("a\"b"), "\"a\"\"b\"");
    }
}
