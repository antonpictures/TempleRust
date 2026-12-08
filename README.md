# Ring-0 OS Graphics Choreography

**TempleRust: a Ring-0 bare-metal operating system and body for small creatures, written in `no_std` Rust for x86-64 and inspired by Terry Davis's TempleOS and HolyC.**

TempleRust boots in QEMU and runs entirely in ring 0: no heap, no floating point in the kernel, no network stack, no user/kernel split. It draws to a 1280×720 framebuffer with a 16-color palette and an integer-only console, and it hosts a small integer-only language ("HolyRust") that is JIT-compiled **inside the kernel** and run as a frame hook. A host-side bridge talks to it over a serial socket (COM1); language models live on the host and can emit HolyRust or shell commands that the kernel parses, validates, compiles and executes.

It is **not** TempleOS, is not compatible with it, and is not affiliated with Terry Davis or his estate. It borrows the spirit: one machine, one address space, a JIT, a shell that is also the programming language, and a computer that feels like an organism.

---

## Demo: LLM → Ring-0 + living graphics

![TempleRust demo preview](docs/templerust-demo-preview.gif)

- **Video:** [`docs/templerust-demo.mp4`](docs/templerust-demo.mp4) — GitHub-friendly H.264, 480×270, ~220 KB.
- **Poster:** [`docs/templerust-demo-poster.jpg`](docs/templerust-demo-poster.jpg).

---

## What this actually is (and is not)

**Is**
- A real bare-metal kernel: IDT, PIT, PS/2 keyboard and mouse, VGA text plus a linear framebuffer, an ATA/RedSea filesystem reader, a HolyRust parser/JIT, a serial protocol, and a shell.
- A deterministic integer machine: no floats in the kernel, fixed-size static buffers, no allocator, SHA-256 state fingerprints, and a sealed kernel image.
- A small-embodied-creature playground: a 30-neuron LIF fly with ink, waypoint flight plans and hardware interoception; Paintbrush-style paint mode with exact undo; a stigmergy field and identity gallery; and a deterministic on-device reflex (`tinyllm`).
- A playground for "an LLM writes code that the OS executes", with a verifier and a human-authorized promotion boundary.

**Is not**
- Secure. **Model output can become machine code.** The only barrier is a text validator. Run it in QEMU, never on bare metal, never with secrets on the host.
- Complete. There is no networking, no process isolation, no package manager, and no SMP scheduling beyond what the toys need.
- A finished product. The face/voice identity is heuristic (Apple Vision landmark descriptors plus MFCC distance), not secure biometrics.
- A mind. `tinyllm` is a trained byte-level reflex (an order-3 backoff chain), not a transformer and not a reasoner. The on-screen creature is given a body schema, not an entity story.

Known issues are tracked honestly: `pong` has been observed to crash after roughly a minute of play in the author's session (not yet root-caused), and the 27B/4B Gemma-class models stall on this machine during long prompts.

---

## Archaeology and Babylon (ziggurats and Etemenanki)

Most archaeologists and historians identify Etemenanki, a massive stepped ziggurat dedicated to the patron god Marduk in ancient Babylon, as the real-world inspiration for the biblical Tower of Babel.

### What Was Etemenanki?

- **Meaning of the name:** In Sumerian, É.TEMEN.AN.KI translates to "Temple of the Foundation of Heaven and Earth," reflecting the Babylonian belief that the structure served as a cosmic axis linking the earth to the realm of the gods.
- **Architectural style:** Unlike Renaissance paintings that imagine a spiral tower, Mesopotamian ziggurats were stepped, rectangular pyramids built from millions of sun-dried mudbricks and encased in baked brick and bitumen (tar)—the exact building materials noted in Genesis 11:3.
- **Dimensions:** Both cuneiform records (such as the Esagila Tablet) and excavations confirm a massive square base measuring roughly 91 by 91 meters (300 by 300 feet). While ancient texts claim it also rose 91 meters high across seven tiers, modern structural engineers estimate it likely stood closer to 66 meters (about 216 feet) due to the load limits of mudbrick.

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
  │ shell parser → Exorcist-style validator → HolyRust JIT → 60 Hz frame hook       │
  │                                                                                │
  │ framebuffer · SCRATCH[0..7] senses · SKILL_PAGE (8 slots) · SLOT_FRAME          │
  │ fly · paint · tinyllm reflex · stigmergy · identity gallery                     │
  │ state digests (SHA-256) · @TR1 state frames back over COM1                      │
  └────────────────────────────────────────────────────────────────────────────────┘
        ▲
        │  keyboard / mouse / serial
        └── QEMU window (the screen you watch)
