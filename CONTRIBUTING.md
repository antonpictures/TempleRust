# Contributing to TempleRust

Thanks for looking. This is a hobby/research OS; the bar is "honest and verified", not "product".

## Ground rules

1. **Rust only.** No Python, shell scripts or Swift in the tree. If a task needs one, port it (see `src/bin/` for the pattern).
2. **One verified change-set at a time.** A change is done when `./target/debug/gate_runner` prints `ALL_PASS`.
3. **Never rebuild `target/temple-rust.img` while QEMU is running.** The gate archives and seals the image; a running guest holds it open.
4. **Reseal after a kernel change.** The image hash is referenced in `gate_runner`, `engine_autonomous.rs`, `gate-tests/tests/gate_integrity.rs`, `REPRODUCE.md` and both manifests. Rebuild, then update all of them.
5. **Be truthful in docs.** This project is a stunt with real engineering in it; describe limits as loudly as features.

## Building

```bash
cargo build --target x86_64-unknown-none --bin temple-rust   # kernel
cargo +nightly image                                          # bootable image
cargo build --features bridge --bin temple_bridge             # host bridge
```

## Testing

```bash
cd gate-tests && cargo test        # Rust harness: no QEMU, no image needed
./target/debug/gate_runner        # full gate: image seal + manifest + harness + vault hermeticity
```

QEMU suites are being migrated from the old Python harness into `gate-tests/`; when you port one, also delete its Python twin and move any now-unimported `engine/` module out of the tree.

## Style

- Kernel code: `no_std`, no heap, no floats, no panics on bad input.
- Host code: plain std Rust; shell out only for the platform (`curl`, `ffmpeg`, `hdiutil`).
- Receipts and manifests are canonical JSON: sorted keys, compact separators.
