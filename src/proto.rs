//! TempleRust COM1 protocol v1: `@TH1 <seq> <command> <args...>` ->
//! `@TR1 <seq> <status> <type> <payload> <crc32>\n`.
//! Kernel reports facts. Host owns all decisions.

use crate::crypto;
use crate::serial;

const MAX_FRAME: usize = 512;

fn put_str(buf: &mut [u8; 512], n: &mut usize, s: &str) {
    for c in s.bytes() {
        if *n >= buf.len() { break; }
        buf[*n] = c;
        *n += 1;
    }
}

fn put_bytes(buf: &mut [u8; 512], n: &mut usize, b: &[u8]) {
    for &c in b {
        if *n >= buf.len() { break; }
        buf[*n] = c;
        *n += 1;
    }
}

fn put_u64(buf: &mut [u8; 512], n: &mut usize, v: u64) {
    let mut tmp = [0u8; 20];
    let mut t = 0usize;
    let mut x = v;
    if x == 0 { tmp[t] = b'0'; t += 1; }
    while x > 0 { tmp[t] = b'0' + ((x % 10) as u8); t += 1; x /= 10; }
    let mut ci = t;
    while ci > 0 {
        if *n >= buf.len() { break; }
        buf[*n] = tmp[ci - 1];
        *n += 1;
        ci -= 1;
    }
}

fn put_i64(buf: &mut [u8; 512], n: &mut usize, v: i64) {
    if v < 0 {
        put_str(buf, n, "-");
        put_u64(buf, n, (v as u64).wrapping_neg());
    } else {
        put_u64(buf, n, v as u64);
    }
}

fn append_kv(buf: &mut [u8; 512], n: &mut usize, key: &str, val: &str) {
    put_str(buf, n, key);
    put_str(buf, n, "=");
    put_str(buf, n, val);
}

fn dec_digits(mut v: u64) -> usize {
    let mut d = 1usize;
    while v >= 10 { v /= 10; d += 1; }
    d
}

// "@TR1 " (5) + seq_digits + (" OK " = 4 | " ERR " = 5) + rtype.len()
// + " " (1) + payload + " " (1) + crc32 (8) + "\n" (1)
fn payload_budget(seq: u32, ok: bool, rtype: &str) -> usize {
    let status_len = if ok { 4 } else { 5 };
    MAX_FRAME.saturating_sub(5 + dec_digits(seq as u64) + status_len + rtype.len() + 1 + 1 + 8 + 1)
}

pub fn respond(seq: u32, ok: bool, rtype: &str, payload: &[u8]) {
    if payload.len() > payload_budget(seq, ok, rtype) {
        emit_frame(seq, false, "ERROR", b"code=FRAME_TOO_LONG");
        return;
    }
    emit_frame(seq, ok, rtype, payload);
}

fn emit_frame(seq: u32, ok: bool, rtype: &str, payload: &[u8]) {
    let mut buf = [0u8; MAX_FRAME];
    let mut n = 0usize;
    put_str(&mut buf, &mut n, "@TR1 ");
    put_u64(&mut buf, &mut n, seq as u64);
    put_str(&mut buf, &mut n, if ok { " OK " } else { " ERR " });
    put_str(&mut buf, &mut n, rtype);
    put_str(&mut buf, &mut n, " ");
    let pl = core::str::from_utf8(payload).unwrap_or("");
    let pb = pl.as_bytes();
    let mut i = 0usize;
    while i < pb.len() && n < MAX_FRAME - 10 {
        buf[n] = pb[i];
        n += 1;
        i += 1;
    }
    if n + 10 > MAX_FRAME { return; }
    let crc = crypto::crc32(&buf[..n]);
    put_str(&mut buf, &mut n, " ");
    let h = crypto::hex8(crc);
    for &c in h.iter() { if n + 1 > MAX_FRAME { return; } buf[n] = c; n += 1; }
    buf[n] = b'\n';
    if let Ok(l) = core::str::from_utf8(&buf[..n + 1]) { serial::puts(l); }
}

fn put_slot_fields(buf: &mut [u8; 512], n: &mut usize, prefix_name: &str, prefix_hash: &str, idx: usize) {
    let (valid, nm, nm_len, h16, _clen) = crate::slots::slot_summary(idx);
    put_str(buf, n, " ");
    put_str(buf, n, prefix_name);
    put_str(buf, n, "=");
    if valid && nm_len > 0 {
        put_bytes(buf, n, &nm[..nm_len]);
    } else {
        put_str(buf, n, "-");
    }
    put_str(buf, n, " ");
    put_str(buf, n, prefix_hash);
    put_str(buf, n, "=");
    if valid {
        put_bytes(buf, n, &h16);
    } else {
        put_str(buf, n, "-");
    }
}

