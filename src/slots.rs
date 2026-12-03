//! TempleRust protocol slots: boot id, verified staging, atomic slot swaps, and state CRC-32.

use crate::crypto;

pub const SLOT_COUNT: usize = 3;

#[derive(Clone, Copy)]
pub struct SlotMeta {
    pub name: [u8; 16],
    pub name_len: usize,
    pub source_hash: [u8; 32],
    pub source_set: bool,
    pub artifact_hash: [u8; 32],
    pub artifact_set: bool,
    pub expected_len: usize,
    pub expected_hash: [u8; 32],
    pub code_len: usize,
    pub valid: bool,
    pub frame: bool,
    pub hook_ptr: usize,
    pub src: [u8; 512],
}

const EMPTY_SLOT: SlotMeta = SlotMeta {
    name: [0; 16],
    name_len: 0,
    source_hash: [0; 32],
    source_set: false,
    artifact_hash: [0; 32],
    artifact_set: false,
    expected_len: 0,
    expected_hash: [0; 32],
    code_len: 0,
    valid: false,
    frame: false,
    hook_ptr: 0,
    src: [0; 512],
};

static mut SLOTS: [SlotMeta; SLOT_COUNT] = [
    SlotMeta { valid: true, frame: true, ..EMPTY_SLOT },
    EMPTY_SLOT,
    EMPTY_SLOT,
];

static mut GENERATION: u64 = 0;
static mut BOOT_ID: u64 = 0;

pub fn init_boot_id() {
    let t = crate::llama::rdtsc();
    let mut z = t.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z = z ^ (z >> 31);
    if z == 0 { z = 1; }
    let empty_sha = crypto::sha256(b"");
    unsafe {
        BOOT_ID = z;
        SLOTS[0].name = [0; 16];
        SLOTS[0].name[..4].copy_from_slice(b"cube");
        SLOTS[0].name_len = 4;
        SLOTS[0].source_hash = empty_sha;
        SLOTS[0].source_set = true;
        SLOTS[0].artifact_hash = empty_sha;
        SLOTS[0].artifact_set = true;
        SLOTS[0].expected_len = 0;
        SLOTS[0].expected_hash = empty_sha;
        SLOTS[0].code_len = 0;
        SLOTS[0].valid = true;
        SLOTS[0].frame = true;
        SLOTS[0].hook_ptr = crate::presets::cube_frame as *const () as usize;
    }
}

pub fn boot_id() -> u64 {
    unsafe { BOOT_ID }
}

pub fn boot_hex() -> [u8; 16] {
    let id = boot_id();
    const H: &[u8; 16] = b"0123456789abcdef";
    let mut out = [0u8; 16];
    for i in 0..16 { out[i] = H[((id >> ((15 - i) * 4)) & 15) as usize]; }
    out
}

pub fn slot_generation() -> u64 { unsafe { GENERATION } }
pub fn active_index() -> usize { 0 }
pub fn staging_index() -> usize { 1 }
pub fn prev_index() -> usize { 2 }

pub fn staging_name() -> [u8; 16] { unsafe { core::ptr::read(&SLOTS[1].name) } }
pub fn staging_len() -> usize { unsafe { SLOTS[1].code_len } }
pub fn staging_valid() -> bool { unsafe { SLOTS[1].valid } }
pub fn staging_source() -> [u8; 512] { unsafe { core::ptr::read(&SLOTS[1].src) } }
pub fn staging_source_hash() -> [u8; 32] { unsafe { SLOTS[1].source_hash } }
pub fn staging_artifact_hash() -> [u8; 32] { unsafe { SLOTS[1].artifact_hash } }
pub fn staging_source_set() -> bool { unsafe { SLOTS[1].source_set } }
pub fn staging_artifact_set() -> bool { unsafe { SLOTS[1].artifact_set } }

fn hex_val(c: u8) -> Option<u8> {
    if c >= b'0' && c <= b'9' { Some(c - b'0') }
    else if c >= b'a' && c <= b'f' { Some(c - b'a' + 10) }
    else if c >= b'A' && c <= b'F' { Some(c - b'A' + 10) }
    else { None }
}

fn parse_sha_strict(hexs: &str) -> Option<[u8; 32]> {
    let eb = hexs.as_bytes();
    if eb.len() != 64 { return None; }
    let mut out = [0u8; 32];
    let mut k = 0usize;
    while k < 32 {
        let hi = hex_val(eb[k * 2])?;
        let lo = hex_val(eb[k * 2 + 1])?;
        out[k] = (hi << 4) | lo;
        k += 1;
    }
    Some(out)
}

fn valid_slot_name(name: &str) -> bool {
    let nb = name.as_bytes();
    if nb.is_empty() || nb.len() > 16 { return false; }
    for &b in nb {
        let ok = b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.';
        if !ok { return false; }
    }
    true
}

fn name_eq_bytes(stored: &[u8; 16], stored_len: usize, name: &str) -> bool {
    let nb = name.as_bytes();
    if nb.is_empty() || nb.len() != stored_len || nb.len() > 16 { return false; }
    let mut i = 0usize;
    while i < nb.len() {
        if stored[i] != nb[i] { return false; }
        i += 1;
    }
    true
}

