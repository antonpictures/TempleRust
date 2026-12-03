//! Host-side tool: turn the no_std kernel ELF into a bootable BIOS disk image.
//! Run via `cargo image` (alias) or `./run.sh`.

use std::path::Path;

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let kernel = root.join("target/x86_64-unknown-none/debug/temple-rust");
    let image = root.join("target/temple-rust.img");

    assert!(kernel.exists(), "build the kernel first: cargo kernel");
    bootloader::BiosBoot::new(&kernel)
        .create_disk_image(&image)
        .expect("failed to create bootable image");
    println!("wrote {}", image.display());
}
