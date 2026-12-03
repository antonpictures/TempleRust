//! Milestone 2 Gate: Recursive RedSeaFs walk vs unredsea output (empty diff).
use std::collections::BTreeSet;
use std::env;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use redsea::{BlockDevice, RedSeaFs, BLK_SIZE, REDSEA_ROOT_CLUS, CDIR_SIZE, parse_entry};

struct FileDev { f: File }
impl BlockDevice for FileDev {
    fn read_sector(&mut self, clus: u64, out: &mut [u8; BLK_SIZE]) -> Result<(), &'static str> {
        self.f.seek(SeekFrom::Start(clus * BLK_SIZE as u64)).map_err(|_| "seek")?;
        self.f.read_exact(out).map_err(|_| "read")?;
        Ok(())
    }
}

fn walk(fs: &mut RedSeaFs<FileDev>, dir_clus: u64, prefix: &str, set: &mut BTreeSet<String>) {
    let mut first = [0u8; BLK_SIZE];
    if fs.dev.read_sector(dir_clus, &mut first).is_err() { return; }
    let mut table_size = CDIR_SIZE as u64;
    if let Some(e) = parse_entry((&first[0..CDIR_SIZE]).try_into().unwrap()) {
        if e.clus == dir_clus && e.size >= CDIR_SIZE as u64 { table_size = e.size; }
    }
    if table_size > 512 * 1024 { table_size = 512 * 1024; }

    let mut idx = 0u64;
    let mut sec_buf = [0u8; BLK_SIZE];
    while idx * (CDIR_SIZE as u64) < table_size {
        let sec = dir_clus + (idx * CDIR_SIZE as u64) / BLK_SIZE as u64;
        let off = (idx * CDIR_SIZE as u64 % BLK_SIZE as u64) as usize;
        idx += 1;
        if fs.dev.read_sector(sec, &mut sec_buf).is_err() { break; }
        let rec: [u8; CDIR_SIZE] = sec_buf[off..off + CDIR_SIZE].try_into().unwrap();
        if let Some(e) = parse_entry(&rec) {
            let name = e.name_str();
            if name.is_empty() || name == "." || name == ".." || e.clus == dir_clus { continue; }
            let path = if prefix.is_empty() { name.to_string() } else { format!("{}/{}", prefix, name) };
            if e.is_dir() {
                set.insert(path.clone());
                walk(fs, e.clus, &path, set);
            } else {
                set.insert(path.strip_suffix(".Z").unwrap_or(&path).to_string());
            }
        }
    }
}

fn collect_extracted(p: &Path, base: &Path, set: &mut BTreeSet<String>) {
    if let Ok(entries) = fs::read_dir(p) {
        for entry in entries.flatten() {
            let path = entry.path();
            if let Ok(rel) = path.strip_prefix(base) {
                let s = rel.to_string_lossy().replace('\\', "/");
                if !s.is_empty() { set.insert(s); }
            }
            if path.is_dir() {
                collect_extracted(&path, base, set);
            }
        }
    }
}

fn main() {
    let iso = env::args().nth(1).unwrap_or_else(|| "/Users/ioanganton/Music/ANTON_SIFTA/temple os iso/TempleOS.ISO".into());
    let file = File::open(&iso).expect("open ISO");
    let mut dev = FileDev { f: file };
    let mut fs = RedSeaFs { dev: &mut dev, root_clus: REDSEA_ROOT_CLUS };

    let mut fs_set = BTreeSet::new();
    walk(&mut fs, REDSEA_ROOT_CLUS, "", &mut fs_set);

    let mut unredsea_set = BTreeSet::new();
    collect_extracted(Path::new("extracted_templeos"), Path::new("extracted_templeos"), &mut unredsea_set);

    println!("fs_set count = {}, unredsea_set count = {}", fs_set.len(), unredsea_set.len());

    let mut diff = false;
    for x in &fs_set {
        if !unredsea_set.contains(x) {
            println!("ONLY IN FS: {}", x);
            diff = true;
        }
    }
    for x in &unredsea_set {
        if !fs_set.contains(x) {
            println!("ONLY IN UNREDSEA: {}", x);
            diff = true;
        }
    }

    if !diff && fs_set.len() > 0 {
        println!("GATE PASS: RedSeaFs recursive walk matches unredsea perfectly (EMPTY DIFF).");
    } else {
        std::process::exit(1);
    }
}
