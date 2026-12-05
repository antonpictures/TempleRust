# TempleRust

**A hobby/research Ring-0 operating system for x86-64, written in `no_std` Rust, inspired by Terry Davis's TempleOS and HolyC.**

TempleRust boots in QEMU, runs entirely in ring 0 with no heap, no floating point in the kernel, no network stack and no user/kernel split. It draws with a small integer-only language ("HolyRust") that is JIT-compiled **inside the kernel** and run as a 60 FPS frame hook. A host-side bridge talks to it over a serial socket (COM1), and that host process is where language models live: they can emit HolyRust, which the kernel parses, validates, compiles to machine code and executes.

It is **not** TempleOS, is not compatible with it, and is not affiliated with Terry Davis or his estate. It borrows the spirit: one machine, one address space, a JIT, a shell that is also the programming language, and a computer that feels like an organism.

---

## What this actually is (and is not)

**Is**
- A real bare-metal kernel: IDT, PIT, PS/2 keyboard/mouse, VGA text + framebuffer, ATA/RedSea filesystem reader, a HolyRust parser/JIT, serial protocol, Fibonacci-style fly/connectome toy models.
- A deterministic integer machine: no floats in the kernel, fixed-size slots, SHA-256 state fingerprints.
- A playground for "LLM writes code that the OS executes" with a verifier and a human-authorized promotion boundary.

**Is not**
- Secure. **LLM output becomes machine code.** The only barrier is a text validator. Run it in QEMU, never on bare metal, never with secrets on the host.
- Complete. There is no networking, no process isolation, no package manager, no SMP scheduling beyond what the toy needs.
- A finished product. The face/voice identity is heuristic (Apple Vision landmark descriptors + MFCC distance), not secure biometrics.
- Consistent in quality. The "cortex" is a host-side model choice: on the author's machine, only one tested model produced a valid, pixel-equivalent optimization; smaller models often refuse to change code at all.

Known issues are tracked honestly: `pong` has been observed to crash after roughly a minute of play in the author's session (not yet root-caused), and the 27B/4B Gemma-class models stall on this machine during long prompts.

---

## Architecture

```text
  your words / LLM output
        │
        ▼
  host bridge (Rust, macOS)              ←─ models live here (Ollama / OpenAI-compatible)
  temple_bridge / llm_bridge
        │  COM1: unix socket, text lines + @TH1 request frames
        ▼
  ┌───────────────────────────── Ring-0 kernel (QEMU) ─────────────────────────────┐
  │ shell parser → Exorcist-style validator → HolyRust JIT → 60 FPS frame hook      │
  │                                                                                │
  │ framebuffer · SCRATCH[0..7] senses · SKILL_PAGE (8 slots) · SLOT_FRAME          │
  │ state digests (SHA-256) · @TR1 state frames back over COM1                      │
  └────────────────────────────────────────────────────────────────────────────────┘
        ▲
        │  keyboard / mouse / serial
        └── QEMU window (the screen you watch)
```

- **COM1** is the pipe: `@TH1 <seq> <cmd>` requests in, `@TR1 <seq> STATUS TYPE payload crc32` responses out, plus the kernel's own `holy>` shell echo.
- **The LLM never touches pixels.** It writes text; Ring-0 compiles and runs it.
- **Guardrails**: candidates that mutate state or change pixels/return value are rejected by the verifier, and promotion is never automatic.

---

## Quickstart

Prerequisites: a Rust toolchain (with nightly for the bootloader image step), `qemu-system-x86_64`, and macOS for the optional host extras (Whisper speech-to-text, Apple Vision face retina). Ollama or any OpenAI-compatible endpoint is optional, for natural-language commands.

```bash
# 1. Build the kernel and the bootable image
cargo build --target x86_64-unknown-none --bin temple-rust
cargo +nightly image

# 2. Run the OS (opens a QEMU window; COM1 on /tmp/temple-com1.sock)
./target/debug/temple_launch llm

# 3. In another terminal: the cortex bridge (needs an LLM for natural language)
./target/debug/llm_bridge --speak /tmp/temple-com1.sock

# 4. The release gate: image seal + manifest + Rust test harness + vault hermeticity
./target/debug/gate_runner

# 5. Just the Rust test harness (no QEMU, no image needed)
cd gate-tests && cargo test
```

At the kernel's `holy>` prompt you can type direct commands:

```
help        cube        jit 1+2*3       patch frame <code>      save wave <code>
ls          vlookup wave                pong                    q (in games)
```

`vlookup <name>` is the native lookup over the OS's named-skill database: it returns the slot, byte size, frame flag and stored code.

---

## Repository layout

| Path | What |
|---|---|
| `src/` | Ring-0 kernel: shell, JIT (`jit.rs`), console/GR drawing, drivers, stigmergy, pong, fly/connectome, presence/absence gate |
| `src/bin/` | Host-side Rust: `temple_bridge`, `llm_bridge`, `sense_bridge`, `gate_runner`, `temple_launch`, `package_dmg`, `retina_face` (Vision), `voiceprint_cli`, `voice_calibrate`, `tool_verify_receipt`, … |
| `gate-tests/` | Standalone Rust test harness (own workspace, no kernel build needed) |
| `tools/` | Host Rust helpers (`unredsea`, `doldoc_*`, gate probes) |
| `examples/` | Golden sample run and tracked test fixtures |
| `docs/` | Design notes. Some predate the all-Rust migration and are historical. |
| `STANDALONE-MANIFEST.json` / `RELEASE-MANIFEST.json` | SHA-256 manifests + kernel image seal |

Everything executable in this repository is Rust. The only non-Rust files are docs (`.md`), manifests (`.json`), configuration (`.toml`/`.lock`), and data (`.jsonl`, `.bin`, an example `.HC`).

---

## Security

Treat TempleRust as a stunt, not a sandbox:

- The kernel executes model-generated code in ring 0. A model can draw, hang, or crash the machine.
- There is no isolation between the shell, the JIT and the hardware.
- Run in QEMU with `snapshot=on`, and keep API keys out of the environment you launch it from.

---

## Credits

- Inspired by **Terry Davis's TempleOS** and HolyC. Not affiliated, not compatible, no code taken from TempleOS.
- Font, palette and many ideas are original toy implementations in this repo.
- Licensed under the MIT License (see `LICENSE`).
