//! Terry Davis Arc LZW (`.Z`) decompressor, `#![no_std]`, no-alloc.
//!
//! Faithful port of TempleOS `TOSZ.CPP` (`CArcCompress`, `CArcCtrl`, `ArcEntryGet`,
//! `ArcExpandBuf`, `ArcCtrlNew`, `ExpandBuf`) with fixed tables; no `alloc::Vec`.
//!
//! Format: packed `CArcCompress`
//!   compressed_size:u64@0; expanded_size:u64@8; compression_type:u8@16; body@17;
//!   src_pos=(sizeof(CArcCompress)-1)*8 = 17*8 = 136; src_size=compressed_size*8;
//!   LSB-first bits (`Bt`/`BFieldExtDWORD`); ARC_MAX_BITS=12;
//!   CT_NONE=1, CT_7_BIT=2, CT_8_BIT=3; dictionary `CArcEntry compress[1<<12]`;
//!   `hash` chains sized `1<<ARC_MAX_BITS`; `ArcEntryGet`.
//!
//! `tosz` `ArcExpandBuf` has no `ARC_RESET` handling; this port does not invent one.
//! `tosz` allocates `expanded_size+1` and NUL-terminates; kernel output is exactly
//! `expanded_size` bytes in caller-provided `out`, no silent truncation.
//! STATUS: wired nowhere; NOT bit-exact-validated; differential testing against `tosz` required before `type .Z`.
#![no_std]

pub const ARC_MAX_BITS: usize = 12;
pub const ARC_TABLE_SIZE: usize = 1 << ARC_MAX_BITS;
pub const ARC_STACK_SIZE: usize = 1 << ARC_MAX_BITS;
pub const CT_NONE: u8 = 1;
pub const CT_7_BIT: u8 = 2;
pub const CT_8_BIT: u8 = 3;
pub const CArcCompress_HEADER: usize = 17;
pub const CARC_COMPRESS_HEADER: usize = 17;
pub const SRC_POS_BITS: usize = CARC_COMPRESS_HEADER * 8;
pub const MAX_EXPANDED_SIZE: u64 = 0x2000_0000;
pub const NIL: i32 = -1;

#[derive(Clone, Copy)]
pub struct CArcEntry {
    pub basecode: u16,
    pub ch: u8,
    // C `next`; model `hash` roots + `entry_next` links in `ArcCtrl`.
    pub next: i32,
}

impl CArcEntry {
    const EMPTY: CArcEntry = CArcEntry { basecode: 0, ch: 0, next: NIL };
}

pub struct ArcCtrl {
    pub src_pos: usize,
    pub src_size: usize,
    pub dst_pos: usize,
    pub dst_size: usize,
    pub min_bits: usize,
    pub min_table_entry: usize,
    pub cur_idx: usize,
    pub next_idx: usize,
    pub cur_bits_in_use: usize,
    pub next_bits_in_use: usize,
    pub stk_len: usize,
    pub stk_base: [u8; ARC_STACK_SIZE],
    pub free_idx: usize,
    pub free_limit: usize,
    pub saved_basecode: i32,
    pub entry_used: bool,
    pub last_ch: u8,
    pub compress: [CArcEntry; ARC_TABLE_SIZE],
    // C `hash[1<<ARC_MAX_BITS]` roots; `entry_next` links in `compress`.
    pub hash: [i32; ARC_TABLE_SIZE],
    // Host-style no-silent check; not used to alter `tosz` output on valid streams.
    pub slot_used: [bool; ARC_TABLE_SIZE],
}

// Stack bound: ArcCtrl lives on kernel stack during decompression.
// 512 KiB kernel stack (main.rs); keep this struct well below that.
const _: () = {
    // CArcEntry = 4 bytes (u16 + u8 + pad) in repr(C)? Actually Rust default layout;
    // use a conservative bound to catch accidental growth.
    assert!(core::mem::size_of::<ArcCtrl>() <= 96 * 1024);
};