pub fn staging_valid_for(name: &str) -> bool {
    let s = unsafe { core::ptr::read(&SLOTS[1]) };
    s.valid && name_eq_bytes(&s.name, s.name_len, name)
}

/// Returns `(hook_ptr, name, name_len)` when `SLOTS[0]` holds a promoted JIT program.
pub fn active_jit_slot() -> Option<(*const (), [u8; 16], usize)> {
    let s = unsafe { core::ptr::read(&SLOTS[0]) };
    if s.valid && s.code_len > 0 && s.hook_ptr != 0 {
        Some((s.hook_ptr as *const (), s.name, s.name_len))
    } else {
        None
    }
}

pub fn slot_summary(idx: usize) -> (bool, [u8; 16], usize, [u8; 16], usize) {
    if idx >= SLOT_COUNT {
        return (false, [0; 16], 0, [0; 16], 0);
    }
    let s = unsafe { core::ptr::read(&SLOTS[idx]) };
    if !s.valid {
        return (false, [0; 16], 0, [0; 16], 0);
    }
    const H: &[u8; 16] = b"0123456789abcdef";
    let mut hex16 = [0u8; 16];
    for i in 0..8 {
        hex16[i * 2] = H[(s.source_hash[i] >> 4) as usize];
        hex16[i * 2 + 1] = H[(s.source_hash[i] & 15) as usize];
    }
    (true, s.name, s.name_len, hex16, s.code_len)
}

pub fn stage_begin(name: &str, size_str: &str, sha_hex: &str) -> bool {
    if !valid_slot_name(name) || size_str.is_empty() { return false; }
    let mut exp_len: usize = 0;
    for b in size_str.bytes() {
        if b < b'0' || b > b'9' { return false; }
        exp_len = exp_len.saturating_mul(10).saturating_add((b - b'0') as usize);
    }
    if exp_len == 0 || exp_len > 512 { return false; }
    let Some(exp_hash) = parse_sha_strict(sha_hex) else { return false; };

    let s = unsafe { &mut SLOTS[1] };
    let nb = name.as_bytes();
    let mut nm = [0u8; 16];
    nm[..nb.len()].copy_from_slice(nb);
    s.name = nm;
    s.name_len = nb.len();
    s.src = [0u8; 512];
    s.code_len = 0;
    s.expected_len = exp_len;
    s.expected_hash = exp_hash;
    s.source_set = true;
    s.valid = false;
    s.frame = true;
    s.hook_ptr = 0;
    let empty_sha = crypto::sha256(&[]);
    s.source_hash = empty_sha;
    s.artifact_hash = empty_sha;
    s.artifact_set = false;
    true
}

pub fn stage_data(name: &str, offset: u32, hexs: &str) -> bool {
    let s = unsafe { &mut SLOTS[1] };
    if !s.source_set || s.valid { return false; }
    if !name_eq_bytes(&s.name, s.name_len, name) { return false; }
    let off = offset as usize;
    if off != s.code_len { return false; }
    if hexs.is_empty() || hexs.len() % 2 != 0 || hexs.len() > 384 { return false; }
    let chunk_len = hexs.len() / 2;
    if off + chunk_len > s.expected_len || off + chunk_len > 512 { return false; }
    let hb = hexs.as_bytes();
    let mut tmp = [0u8; 192];
    let mut k = 0usize;
    while k < chunk_len {
        let Some(hi) = hex_val(hb[k * 2]) else { s.source_set = false; s.valid = false; return false; };
        let Some(lo) = hex_val(hb[k * 2 + 1]) else { s.source_set = false; s.valid = false; return false; };
        tmp[k] = (hi << 4) | lo;
        k += 1;
    }
    s.src[off..off + chunk_len].copy_from_slice(&tmp[..chunk_len]);
    let newlen = off + chunk_len;
    let mut j = newlen;
    while j < 512 { s.src[j] = 0; j += 1; }
    s.code_len = newlen;
    true
}

pub fn stage_commit(name: &str) -> bool {
    let s = unsafe { &mut SLOTS[1] };
    if !s.source_set || s.valid { return false; }
    if !name_eq_bytes(&s.name, s.name_len, name) { return false; }
    if s.code_len == 0 || s.code_len != s.expected_len {
        s.valid = false;
        return false;
    }
    let h = crypto::sha256(&s.src[..s.code_len]);
    if h != s.expected_hash {
        s.valid = false;
        return false;
    }
    s.source_hash = h;
    s.artifact_hash = h;
    s.artifact_set = true;
    s.valid = true;
    true
}

