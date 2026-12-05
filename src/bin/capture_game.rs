//! Capture REAL QEMU framebuffer frames from a TempleRust scene as PNGs.
//! Pure Rust port of tools/capture_game.py (no PIL; uses ffmpeg/sips for PNG).
//!
//! Usage: capture_game --scene varoom [--frames N] [--interval S] [--keys a,d,w,s] [--out DIR] [--selftest]

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const SCENES: [&str; 9] = ["varoom", "flapbat", "maze", "blocks", "cube", "inspect", "doodle", "tictactoe", "pong"];

fn valid_scene(s: &str) -> bool { SCENES.contains(&s) }

fn ppm_to_png(ppm: &Path, png: &Path) -> bool {
    if Command::new("ffmpeg").args(["-y", "-loglevel", "error", "-i", &ppm.to_string_lossy(), &png.to_string_lossy()])
        .stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false) {
        return true;
    }
    // macOS fallback: sips reads PPM and writes PNG.
    Command::new("sips").args(["-s", "format", "png", &ppm.to_string_lossy(), "--out", &png.to_string_lossy()])
        .stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false)
}

fn wait_path(path: &Path, seconds: f64) -> bool {
    let deadline = Instant::now() + Duration::from_secs_f64(seconds);
    while Instant::now() < deadline {
        if path.exists() { return true; }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

fn wait_prompt(sock: &mut UnixStream, seconds: f64) {
    let _ = sock.set_read_timeout(Some(Duration::from_millis(300)));
    let deadline = Instant::now() + Duration::from_secs_f64(seconds);
    let mut buf = Vec::new();
    while Instant::now() < deadline && !buf.windows(5).any(|w| w == b"holy>") {
        let mut tmp = [0u8; 65536];
        match sock.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => buf.extend_from_slice(&tmp[..n]),
            Err(_) => continue,
        }
    }
    let _ = sock.set_read_timeout(Some(Duration::from_secs(5)));
}

fn run(scene: &str, frames: usize, interval: f64, keys: &[String], outdir: &Path, image: &Path) -> i32 {
    if !valid_scene(scene) {
        eprintln!("[CAPTURE] invalid scene {}", scene);
        return 2;
    }
    let _ = std::fs::create_dir_all(outdir);
    let tmp = std::env::temp_dir().join(format!("temple-capture-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&tmp);
    let ser = tmp.join("ser.sock");
    let mon = tmp.join("mon.sock");
    let _ = std::fs::remove_file(&ser);
    let _ = std::fs::remove_file(&mon);

    let mut qemu = match Command::new("qemu-system-x86_64")
        .args(["-drive", &format!("format=raw,file={},snapshot=on", image.display()),
               "-m", "256M", "-display", "none", "-no-reboot",
               "-serial", &format!("unix:{},server,nowait", ser.display()),
               "-monitor", &format!("unix:{},server,nowait", mon.display())])
        .stdout(Stdio::null()).stderr(Stdio::null()).spawn()
    {
        Ok(c) => c,
        Err(e) => { eprintln!("[CAPTURE] qemu spawn failed: {}", e); return 1; }
    };

    let rc = (|| -> Result<(), String> {
        wait_path(&ser, 12.0);
        wait_path(&mon, 12.0);
        std::thread::sleep(Duration::from_millis(1500));
        let mut client = UnixStream::connect(&ser).map_err(|e| format!("serial: {}", e))?;
        wait_prompt(&mut client, 15.0);
        client.write_all(format!("{}\n", scene).as_bytes()).map_err(|e| e.to_string())?;
        std::thread::sleep(Duration::from_millis(1000));
        let mut monsock = UnixStream::connect(&mon).map_err(|e| format!("monitor: {}", e))?;
        let _ = monsock.set_read_timeout(Some(Duration::from_secs(3)));

        for i in 0..frames {
            let ppm = tmp.join(format!("f{}.ppm", i));
            let _ = std::fs::remove_file(&ppm);
            monsock.write_all(format!("screendump {}\n", ppm.display()).as_bytes()).map_err(|e| e.to_string())?;
            let deadline = Instant::now() + Duration::from_secs(3);
            while Instant::now() < deadline {
                if std::fs::metadata(&ppm).map(|m| m.len() > 1000).unwrap_or(false) { break; }
                std::thread::sleep(Duration::from_millis(50));
            }
            let mut discard = [0u8; 2048];
            let _ = monsock.read(&mut discard);
            let png = outdir.join(format!("{}_{:03}.png", scene, i));
            if !ppm_to_png(&ppm, &png) { return Err(format!("PNG conversion failed for {}", ppm.display())); }
            println!("[CAPTURE] {} 640x480", png.display());
            if !keys.is_empty() {
                let key = &keys[i % keys.len()];
                let _ = client.write_all(key.as_bytes());
                std::thread::sleep(Duration::from_millis(100));
            }
            std::thread::sleep(Duration::from_secs_f64(interval));
        }
        println!("[CAPTURE] frames={} outdir={}", frames, outdir.display());
        Ok(())
    })();
    let _ = qemu.kill();
    let _ = qemu.wait();
    let _ = std::fs::remove_dir_all(&tmp);
    match rc {
        Ok(()) => 0,
        Err(e) => { eprintln!("[CAPTURE] {}", e); 1 }
    }
}

fn selftest() -> i32 {
    let ok = valid_scene("varoom") && valid_scene("tictactoe") && !valid_scene("nope")
        && SCENES.len() == 9;
    println!("[SELFTEST] scenes={} ok={}", SCENES.len(), ok);
    if ok { 0 } else { 1 }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--selftest") { std::process::exit(selftest()); }
    let value = |name: &str, default: &str| -> String {
        args.iter().position(|a| a == name).and_then(|i| args.get(i + 1).cloned()).unwrap_or_else(|| default.into())
    };
    let scene = value("--scene", "");
    let frames: usize = value("--frames", "6").parse().unwrap_or(6);
    let interval: f64 = value("--interval", "0.35").parse().unwrap_or(0.35);
    let keys: Vec<String> = value("--keys", "").split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect();
    let outdir = PathBuf::from(value("--out", &format!("/Users/ioanganton/Desktop/TempleRust-{}-frames", scene)));
    let image = PathBuf::from(value("--image", &format!("{}/target/temple-rust.img", env!("CARGO_MANIFEST_DIR"))));
    std::process::exit(run(&scene, frames, interval, &keys, &outdir, &image));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scene_validation() {
        assert!(valid_scene("blocks"));
        assert!(valid_scene("pong"));
        assert!(!valid_scene("scifi"));
        assert_eq!(SCENES.len(), 9);
    }

    #[test]
    fn key_parsing() {
        let keys: Vec<String> = "a, d,, w".split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect();
        assert_eq!(keys, ["a", "d", "w"]);
    }
}