pub fn respond_state(seq: u32) {
    let tick = crate::shell::tick_count();
    let crc = crate::console::left_canvas_crc32();
    let sc1 = crate::slots::kernel_state_digest();
    let sc2 = crate::slots::kernel_state_digest();
    let (_, _, _, _, act_code_len) = crate::slots::slot_summary(0);
    let mut buf = [0u8; 512];
    let mut n = 0usize;
    put_str(&mut buf, &mut n, "kernel_version=0.6 boot_id=");
    let bh = crate::slots::boot_hex();
    put_bytes(&mut buf, &mut n, &bh);
    put_str(&mut buf, &mut n, " tick=");
    put_u64(&mut buf, &mut n, tick);
    put_str(&mut buf, &mut n, if act_code_len == 0 { " active_hook=cube" } else { " active_hook=jit" });
    put_slot_fields(&mut buf, &mut n, "active_name", "active_hash", 0);
    put_slot_fields(&mut buf, &mut n, "staging_name", "staging_hash", 1);
    put_slot_fields(&mut buf, &mut n, "prev_name", "prev_hash", 2);
    put_str(&mut buf, &mut n, " cycle_counter=0 cycle_source=rdtsc_qemu framebuffer_width=1280 framebuffer_height=720 framebuffer_crc=");
    let ch = crypto::hex8(crc);
    put_bytes(&mut buf, &mut n, &ch);
    put_str(&mut buf, &mut n, " slot_generation=");
    put_u64(&mut buf, &mut n, crate::slots::slot_generation());
    put_str(&mut buf, &mut n, " state_crc=");
    let sh = crypto::digest_prefix_hex16(&sc1);
    put_bytes(&mut buf, &mut n, &sh);
    put_str(&mut buf, &mut n, if sc1 == sc2 { " state_selfcheck=1" } else { " state_selfcheck=0" });
    respond(seq, true, "STATE", &buf[..n]);
}

pub fn respond_ack(seq: u32, body: &[u8]) {
    respond(seq, true, "ACK", body);
}

pub struct BenchReport<'a> {
    pub name: &'a str,
    pub requested: u32,
    pub completed: u32,
    pub failures: u32,
    pub cycles: &'a [u64],
    pub crc: u32,
    pub arg: i64,
    pub ret: i64,
    pub crc_mismatches: u32,
    pub ret_mismatches: u32,
    pub state_before: [u8; 32],
    pub state_after: [u8; 32],
}