pub fn promote_staging(name: &str, expected_hex: &str) -> bool {
    let Some(exp_sha) = parse_sha_strict(expected_hex) else { return false; };
    let mut s = unsafe { core::ptr::read(&SLOTS[1]) };
    if !s.valid || !name_eq_bytes(&s.name, s.name_len, name) { return false; }
    let sh = crypto::sha256(&s.src[..s.code_len]);
    if sh != exp_sha || sh != s.expected_hash { return false; }
    let Ok(src_str) = core::str::from_utf8(&s.src[..s.code_len]) else { return false; };
    let old_act = unsafe { core::ptr::read(&SLOTS[0]) };
    let Some((new_ptr, _compiled_len)) = crate::jit::compile_frame_slot(src_str, old_act.hook_ptr as *const ()) else {
        return false;
    };
    s.source_hash = sh;
    s.artifact_hash = sh;
    s.hook_ptr = new_ptr as usize;
    unsafe {
        SLOTS[0] = s;
        SLOTS[2] = old_act;
        crate::hooks::set_frame(new_ptr);
        GENERATION = GENERATION.wrapping_add(1);
    }
    true
}

pub fn revert_to_prev(expected_active_hex: &str, expected_prev_hex: &str) -> bool {
    let Some(exp_act) = parse_sha_strict(expected_active_hex) else { return false; };
    let Some(exp_prev) = parse_sha_strict(expected_prev_hex) else { return false; };
    let act = unsafe { core::ptr::read(&SLOTS[0]) };
    let prev = unsafe { core::ptr::read(&SLOTS[2]) };
    if !prev.valid { return false; }
    let cur_sha = crypto::sha256(&act.src[..act.code_len]);
    if cur_sha != exp_act { return false; }
    let prev_sha = crypto::sha256(&prev.src[..prev.code_len]);
    if prev_sha != exp_prev { return false; }
    let restore_ptr = if prev.code_len == 0 || prev.hook_ptr == 0 {
        crate::presets::cube_frame as *const ()
    } else {
        prev.hook_ptr as *const ()
    };
    unsafe {
        SLOTS[0] = prev;
        SLOTS[2] = act;
        crate::hooks::set_frame(restore_ptr);
        GENERATION = GENERATION.wrapping_add(1);
    }
    true
}

fn append_slot_bytes(buf: &mut [u8], n: &mut usize, idx: usize) {
    fn put(buf: &mut [u8], n: &mut usize, data: &[u8]) {
        let take = data.len().min(buf.len().saturating_sub(*n));
        if take > 0 {
            buf[*n..*n + take].copy_from_slice(&data[..take]);
            *n += take;
        }
    }
    let s = unsafe { core::ptr::read(&SLOTS[idx]) };
    put(buf, n, &[if s.valid { 1 } else { 0 }, if s.frame { 1 } else { 0 }]);
    put(buf, n, &(s.name_len as u64).to_le_bytes());
    put(buf, n, &s.name);
    put(buf, n, &(s.code_len as u64).to_le_bytes());
    put(buf, n, &s.source_hash);
    put(buf, n, &(s.hook_ptr as u64).to_le_bytes());
}

/// Full SHA-256 digest over the enumerated kernel state fingerprint (10,708 bytes).
///
/// Covered (see docs/MILESTONE-3.md and docs/MILESTONE-5.md for the exact byte layout):
///   SCRATCH[0..8], skill names/lengths/frame flags, SKILL_PAGE (4096B),
///   JIT_PAGE persistent slots 1..=3 (6144B), ON_FRAME and CUSTOM_CMD pointers,
///   slot_generation, SLOTS[0] (active) and SLOTS[2] (prev) metadata,
///   and the right-pane console cursor (col, row, origin_col, origin_row).
///
/// Excluded: left canvas pixels and right-pane text (huge + already covered by
/// framebuffer_crc), SLOTS[1] (staging, intentionally mutable during bench),
/// JIT_PAGE slot 0 / SLOT_ONEOFF (rewritten on every bench run), and all memory
/// outside these enumerated structures. This is a fingerprint of listed
/// components, NOT a whole-machine integrity proof.
pub fn kernel_state_digest() -> [u8; 32] {
    let mut buf = [0u8; 12288];
    let mut n = 0usize;
    crate::jit::append_state_bytes(&mut buf, &mut n);
    let (on_frame, custom_cmd) = crate::hooks::raw_ptrs();
    append_u64(&mut buf, &mut n, on_frame as u64);
    append_u64(&mut buf, &mut n, custom_cmd as u64);
    append_u64(&mut buf, &mut n, slot_generation());
    append_slot_bytes(&mut buf, &mut n, 0);
    append_slot_bytes(&mut buf, &mut n, 2);
    let (col, row, ocol, orow) = crate::console::cursor_state();
    append_u64(&mut buf, &mut n, col as u64);
    append_u64(&mut buf, &mut n, row as u64);
    append_u64(&mut buf, &mut n, ocol as u64);
    append_u64(&mut buf, &mut n, orow as u64);
    crypto::sha256(&buf[..n])
}

fn append_u64(buf: &mut [u8], n: &mut usize, v: u64) {
    let take = 8usize.min(buf.len().saturating_sub(*n));
    if take > 0 {
        buf[*n..*n + take].copy_from_slice(&v.to_le_bytes()[..take]);
        *n += take;
    }
}

/// 64-bit wire prefix of `kernel_state_digest()` (16 hex chars).
pub fn kernel_state_digest_hex16() -> [u8; 16] {
    crypto::digest_prefix_hex16(&kernel_state_digest())
}
