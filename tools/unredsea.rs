//! TempleOS RedSea full-tree extractor (host, NOT no_std). PROVEN working version.
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Command;

const BLK_SIZE: usize = 512;
const RS_ATTR_DIR: u16 = 0x10;
const TOSZ: &str = "/tmp/tosz";

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct OnDiskDirEntry { attr: u16, name: [u8; 38], clus: u64, size: u64, datetime: u64 }

fn rd_entry(buf: &[u8]) -> OnDiskDirEntry { unsafe { std::ptr::read_unaligned(buf.as_ptr() as *const OnDiskDirEntry) } }

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let iso = "/Users/ioanganton/Music/ANTON_SIFTA/temple os iso/TempleOS.ISO";
    let out = PathBuf::from("extracted_templeos");
    let _ = fs::remove_dir_all(&out); fs::create_dir_all(&out)?;
    let mut f = File::open(iso)?;
    let mut files = 0usize; let mut decomp = 0usize; let mut visited = HashSet::new();
    extract(&mut f, 98, &out, &mut files, &mut decomp, &mut visited)?;
    println!("[UNREDSEA] total={} decompressed={} out={}", files, decomp, out.display());
    Ok(())
}

fn extract(f: &mut File, dir_clus: u64, out: &Path, files: &mut usize, decomp: &mut usize, visited: &mut HashSet<u64>) -> Result<(), Box<dyn std::error::Error>> {
    if !visited.insert(dir_clus) { return Ok(()); }
    // read first block to get table size from first entry
    let mut first = [0u8; BLK_SIZE];
    f.seek(SeekFrom::Start(dir_clus * BLK_SIZE as u64))?; f.read_exact(&mut first)?;
    let first_e = rd_entry(&first);
    let mut table_size = BLK_SIZE;
    if first_e.clus == dir_clus && first_e.size as usize >= 64 { table_size = first_e.size as usize; }
    if table_size > 512 * 1024 { table_size = 512 * 1024; }
    let mut dir = vec![0u8; table_size];
    f.seek(SeekFrom::Start(dir_clus * BLK_SIZE as u64))?; f.read_exact(&mut dir)?;

    for i in 0..(table_size / 64) {
        let e = rd_entry(&dir[i*64..]);
        if e.attr == 0 && e.clus == 0 { break; }
        let ne = e.name.iter().position(|&c| c == 0).unwrap_or(e.name.len());
        let name = String::from_utf8_lossy(&e.name[..ne]).trim().to_string();
        if name.is_empty() || name == "." || name == ".." || e.clus == dir_clus || e.size == 0 { continue; }
        let dest = out.join(&name);
        if (e.attr & RS_ATTR_DIR) != 0 {
            fs::create_dir_all(&dest)?;
            extract(f, e.clus, &dest, files, decomp, visited)?;
        } else {
            let size = e.size as usize; if size > 50_000_000 { continue; }
            let mut buf = vec![0u8; size];
            f.seek(SeekFrom::Start(e.clus * BLK_SIZE as u64))?; f.read_exact(&mut buf)?;
            fs::write(&dest, &buf)?; *files += 1;
            if name.ends_with(".Z") {
                let plain = out.join(name.trim_end_matches(".Z"));
                let _ = Command::new(TOSZ).arg(&dest).output();
                if plain.exists() { *decomp += 1; }
            }
        }
    }
    Ok(())
}
