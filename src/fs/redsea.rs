//! Pure `#![no_std]`, **no-alloc** RedSea reader.
//! On-disk layout (EMPIRICALLY VERIFIED vs TempleOS.ISO + extracted KernelA.HH/FileSysRedSea.HC):
//!   block = 512 bytes; file byte offset = clus * 512  (ABSOLUTE; NOT data_area + clus!)
//!   CRedSeaBoot (packed): jump3+sig(1)+resv4=8; drv_offset@8, sects@16, root_clus@24,
//!                         bitmap_sects@32, unique_id@40; code462; signature2@510=0xAA55;
//!                         signature=0x88; RedSea root_clus=98 (drv_offset=88,bitmap_sects=9).
//!   On-disk CDirEntry = CDIR_SIZE=64 packed:
//!       attr:U16@0; name[38]@2 (NUL-term, CDIR_FILENAME_LEN=38); clus:I64@40; size:I64@48; datetime@56;
//!       RS_ATTR_DIR=0x10; RS_ATTR_COMPRESSED=0x400; RS_ATTR_READ_ONLY=0x01;
//!       RS_ATTR_HIDDEN=0x02; RS_ATTR_SYSTEM=0x04; RS_ATTR_VOL_ID=0x08; RS_ATTR_ARCHIVE=0x20;
//!       RS_ATTR_DELETED=0x100; RS_ATTR_RESIDENT=0x200;
//!   dir = array of 64-byte entries; end marker attr==0 && clus==0; skip "."/"..";
//!   dir size from "." entry `size` (== table bytes); recursive subdirs via attr&0x10;
//!   `.Z` bodies are Terry-Arc (CArcCompress packed compressed_size@0,expanded_size@8,
//!   compression_type@16,body@17; LSB-first;ARC_MAX_BITS=12;CT_NONE=1/CT_7_BIT=2/CT_8_BIT=3;
//!   ARC reset=256) — decompression is NOT done here (see validated `tools/unredsea` + TOSZ).
//! NOTE: `mod fs;` is wired in `src/main.rs`; boot parsing and root-directory enumeration are tested.

pub const BLK_SIZE: usize = 512;
pub const CDIR_SIZE: usize = 64;
pub const CDIR_FILENAME_LEN: usize = 38;
pub const RS_ATTR_DIR: u16 = 0x10;
pub const RS_ATTR_COMPRESSED: u16 = 0x400;
pub const RS_ATTR_DELETED: u16 = 0x100;
pub const RS_ATTR_CONTIGUOUS: u16 = 0x800;
pub const MBR_PT_REDSEA: u8 = 0x88;
pub const REDSEA_ROOT_CLUS: u64 = 98;

pub trait BlockDevice {
    /// Read one 512-byte sector at ABSOLUTE sector `clus`. Err on failure.
    fn read_sector(&mut self, clus: u64, out: &mut [u8; BLK_SIZE]) -> Result<(), &'static str>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DirEntry {
    pub attr: u16,
    pub name: [u8; CDIR_FILENAME_LEN], // raw, NUL-terminated
    pub clus: u64,
    pub size: u64,
}
impl DirEntry {
    pub fn is_dir(&self) -> bool { self.attr & RS_ATTR_DIR != 0 }
    pub fn is_compressed(&self) -> bool { self.attr & RS_ATTR_COMPRESSED != 0 }
    pub fn name_str(&self) -> &str {
        let end = self.name.iter().position(|&c| c == 0).unwrap_or(CDIR_FILENAME_LEN);
        core::str::from_utf8(&self.name[..end]).unwrap_or("").trim()
    }
    pub fn byte_offset(&self) -> u64 { self.clus * BLK_SIZE as u64 }
}

fn rd_u16(b: &[u8], o: usize) -> u16 { u16::from_le_bytes([b[o], b[o + 1]]) }
fn rd_u64(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes([b[o],b[o+1],b[o+2],b[o+3],b[o+4],b[o+5],b[o+6],b[o+7]])
}

/// Verified RedSea boot fields.
#[derive(Clone, Copy, Debug)]
pub struct RedSeaBoot { pub drv_offset: i64, pub sects: i64, pub root_clus: i64, pub bitmap_sects: i64 }
pub fn parse_boot(sec: &[u8; BLK_SIZE]) -> Result<RedSeaBoot, &'static str> {
    if sec[3] != MBR_PT_REDSEA { return Err("not RedSea (sig!=0x88)"); }
    if rd_u16(sec, 510) != 0xAA55 { return Err("bad signature2 (0xAA55)"); }
    Ok(RedSeaBoot {
        drv_offset: rd_u64(sec, 8) as i64,
        sects: rd_u64(sec, 16) as i64,
        root_clus: rd_u64(sec, 24) as i64,
        bitmap_sects: rd_u64(sec, 32) as i64,
    })
}

/// Parse a single 64-byte on-disk CDirEntry. None if empty/end marker.
pub fn parse_entry(buf64: &[u8; CDIR_SIZE]) -> Option<DirEntry> {
    let attr = rd_u16(buf64, 0);
    let clus = rd_u64(buf64, 40);
    if attr == 0 && clus == 0 { return None; } // end-of-dir marker
    let mut name = [0u8; CDIR_FILENAME_LEN];
    name.copy_from_slice(&buf64[2..2 + CDIR_FILENAME_LEN]);
    let size = rd_u64(buf64, 48);
    let e = DirEntry { attr, name, clus, size };
    let n = e.name_str();
    if n.is_empty() || n == "." || n == ".." { return Some(e); } // caller filters; we return raw
    Some(e)
}

