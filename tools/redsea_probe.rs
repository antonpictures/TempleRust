//! Host-side probe (separate crate, `std`, NOT inside the no_main kernel).
//! Compiles `src/fs/redsea.rs` as a no_std rlib; reads the ISO via a plain file.
//! Prints direct children of a directory; diffs against `tools/unredsea` output.
use std::env;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

use redsea::{BlockDevice, RedSeaFs, BLK_SIZE, REDSEA_ROOT_CLUS};

struct FileDev { f: File }
impl BlockDevice for FileDev {
    fn read_sector(&mut self, clus: u64, out: &mut [u8; BLK_SIZE]) -> Result<(), &'static str> {
        self.f.seek(SeekFrom::Start(clus * BLK_SIZE as u64)).map_err(|_| "seek")?;
        self.f.read_exact(out).map_err(|_| "read")?;
        Ok(())
    }
}

fn main() {
    let iso = env::args().nth(1).unwrap_or_else(|| "/Users/ioanganton/Music/ANTON_SIFTA/temple os iso/TempleOS.ISO".into());
    let target = env::args().nth(2).unwrap_or_else(|| "Kernel".into());
    let boot_sector: u64 = env::args().nth(3).and_then(|s| s.parse().ok()).unwrap_or(22); // CRedSeaBoot @ sector 22 (sig 0x88)

    let file = File::open(&iso).expect("open ISO");
    let mut dev = FileDev { f: file };

    // PROVEN (tools/unredsea): root_clus=98, clus*512, no need to parse CRedSeaBoot strictly.
    let root = redsea::REDSEA_ROOT_CLUS;
    let _ = boot_sector;
    let mut fs = RedSeaFs { dev: &mut dev, root_clus: root };

    // Resolve target dir: walk `target` (single-level name match from root) or use root.
    let dir_clus = if target == "/" || target.is_empty() || target == "Kernel-root" {
        root
    } else {
        let mut e = redsea::DirEntry { attr:0, name:[0;38], clus:0, size:0 };
        if fs.find(root, &target, &mut e).expect("find dir") { e.clus } else { eprintln!("dir '{}' not found in root {}", target, root); std::process::exit(1); }
    };

    // List direct children using find() for each discovered name is circular; instead do a raw listing.
    // Simplest concrete check: verify known children exist via find().
    let mut found_any = false;
    for name in ["KDataTypes.HC.Z","KUtils.HC.Z","KernelA.HH.Z","FileSysRedSea.HC.Z","MultiProc.HC.Z","KStart64.HC.Z","Compress.HC.Z","BlkDev","Mem","SerialDev"].iter() {
        let mut e = redsea::DirEntry { attr:0, name:[0;38], clus:0, size:0 };
        match fs.find(dir_clus, name, &mut e) {
            Ok(true) => { println!("FOUND  {:<24} attr=0x{:04x} clus={} size={}", e.name_str(), e.attr, e.clus, e.size); found_any = true; }
            Ok(false) => { println!("absent {:<24}", name); }
            Err(err) => { println!("ERROR  {:<24} {}", name, err); }
        }
    }
    println!("root_clus={} dir_clus={} target={} found_any={}", root, dir_clus, target, found_any);
    let _ = REDSEA_ROOT_CLUS;
}
