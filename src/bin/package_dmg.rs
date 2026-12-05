//! Rust port of tools/package_dmg.sh: stage the app + image + bridge and build
//! TempleRust.dmg with hdiutil.
//!
//! Usage: package_dmg [OUT.dmg]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const README: &str = r#"TempleRust (toy Ring-0 stunt)
- Requires QEMU: brew install qemu
- Run TempleRust.app or: ./temple_launch llm (COM1 unix socket /tmp/temple-com1.sock)
- Optional LLM bridge: ./llm_bridge /tmp/temple-com1.sock (auto-detects installed Ollama model)
- Kernel boots with rotating 3D cube already active on the left pane
- In holy>: cube, oracle GOD SAYS, jit 1+2*3, save wave <code>, ls, wave, patch frame ..., reset
- TLMA4 weights: 3-layer DIM=96 transformer, i16 quantized, i64 Q15 residual stream, zero floats
- oracle GOD SAYS streams clean TempleOS prophecy with 4 live attention heatmaps
- evolve [steps]: stigmergic loop; bridge feeds [EVOLVE] + saved skills back to Ollama
- --speak: host-only macOS `say -v Zarvox` voices prophecies + skill saves (wired into TempleRust.app)
"#;

fn cp_r(src: &Path, dst: &Path) {
    let _ = Command::new("cp").arg("-R").arg(src).arg(dst).status();
}

fn main() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let out = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("TempleRust.dmg"));
    let stage = root.join(".dmg-stage");
    let _ = fs::remove_dir_all(&stage);
    if let Err(e) = fs::create_dir_all(&stage) {
        eprintln!("[package_dmg] cannot create stage: {}", e);
        std::process::exit(1);
    }

    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
    let app = home.join("Desktop").join("TempleRust.app");
    if app.is_dir() {
        cp_r(&app, &stage);
    }
    for (src, name) in [
        (root.join("target").join("temple-rust.img"), "temple-rust.img"),
        (root.join("target").join("debug").join("llm_bridge"), "llm_bridge"),
    ] {
        if src.is_file() {
            let _ = fs::copy(&src, stage.join(name));
        }
    }
    // Ship the launcher source-companion: the built launcher if present.
    let launch = root.join("target").join("debug").join("temple_launch");
    if launch.is_file() {
        let _ = fs::copy(&launch, stage.join("temple_launch"));
    }

    if let Err(e) = fs::write(stage.join("README.txt"), README) {
        eprintln!("[package_dmg] cannot write README: {}", e);
        std::process::exit(1);
    }

    let status = Command::new("hdiutil")
        .args(["create", "-volname", "TempleRust", "-srcfolder"])
        .arg(&stage)
        .args(["-ov", "-format", "UDZO"])
        .arg(&out)
        .status();
    match status {
        Ok(s) if s.success() => {}
        Ok(s) => {
            eprintln!("[package_dmg] hdiutil failed: {:?}", s.code());
            std::process::exit(1);
        }
        Err(e) => {
            eprintln!("[package_dmg] cannot run hdiutil: {}", e);
            std::process::exit(1);
        }
    }

    // Keep the double-clickable Desktop app byte-identical to the DMG bundle.
    let staged_app = stage.join("TempleRust.app");
    if home.join("Desktop").is_dir() && staged_app.is_dir() {
        let _ = fs::remove_dir_all(&app);
        cp_r(&staged_app, &home.join("Desktop"));
        println!("[package_dmg] synced ~/Desktop/TempleRust.app with DMG bundle");
    }
    println!("DMG: {}", out.display());
}
