//! Rust port of run.sh: boot TempleRust in QEMU.
//!
//! Usage: temple_launch [stdio|llm]
//!   stdio (default) - serial on the terminal (-serial mon:stdio)
//!   llm             - COM1 on /tmp/temple-com1.sock for the host bridge

use std::path::PathBuf;
use std::process::Command;

const ISO: &str = "/Users/ioanganton/Music/ANTON_SIFTA/temple os iso/TempleOS.ISO";

fn main() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let _ = std::env::set_current_dir(&root);

    let img = root.join("target").join("temple-rust.img");
    if !img.is_file() {
        // Build only when missing, exactly like run.sh.
        // Reproducible kernel build: incremental compilation can change codegen
        // between runs, which changes the sealed image hash.
        std::env::set_var("CARGO_INCREMENTAL", "0");
        let ok = Command::new("cargo")
            .args(["build", "--target", "x86_64-unknown-none", "--bin", "temple-rust"])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !ok {
            eprintln!("[temple_launch] kernel build failed");
            std::process::exit(1);
        }
        let ok = Command::new("cargo")
            .args(["+nightly", "run", "--quiet", "--bin", "make_image", "--features", "host-tools"])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !ok {
            eprintln!("[temple_launch] image build failed");
            std::process::exit(1);
        }
    }

    let mode = std::env::args().nth(1).unwrap_or_else(|| "stdio".into());
    let mut cmd = Command::new("qemu-system-x86_64");
    cmd.arg("-drive")
        .arg(format!("format=raw,file={},snapshot=on", img.display()))
        .arg("-drive")
        .arg(format!("file={},format=raw,if=ide,index=1,snapshot=on", ISO))
        .arg("-m")
        .arg("256M")
        .arg("-display")
        .arg("cocoa,zoom-to-fit=on");

    if mode == "llm" {
        std::env::set_var("TEMPLE_HIPPOCAMPUS", "1");
        std::env::set_var("TEMPLE_HIPPOCAMPUS_VISION", "1");
        let sock = "/tmp/temple-com1.sock";
        let _ = std::fs::remove_file(sock);
        println!("[temple_launch] QEMU serial unix socket: {}", sock);
        let _ = std::fs::remove_file("/tmp/temple-mon.sock");
        cmd.arg("-vga")
            .arg("vmware")
            .arg("-qmp")
            .arg("unix:/tmp/temple-mon.sock,server,nowait")
            .arg("-device")
            .arg("ib700")
            .arg("-serial")
            .arg(format!("unix:{},server,nowait", sock));
    } else {
        cmd.arg("-no-reboot").arg("-serial").arg("mon:stdio");
    }

    // exec(): replace this process so QEMU owns the terminal and signals.
    use std::os::unix::process::CommandExt;
    let err = cmd.exec();
    eprintln!("[temple_launch] cannot exec qemu-system-x86_64: {}", err);
    std::process::exit(127);
}