pub fn respond_bench(seq: u32, rep: &BenchReport<'_>) {
    let boot = crate::slots::boot_hex();
    let mut buf = [0u8; 512];
    let mut m = 0usize;
    put_str(&mut buf, &mut m, "name=");
    put_str(&mut buf, &mut m, rep.name);
    put_str(&mut buf, &mut m, " hash=");
    let srcb = crate::slots::staging_source();
    let srcl = crate::slots::staging_len();
    let mut hbuf = [0u8; 64];
    let hlen = crate::crypto::sha256_hex(&srcb[..srcl], &mut hbuf);
    put_bytes(&mut buf, &mut m, &hbuf[..hlen]);
    put_str(&mut buf, &mut m, " runs_requested=");
    put_u64(&mut buf, &mut m, rep.requested as u64);
    put_str(&mut buf, &mut m, " runs_completed=");
    put_u64(&mut buf, &mut m, rep.completed as u64);
    put_str(&mut buf, &mut m, " framebuffer_crc=");
    let ch = crate::crypto::hex8(rep.crc);
    put_bytes(&mut buf, &mut m, &ch);
    put_str(&mut buf, &mut m, " failures=");
    put_u64(&mut buf, &mut m, rep.failures as u64);
    put_str(&mut buf, &mut m, " boot_id=");
    put_bytes(&mut buf, &mut m, &boot);
    put_str(&mut buf, &mut m, " slot_generation=");
    put_u64(&mut buf, &mut m, crate::slots::slot_generation());
    put_str(&mut buf, &mut m, " cycle_source=rdtsc_qemu a=");
    put_i64(&mut buf, &mut m, rep.arg);
    put_str(&mut buf, &mut m, " r=");
    put_i64(&mut buf, &mut m, rep.ret);
    put_str(&mut buf, &mut m, " cm=");
    put_u64(&mut buf, &mut m, rep.crc_mismatches as u64);
    put_str(&mut buf, &mut m, " rm=");
    put_u64(&mut buf, &mut m, rep.ret_mismatches as u64);
    put_str(&mut buf, &mut m, if rep.state_before == rep.state_after { " sok=1 s0=" } else { " sok=0 s0=" });
    let s0h = crate::crypto::digest_prefix_hex16(&rep.state_before);
    put_bytes(&mut buf, &mut m, &s0h);
    put_str(&mut buf, &mut m, " s1=");
    let s1h = crate::crypto::digest_prefix_hex16(&rep.state_after);
    put_bytes(&mut buf, &mut m, &s1h);

    // Protocol rule: a result MUST NOT be silently truncated. If the full
    // BENCH payload cannot fit in one frame, emit an explicit error instead.
    let budget = payload_budget(seq, true, "BENCH");
    let mut need_total = 0usize;
    for i in 0..rep.cycles.len() {
        // " cycles" (7) + index digits + "=" (1) + value digits
        need_total += 8 + dec_digits(i as u64) + dec_digits(rep.cycles[i]);
    }
    if m + need_total > budget {
        respond(seq, false, "ERROR", b"code=FRAME_TOO_LONG");
        return;
    }
    for i in 0..rep.cycles.len() {
        put_str(&mut buf, &mut m, " cycles");
        put_u64(&mut buf, &mut m, i as u64);
        put_str(&mut buf, &mut m, "=");
        put_u64(&mut buf, &mut m, rep.cycles[i]);
    }
    respond(seq, true, "BENCH", &buf[..m]);
}

fn parse_u32_strict(s: &str) -> Option<u32> {
    if s.is_empty() { return None; }
    let mut v: u32 = 0;
    for c in s.bytes() {
        if c < b'0' || c > b'9' { return None; }
        v = v.checked_mul(10)?.checked_add((c - b'0') as u32)?;
    }
    Some(v)
}

fn parse_i64_strict(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.is_empty() { return None; }
    let (neg, start) = if b[0] == b'-' {
        (true, 1usize)
    } else if b[0] == b'+' {
        (false, 1usize)
    } else {
        (false, 0usize)
    };
    if start >= b.len() { return None; }
    let mut v: i64 = 0;
    let mut i = start;
    while i < b.len() {
        let c = b[i];
        if c < b'0' || c > b'9' { return None; }
        let d = (c - b'0') as i64;
        v = if neg {
            v.checked_mul(10)?.checked_sub(d)?
        } else {
            v.checked_mul(10)?.checked_add(d)?
        };
        i += 1;
    }
    Some(v)
}

pub fn handle_overflow(prefix: &[u8]) {
    let Ok(s) = core::str::from_utf8(prefix) else { return; };
    if !s.starts_with("@TH1 ") { return; }
    let b = s.as_bytes();
    let mut p = 5usize;
    while p < b.len() && b[p] != b' ' { p += 1; }
    let seq = parse_u32_strict(&s[5..p]).unwrap_or(0);
    emit_frame(seq, false, "ERROR", b"code=FRAME_TOO_LONG");
}