```

- **COM1** is the pipe: `@TH1 <seq> <cmd>` requests in, `@TR1 <seq> STATUS TYPE payload crc32` responses out, plus the kernel's own `holy>` shell echo.
- **The LLM never touches pixels.** It writes text; Ring-0 compiles and runs it.
- **Guardrails**: candidates that mutate state or change pixels/return value are rejected by the verifier, and promotion is never automatic.

### Subsystems

| Area | What runs |
|---|---|
| `console.rs` | Integer 8×8 text, lines, fills, canvas CRC, dock and drawer on a 1280×720 16-color framebuffer |
| `shell.rs` | Command routing, 60 Hz frame pacing (PIT, with a calibrated TSC fallback), paint key handling |
| `jit.rs` / `codegen` | HolyRust parsing, validation, and in-kernel machine-code generation |
| `fly.rs` | 30-neuron LIF fly: senses, motor, ink, moods, waypoint flight plans, interoception |
| `paint.rs` | Paintbrush-style tools (brush, line, rect, circle, fill, erase), 16 colors, sizes 1–5, exact 16-slot undo |
| `tinyllm.rs` | Deterministic byte-level reflex; `think` runs the trained n-gram chain with a swarm-graph fallback |
| `stigmergy.rs` | Pheromone field, event trace, face/voice template gallery and identity gates |
| `temple_bridge.rs` | Host cortex: conversation, voice, senses, daemons, games, scars, screen mind |

---

## Installation

### Prerequisites

- **Rust `1.100.0`** with `x86_64-unknown-none`, plus **nightly** for bootable-image packing:
  ```bash
  rustup toolchain install 1.100.0 --target x86_64-unknown-none
  rustup toolchain install nightly
  ```
- **QEMU** with `qemu-system-x86_64`. On macOS with Homebrew:
  ```bash
  brew install qemu
  ```
- **TempleOS ISO**, not shipped with this repo. Download it from <https://templeos.org/Downloads/>.
- Optional host extras on macOS: Whisper speech-to-text and Apple Vision face retina. Natural-language commands need an LLM; Ollama or an OpenAI-compatible endpoint is optional.
- Native `make_image`, `gate_runner`, and release verification use Rust; no Python or JavaScript toolchain is required.

```bash
git clone https://github.com/antonpictures/TempleRust.git
cd TempleRust

# Supply the separate TempleOS image either here…
mkdir -p iso
cp /path/to/TempleOS.ISO iso/TempleOS.ISO
# …or export TEMPLE_ISO=/path/to/TempleOS.ISO
```

The launcher looks for `$TEMPLE_ISO`, `./iso/TempleOS.ISO`, then a local fallback. Build/run commands are in **Quickstart** below. `cargo kernel` builds the kernel; `cargo +nightly image` builds the bootable image.

---

## Quickstart

Prerequisites: a Rust toolchain (nightly for the bootloader image step), `qemu-system-x86_64`, and macOS for the optional host extras (Whisper speech-to-text, Apple Vision face retina). Ollama or any OpenAI-compatible endpoint is optional, for natural-language commands.

```bash
# 1. Build the kernel and the bootable image
cargo build --target x86_64-unknown-none --bin temple-rust
cargo +nightly image

# 2. Run the OS (QEMU window; COM1 on /tmp/temple-com1.sock)
cargo build --bin temple_launch
./target/debug/temple_launch llm

# 3. In another terminal: the cortex bridge (an LLM is needed for natural language)
cargo build --features bridge --bin temple_bridge
./target/debug/temple_bridge --speak

# 4. The release gate: image seal + manifests + Rust test harness + vault hermeticity
cargo build --features bridge --bin gate_runner
./target/debug/gate_runner

# 5. Just the Rust test harness (no QEMU, no image needed)
cd gate-tests && cargo test
```

The gate expects a quiet machine: no live `temple_bridge` and no competing QEMU.

At the kernel's `holy>` prompt you can type direct commands:

```
help        cube        jit 1+2*3       patch frame <code>      save wave <code>
ls          vlookup wave                pong                    q (in games)
fly on      fly target 1240 24          fly path circle 640 350 80
paint on    paint tool circle           paint color 10          paint undo
think hello swarm                      mind on                 canvas grid
```

`vlookup <name>` is the native lookup over the OS's named-skill database: it returns the slot, byte size, frame flag and stored code.

---

## Reproducibility and the gate

The kernel image is treated as a sealed artifact:

- Build twice with `CARGO_INCREMENTAL=0` and require byte-identical images.
- The image SHA-256 is anchored in six places (`gate_runner.rs`, `engine_autonomous.rs`, `gate_integrity.rs`, `REPRODUCE.md`, both manifests).
- `gate_runner` verifies the image hash, the standalone manifest and the Rust gate harness, and keeps the live identity vault unchanged.
- A commit is made only after `gate_runner` prints `ALL_PASS`.

`REPRODUCE.md` documents the exact steps.

---

## Repository layout

| Path | What |
|---|---|
| `src/` | Ring-0 kernel: shell, JIT, console/GR drawing, drivers, fly, paint, tinyllm, stigmergy, identity, games |
| `src/bin/` | Host-side Rust: `temple_bridge`, `llm_bridge`, `temple_launch`, `gate_runner`, `make_image`, `train_chain`, `retina_face`, `voiceprint_cli`, `fly_connectome`, … |
| `gate-tests/` | Standalone Rust test harness (own workspace, no kernel build needed) |
| `tools/` | Host Rust helpers (`unredsea`, gate probes) |
| `examples/` | Golden sample run and tracked test fixtures |
| `docs/` | Design notes. Some predate the all-Rust migration and are historical. |
| `STANDALONE-MANIFEST.json` / `RELEASE-MANIFEST.json` | SHA-256 manifests plus the kernel image seal |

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