impl ArcCtrl {
    pub fn new(compression_type: u8) -> Result<ArcCtrl, &'static str> {
        let min_bits = if compression_type == CT_7_BIT { 7 } else { 8 };
        let min_table_entry = 1usize << min_bits;
        let next_bits_in_use = min_bits + 1;
        let mut c = ArcCtrl {
            src_pos: SRC_POS_BITS,
            src_size: 0,
            dst_pos: 0,
            dst_size: 0,
            min_bits,
            min_table_entry,
            cur_idx: usize::MAX,
            next_idx: min_table_entry,
            cur_bits_in_use: next_bits_in_use,
            next_bits_in_use,
            stk_len: 0,
            stk_base: [0u8; ARC_STACK_SIZE],
            free_idx: min_table_entry,
            free_limit: 1usize << next_bits_in_use,
            saved_basecode: NIL,
            entry_used: true,
            last_ch: 0,
            compress: [CArcEntry::EMPTY; ARC_TABLE_SIZE],
            hash: [NIL; ARC_TABLE_SIZE],
            slot_used: [false; ARC_TABLE_SIZE],
        };
        // TOSZ: c->entry_used=TRUE; ArcEntryGet(c); c->entry_used=TRUE;
        c.arc_entry_get()?;
        c.entry_used = true;
        Ok(c)
    }

    fn hash_insert(&mut self, slot: usize, basecode: usize) {
        if slot >= ARC_TABLE_SIZE || basecode >= ARC_TABLE_SIZE { return; }
        self.compress[slot].next = self.hash[basecode];
        self.hash[basecode] = slot as i32;
        self.slot_used[slot] = true;
    }

    fn hash_remove(&mut self, slot: usize) {
        if slot >= ARC_TABLE_SIZE { return; }
        let basecode = self.compress[slot].basecode as usize;
        if basecode >= ARC_TABLE_SIZE { return; }
        let mut prev: i32 = NIL;
        let mut cur: i32 = self.hash[basecode];
        let slot_i = slot as i32;
        while cur != NIL {
            let next = self.compress[cur as usize].next;
            if cur == slot_i {
                if prev == NIL { self.hash[basecode] = next; }
                else { self.compress[prev as usize].next = next; }
                self.compress[slot].next = NIL;
                return;
            }
            prev = cur;
            cur = next;
        }
    }

    pub fn arc_entry_get(&mut self) -> Result<(), &'static str> {
        if !self.entry_used { return Ok(()); }
        self.entry_used = false;
        // cur_entry=next_entry; cur_bits_in_use=next_bits_in_use; then advance next_entry.
        self.cur_idx = self.next_idx;
        self.cur_bits_in_use = self.next_bits_in_use;
        let i = self.free_idx;
        if self.next_bits_in_use < ARC_MAX_BITS {
            self.next_idx = i;
            self.free_idx = i + 1;
            if self.free_idx == self.free_limit {
                self.next_bits_in_use += 1;
                self.free_limit = 1usize << self.next_bits_in_use;
            }
        } else {
            let mut ni = i + 1;
            if ni == self.free_limit { ni = self.min_table_entry; }
            let mut guard = 0usize;
            while ni < ARC_TABLE_SIZE && self.hash[ni] != NIL && guard < ARC_TABLE_SIZE {
                ni += 1;
                if ni == self.free_limit { ni = self.min_table_entry; }
                guard += 1;
            }
            if ni >= ARC_TABLE_SIZE || self.hash[ni] != NIL { return Err("ArcEntryGet: no free slot"); }
            self.next_idx = ni;
            self.free_idx = ni;
            // C `ArcEntryGet` removes `compress[ni]` from `hash[compress[ni].basecode]`.
            self.hash_remove(ni);
        }
        Ok(())
    }
}

#[inline]
fn bt(bit_num: usize, bit_field: &[u8]) -> usize {
    let byte = bit_num >> 3;
    if byte >= bit_field.len() { return 0; }
    ((bit_field[byte] >> (bit_num & 7)) & 1) as usize
}

pub fn bfield_ext_dword(src: &[u8], pos: &mut usize, bits: usize, src_size: usize) -> usize {
    let mut res = 0usize;
    let mut i = 0usize;
    while i < bits {
        if *pos >= src_size { break; }
        res |= bt(*pos, src) << i;
        *pos += 1;
        i += 1;
    }
    res
}