pub fn handle(line: &str) -> bool {
    // Quiet sensory scratch update: ",scratch <idx> <val> [<idx> <val> ...]"
    if line.starts_with(",scratch ") {
        let rest = &line[9..];
        let mut parts = rest.split_whitespace();
        while let (Some(is), Some(vs)) = (parts.next(), parts.next()) {
            if let (Some(i), Some(v)) = (parse_i64_strict(is), parse_i64_strict(vs)) {
                if i >= 0 && i < 8 {
                    crate::jit::scratch_set_quiet(i as usize, v);
                }
            }
        }
        return true;
    }
    if !line.starts_with("@TH1 ") { return false; }
    let b = line.as_bytes();
    let mut p = 5usize;
    let ts = p;
    while p < b.len() && b[p] != b' ' { p += 1; }
    let Some(seq) = parse_u32_strict(&line[ts..p]) else {
        emit_frame(0, false, "ERROR", b"code=BAD_SEQ");
        return true;
    };
    if p < b.len() && b[p] == b' ' { p += 1; }
    let cs = p;
    while p < b.len() && b[p] != b' ' { p += 1; }
    let mut cb = [0u8; 24];
    let mut cn = 0usize;
    for &c in line.as_bytes()[cs..p].iter() { if cn < cb.len() { cb[cn] = c; cn += 1; } }
    let cmd = core::str::from_utf8(&cb[..cn]).unwrap_or("");
    if p < b.len() && b[p] == b' ' { p += 1; }
    let rest = if p < b.len() { &line[p..] } else { "" };

    let mut toks: [&str; 6] = ["", "", "", "", "", ""];
    let mut cnt = 0usize;
    let mut cur_start: Option<usize> = None;
    let mut i = 0usize;
    let rb = rest.as_bytes();
    while i <= rest.len() {
        let is_end = i == rest.len();
        let is_sep = !is_end && (rb[i] == b' ' || rb[i] == b'\t');
        if !is_end && !is_sep {
            if cur_start.is_none() { cur_start = Some(i); }
            i += 1;
            continue;
        }
        if let Some(s) = cur_start.take() {
            if cnt < 6 { toks[cnt] = &rest[s..i]; }
            cnt += 1;
        }
        if is_end { break; }
        i += 1;
    }
    let arg1 = if cnt > 0 { toks[0] } else { "" };
    let arg2 = if cnt > 1 { toks[1] } else { "" };
    let arg3 = if cnt > 2 { toks[2] } else { "" };

    match cmd {
        "state" => respond_state(seq),
        "reset_scratch" => {
            crate::jit::reset_scratch();
            let zero = crate::jit::scratch_is_zero();
            let sc1 = crate::slots::kernel_state_digest();
            let sc2 = crate::slots::kernel_state_digest();
            let mut buf = [0u8; 512];
            let mut n = 0usize;
            put_str(&mut buf, &mut n, if zero { "op=reset_scratch scratch_zero=1 state_crc=" } else { "op=reset_scratch scratch_zero=0 state_crc=" });
            let sh = crypto::digest_prefix_hex16(&sc1);
            put_bytes(&mut buf, &mut n, &sh);
            put_str(&mut buf, &mut n, if sc1 == sc2 { " state_selfcheck=1" } else { " state_selfcheck=0" });
            respond_ack(seq, &buf[..n]);
        }
        "stage_begin" => {
            let mut buf = [0u8; 512];
            let mut n = 0usize;
            if crate::slots::stage_begin(arg1, arg2, arg3) {
                append_kv(&mut buf, &mut n, "op", "stage_begin");
                put_str(&mut buf, &mut n, " ");
                append_kv(&mut buf, &mut n, "name", arg1);
                put_str(&mut buf, &mut n, " ");
                append_kv(&mut buf, &mut n, "size", arg2);
                put_str(&mut buf, &mut n, " ");
                append_kv(&mut buf, &mut n, "sha", arg3);
                respond_ack(seq, &buf[..n]);
            } else {
                respond(seq, false, "ERROR", b"code=STAGE_FAIL");
            }
        }
        "stage_data" => {
            let ok = match parse_u32_strict(arg2) {
                Some(off) => crate::slots::stage_data(arg1, off, arg3),
                None => false,
            };
            let mut buf = [0u8; 512];
            let mut n = 0usize;
            if ok {
                append_kv(&mut buf, &mut n, "op", "stage_data");
                put_str(&mut buf, &mut n, " ");
                append_kv(&mut buf, &mut n, "name", arg1);
                put_str(&mut buf, &mut n, " ");
                append_kv(&mut buf, &mut n, "offset", arg2);
                put_str(&mut buf, &mut n, " bytes=");
                put_u64(&mut buf, &mut n, (arg3.len() / 2) as u64);
                respond_ack(seq, &buf[..n]);
            } else {
                respond(seq, false, "ERROR", b"code=STAGE_FAIL");
            }
        }
        "stage_commit" => {
            let mut buf = [0u8; 512];
            let mut n = 0usize;
            if crate::slots::stage_commit(arg1) {
                let srcb = crate::slots::staging_source();
                let srcl = crate::slots::staging_len();
                let mut hbuf = [0u8; 64];
                let hlen = crypto::sha256_hex(&srcb[..srcl], &mut hbuf);
                append_kv(&mut buf, &mut n, "op", "stage_commit");
                put_str(&mut buf, &mut n, " ");
                append_kv(&mut buf, &mut n, "name", arg1);
                put_str(&mut buf, &mut n, " size=");
                put_u64(&mut buf, &mut n, srcl as u64);
                put_str(&mut buf, &mut n, " sha=");
                put_bytes(&mut buf, &mut n, &hbuf[..hlen]);
                respond_ack(seq, &buf[..n]);
            } else {
                respond(seq, false, "ERROR", b"code=STAGE_FAIL");
            }
        }
        "bench" => {
            let Some(v) = parse_u32_strict(arg2) else {
                respond(seq, false, "ERROR", b"code=BAD_N");
                return true;
            };
            if v == 0 || v > 101 {
                respond(seq, false, "ERROR", b"code=BAD_N");
                return true;
            }
            let bench_arg: i64 = if cnt <= 2 || arg3.is_empty() {
                0
            } else if let Some(a) = parse_i64_strict(arg3) {
                a
            } else {
                respond(seq, false, "ERROR", b"code=BAD_ARG");
                return true;
            };
            if cnt > 3 {
                respond(seq, false, "ERROR", b"code=BAD_ARG");
                return true;
            }
            if !crate::slots::staging_valid_for(arg1) {
                respond(seq, false, "ERROR", b"code=NO_STAGED");
                return true;
            }
            let srcb = crate::slots::staging_source();
            let srcl = crate::slots::staging_len();
            let Ok(src) = core::str::from_utf8(&srcb[..srcl]) else {
                respond(seq, false, "ERROR", b"code=BAD_SOURCE");
                return true;
            };
            let mut cycles = [0u64; 101];
            let mut completed: u32 = 0;
            let mut first_crc: u32 = 0;
            let mut first_ret: i64 = 0;
            let mut crc_mismatches: u32 = 0;
            let mut ret_mismatches: u32 = 0;
            let state_before = crate::slots::kernel_state_digest();
            for _ in 0..v as usize {
                if let Some((c, r)) = crate::jit::bench_source(src, bench_arg) {
                    let run_crc = crate::console::left_canvas_crc32();
                    if completed == 0 {
                        first_crc = run_crc;
                        first_ret = r;
                    } else {
                        if run_crc != first_crc { crc_mismatches += 1; }
                        if r != first_ret { ret_mismatches += 1; }
                    }
                    cycles[completed as usize] = c;
                    completed += 1;
                } else {
                    break;
                }
            }
            let state_after = crate::slots::kernel_state_digest();
            let failures = v.saturating_sub(completed);
            let rep = BenchReport {
                name: arg1,
                requested: v,
                completed,
                failures,
                cycles: &cycles[..completed as usize],
                crc: first_crc,
                arg: bench_arg,
                ret: first_ret,
                crc_mismatches,
                ret_mismatches,
                state_before,
                state_after,
            };
            respond_bench(seq, &rep);
        }
        "promote" => {
            let mut buf = [0u8; 512];
            let mut n = 0usize;
            if crate::slots::promote_staging(arg1, arg2) {
                append_kv(&mut buf, &mut n, "op", "promote");
                put_str(&mut buf, &mut n, " ");
                append_kv(&mut buf, &mut n, "name", arg1);
                put_str(&mut buf, &mut n, " ");
                append_kv(&mut buf, &mut n, "expected_sha", arg2);
                put_str(&mut buf, &mut n, " slot_generation=");
                put_u64(&mut buf, &mut n, crate::slots::slot_generation());
                respond_ack(seq, &buf[..n]);
            } else {
                respond(seq, false, "ERROR", b"code=PROMOTE_FAIL");
            }
        }
        "revert" => {
            let mut buf = [0u8; 512];
            let mut n = 0usize;
            if crate::slots::revert_to_prev(arg1, arg2) {
                append_kv(&mut buf, &mut n, "op", "revert");
                put_str(&mut buf, &mut n, " ");
                append_kv(&mut buf, &mut n, "expected_active", arg1);
                put_str(&mut buf, &mut n, " ");
                append_kv(&mut buf, &mut n, "expected_prev", arg2);
                put_str(&mut buf, &mut n, " slot_generation=");
                put_u64(&mut buf, &mut n, crate::slots::slot_generation());
                respond_ack(seq, &buf[..n]);
            } else {
                respond(seq, false, "ERROR", b"code=REVERT_FAIL");
            }
        }
        _ => respond(seq, false, "ERROR", b"code=NOT_IMPLEMENTED"),
    }
    true
}