pub struct RedSeaFs<'a, D: BlockDevice> {
    pub dev: &'a mut D,
    pub root_clus: u64,
}
impl<'a, D: BlockDevice> RedSeaFs<'a, D> {
    pub fn open(dev: &'a mut D, boot_sector_clus: u64) -> Result<Self, &'static str> {
        let mut sec = [0u8; BLK_SIZE];
        dev.read_sector(boot_sector_clus, &mut sec)?;
        let b = parse_boot(&sec)?;
        let root = if b.root_clus > 0 { b.root_clus as u64 } else { REDSEA_ROOT_CLUS };
        Ok(Self { dev, root_clus: root })
    }

    /// Find direct child `name` (case-sensitive) in directory at `dir_clus`.
    pub fn find(&mut self, dir_clus: u64, name: &str, out: &mut DirEntry) -> Result<bool, &'static str> {
        // Read "." first to learn table size.
        let mut first = [0u8; BLK_SIZE];
        self.dev.read_sector(dir_clus, &mut first)?;
        let mut table_size = CDIR_SIZE as u64;
        // TempleOS: first entry is `.` (root) OR the dir's own name; `size`=table bytes; `clus`==dir_clus.
        if let Some(first_e) = parse_entry((&first[0..CDIR_SIZE]).try_into().unwrap()) {
            if first_e.clus == dir_clus && first_e.size >= CDIR_SIZE as u64 { table_size = first_e.size; }
        }
        let mut idx: u64 = 0;
        let mut sector_buf = [0u8; BLK_SIZE];
        while idx * (CDIR_SIZE as u64) < table_size {
            let sec = dir_clus + (idx * CDIR_SIZE as u64) / BLK_SIZE as u64;
            self.dev.read_sector(sec, &mut sector_buf)?;
            let off = (idx * CDIR_SIZE as u64 % BLK_SIZE as u64) as usize;
            let rec: [u8; CDIR_SIZE] = sector_buf[off..off + CDIR_SIZE].try_into().unwrap();
            idx += 1;
            match parse_entry(&rec) {
                None => break, // end marker
                Some(e) => {
                    let n = e.name_str();
                    if n.is_empty() || n == "." || n == ".." { continue; }
                    if e.attr & RS_ATTR_DELETED != 0 { continue; }
                    if e.clus == dir_clus { continue; }
                    if n == name { *out = e; return Ok(true); }
                }
            }
        }
        Ok(false)
    }

    /// Directory table size in bytes, from the `.`/self entry.
    pub fn table_size(&mut self, dir_clus: u64) -> Result<u64, &'static str> {
        let mut first = [0u8; BLK_SIZE];
        self.dev.read_sector(dir_clus, &mut first)?;
        let mut ts = CDIR_SIZE as u64;
        if let Some(e) = parse_entry((&first[0..CDIR_SIZE]).try_into().unwrap()) {
            if e.clus == dir_clus && e.size >= CDIR_SIZE as u64 { ts = e.size; }
        }
        Ok(ts)
    }

    /// Read the directory entry at slot `idx`. Ok(false) on end marker.
    pub fn entry_at(&mut self, dir_clus: u64, idx: u64, out: &mut DirEntry) -> Result<bool, &'static str> {
        let mut sec = [0u8; BLK_SIZE];
        let s = dir_clus + (idx * CDIR_SIZE as u64) / BLK_SIZE as u64;
        self.dev.read_sector(s, &mut sec)?;
        let off = (idx * CDIR_SIZE as u64 % BLK_SIZE as u64) as usize;
        let rec: [u8; CDIR_SIZE] = sec[off..off + CDIR_SIZE].try_into().unwrap();
        match parse_entry(&rec) {
            None => Ok(false),
            Some(e) => { *out = e; Ok(true) }
        }
    }

    /// Read one 512-byte sector at ABSOLUTE sector `clus`.
    pub fn read_sector(&mut self, clus: u64, out: &mut [u8; BLK_SIZE]) -> Result<(), &'static str> {
        self.dev.read_sector(clus, out)
    }

    /// Read `size` bytes of a NON-`.Z` file at `clus` into `dst`. Returns bytes copied (clamped).
    /// (`.Z` Arc decompression intentionally not performed here.)
    pub fn read_raw(&mut self, clus: u64, size: u64, dst: &mut [u8]) -> Result<usize, &'static str> {
        let mut to_read = size as usize;
        let cap = to_read.min(dst.len());
        let mut sector = [0u8; BLK_SIZE];
        let mut written = 0usize;
        let mut cur = clus;
        while written < cap {
            self.dev.read_sector(cur, &mut sector)?;
            let chunk = (cap - written).min(BLK_SIZE);
            dst[written..written + chunk].copy_from_slice(&sector[..chunk]);
            written += chunk;
            cur += 1;
            to_read = to_read.saturating_sub(chunk);
        }
        Ok(written)
    }
}

/// Correct UTF-8 handling, no-alloc.
/// NOTE: `str::from_utf8_lossy` returns `Cow`, NOT `Result`!
///   - `if let Ok(t) = str::from_utf8_lossy(x)`  // WON'T COMPILE
///   - use `str::from_utf8(x).unwrap_or("")`     // no-alloc, Result -> &str
///   - or `let c = str::from_utf8_lossy(x); &*c` // Cow -> &str
pub fn utf8_or(b: &[u8]) -> &str { core::str::from_utf8(b).unwrap_or("") }