#[inline]
fn bfield_ext_dword_fn<F: FnMut(usize) -> Result<u8, &'static str>>(src: &mut F, pos: &mut usize, bits: usize, src_size: usize) -> Result<usize, &'static str> {
    let mut res = 0usize;
    let mut i = 0usize;
    while i < bits {
        if *pos >= src_size { break; }
        let byte_idx = *pos >> 3;
        let bit = (src(byte_idx)? >> (*pos & 7)) & 1;
        res |= (bit as usize) << i;
        *pos += 1;
        i += 1;
    }
    Ok(res)
}

fn read_u64_le(b: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        b[off], b[off + 1], b[off + 2], b[off + 3],
        b[off + 4], b[off + 5], b[off + 6], b[off + 7],
    ])
}

/// Stream-decompress `.Z`; no heap. `get_byte` reads compressed byte by index;
/// `emit` receives expanded bytes in order. Returns expanded byte count.
#[inline(never)]
pub fn decompress_arc_z_stream<F, E>(
    compressed_len: usize,
    get_byte: &mut F,
    emit: &mut E,
) -> Result<usize, &'static str>
where
    F: FnMut(usize) -> Result<u8, &'static str>,
    E: FnMut(u8) -> Result<(), &'static str>,
{
    if compressed_len < CARC_COMPRESS_HEADER { return Err("too short"); }
    let mut hdr = [0u8; CARC_COMPRESS_HEADER];
    let mut i = 0usize;
    while i < CARC_COMPRESS_HEADER { hdr[i] = get_byte(i)?; i += 1; }
    let compressed_size = read_u64_le(&hdr, 0);
    let expanded_size_u64 = read_u64_le(&hdr, 8);
    let compression_type = hdr[16];
    if compressed_size < CARC_COMPRESS_HEADER as u64 { return Err("bad compressed_size"); }
    if compressed_size > compressed_len as u64 { return Err("compressed_size beyond input"); }
    if expanded_size_u64 >= MAX_EXPANDED_SIZE { return Err("bad expanded_size"); }
    let expanded_size = expanded_size_u64 as usize;
    if !(CT_NONE..=CT_8_BIT).contains(&compression_type) { return Err("bad compression_type"); }

    match compression_type {
        CT_NONE => {
            let need = CARC_COMPRESS_HEADER + expanded_size;
            if compressed_len < need || compressed_size < need as u64 { return Err("CT_NONE short body"); }
            let mut j = 0usize;
            while j < expanded_size {
                emit(get_byte(CARC_COMPRESS_HEADER + j)?)?;
                j += 1;
            }
            Ok(expanded_size)
        }
        CT_7_BIT | CT_8_BIT => {
            let mut c = ArcCtrl::new(compression_type)?;
            c.src_pos = SRC_POS_BITS;
            c.src_size = compressed_size as usize * 8;
            c.dst_pos = 0;
            c.dst_size = expanded_size;
            c.stk_len = 0;

            let mut out_pos = 0usize;
            let mut lastcode = 0usize;
            let mut have_lastcode = false;

            if c.stk_len == 0 && out_pos < c.dst_size {
                if c.saved_basecode == NIL {
                    if c.src_pos + c.next_bits_in_use > c.src_size { return Err("short first code"); }
                    let mut pos = c.src_pos;
                    lastcode = bfield_ext_dword_fn(get_byte, &mut pos, c.next_bits_in_use, c.src_size)?;
                    c.src_pos = pos;
                    if lastcode >= c.min_table_entry { return Err("bad first code"); }
                    if out_pos >= c.dst_size { return Err("dst overflow"); }
                    emit(lastcode as u8)?;
                    out_pos += 1;
                    c.arc_entry_get()?;
                    c.last_ch = lastcode as u8;
                    have_lastcode = true;
                } else {
                    lastcode = c.saved_basecode as usize;
                    have_lastcode = true;
                }
            }

            while out_pos < c.dst_size && c.src_pos + c.next_bits_in_use <= c.src_size {
                let mut pos = c.src_pos;
                let basecode = bfield_ext_dword_fn(get_byte, &mut pos, c.next_bits_in_use, c.src_size)?;
                c.src_pos = pos;
                if basecode >= ARC_TABLE_SIZE { return Err("bad LZW code"); }

                if !have_lastcode { return Err("no lastcode"); }
                c.stk_len = 0;
                if c.cur_idx != usize::MAX && c.cur_idx == basecode {
                    if c.stk_len >= ARC_STACK_SIZE { return Err("LZW stack overflow"); }
                    c.stk_base[c.stk_len] = c.last_ch;
                    c.stk_len += 1;
                    let mut code = lastcode;
                    let mut guard = 0usize;
                    while code >= c.min_table_entry && guard < ARC_TABLE_SIZE {
                        if code >= ARC_TABLE_SIZE { return Err("bad LZW code"); }
                        if c.stk_len >= ARC_STACK_SIZE { return Err("LZW stack overflow"); }
                        c.stk_base[c.stk_len] = c.compress[code].ch;
                        c.stk_len += 1;
                        code = c.compress[code].basecode as usize;
                        guard += 1;
                    }
                    if guard >= ARC_TABLE_SIZE { return Err("LZW chain loop"); }
                    if c.stk_len >= ARC_STACK_SIZE { return Err("LZW stack overflow"); }
                    c.stk_base[c.stk_len] = (code & 0xFF) as u8;
                    c.stk_len += 1;
                } else {
                    let mut code = basecode;
                    let mut guard = 0usize;
                    while code >= c.min_table_entry && guard < ARC_TABLE_SIZE {
                        if code >= ARC_TABLE_SIZE { return Err("bad LZW code"); }
                        if c.stk_len >= ARC_STACK_SIZE { return Err("LZW stack overflow"); }
                        c.stk_base[c.stk_len] = c.compress[code].ch;
                        c.stk_len += 1;
                        code = c.compress[code].basecode as usize;
                        guard += 1;
                    }
                    if guard >= ARC_TABLE_SIZE { return Err("LZW chain loop"); }
                    if c.stk_len >= ARC_STACK_SIZE { return Err("LZW stack overflow"); }
                    c.stk_base[c.stk_len] = (code & 0xFF) as u8;
                    c.stk_len += 1;
                }
                c.last_ch = c.stk_base[c.stk_len - 1];

                c.entry_used = true;
                let tmp_idx = c.cur_idx;
                if tmp_idx < ARC_TABLE_SIZE {
                    c.compress[tmp_idx].basecode = lastcode as u16;
                    c.compress[tmp_idx].ch = c.last_ch;
                    c.hash_insert(tmp_idx, lastcode);
                }
                c.arc_entry_get()?;

                while out_pos < c.dst_size && c.stk_len > 0 {
                    c.stk_len -= 1;
                    emit(c.stk_base[c.stk_len])?;
                    out_pos += 1;
                }

                lastcode = basecode;
                c.saved_basecode = basecode as i32;
            }

            while out_pos < c.dst_size && c.stk_len > 0 {
                c.stk_len -= 1;
                emit(c.stk_base[c.stk_len])?;
                out_pos += 1;
            }

            c.dst_pos = out_pos;
            Ok(out_pos)
        }
        _ => Err("bad compression_type"),
    }
}

/// Decompress `.Z` into caller-provided `out`; no heap. Returns expanded byte count.
pub fn decompress_arc_z_into(compressed: &[u8], out: &mut [u8]) -> Result<usize, &'static str> {
    let mut pos = 0usize;
    let expected = if compressed.len() >= 16 { read_u64_le(compressed, 8) as usize } else { 0 };
    if out.len() < expected { return Err("output buffer too small"); }
    let mut get = |i: usize| -> Result<u8, &'static str> {
        if i < compressed.len() { Ok(compressed[i]) } else { Err("compressed read past end") }
    };
    let mut emit = |b: u8| -> Result<(), &'static str> {
        if pos >= out.len() { return Err("dst overflow"); }
        out[pos] = b;
        pos += 1;
        Ok(())
    };
    let n = decompress_arc_z_stream(compressed.len(), &mut get, &mut emit)?;
    Ok(n)
}

/// Existing name retained as no-alloc caller-buffer API.
pub fn decompress_arc_z(compressed: &[u8], out: &mut [u8]) -> Result<usize, &'static str> {
    decompress_arc_z_into(compressed, out)
}
