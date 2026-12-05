# Architecture

TempleRust is one ring-0 address space. Everything below runs in the guest;
the LLM and the sensory bridge run on the host and talk over COM1.

```text
host (macOS)                                   guest (QEMU, x86-64)
┌──────────────────────────┐   COM1 socket   ┌──────────────────────────────────┐
│ temple_bridge / llm_bridge│  text + @TH1 →  │ serial.rs → shell.rs              │
│ models (Ollama, ...)      │  ← @TR1 + echo  │   → validator (exorcist rules)    │
│ sense_bridge (camera/mic) │                 │   → jit.rs (HolyRust → machine)   │
│ voiceprint_cli (MFCC)     │                 │   → hooks.rs (frame/cmd slots)    │
│ retina_face (Apple Vision)│                 │   → console.rs / gr (framebuffer) │
└──────────────────────────┘                 │ slots.rs · stigmergy.rs · pong.rs │
                                             └──────────────────────────────────┘
```

## Kernel modules (`src/`)

| Module | Responsibility |
|---|---|
| `main.rs` | Entry, panic handler, subsystem init |
| `shell.rs` | The `holy>` command interpreter: games, draw, patch/save/jit, state, vlookup, … |
| `jit.rs` | HolyRust parser + codegen; `SLOT_FRAME` (60 FPS hook), `SLOT_CMD`, 8-slot `SKILL_PAGE` |
| `holyc/` | Lexer/parser slices for the HolyC-like language (math, strings) |
| `hooks.rs` | Frame/cmd hook pointers called from the main loop |
| `console.rs` | Text console + canvas plotting + palette |
| `gr/`, `font.rs` | Graphics primitives, sprites, glyphs |
| `serial.rs`, `proto.rs` | COM1 I/O and the `@TH1`/`@TR1` request/response protocol |
| `slots.rs` | Persistent JIT slots, state digests |
| `stigmergy.rs` | Face/voice identity state, pheromone decay, marks |
| `presence.rs` | Absence grace latch and mark/auto parsing (host tests include it directly) |
| `keyboard.rs`, `mouse.rs`, `rtc.rs`, `idt.rs` | Input and interrupts |
| `drivers/ata.rs`, `fs/` | ATA disk access, RedSea filesystem + ARC/LZW |
| `llama.rs` | Deterministic integer inference (TLMA4 transformer, Q15, zero floats) |
| `fly.rs`, `fly_connectome.rs` | Fly-brain/connectome toy model |
| `pong.rs`, `flapbat.rs`, `tictactoe.rs`, `doodle.rs`, `blockdrop.rs` | Games and toys |
| `recovery.rs`, `homeostasis.rs`, `telemetry.rs` | Boot recovery, health, logging |

## Host binaries (`src/bin/`)

| Binary | Role |
|---|---|
| `temple_bridge` | Full interactive bridge: cortex, senses, voice, daemons, games, scars |
| `llm_bridge` | Cortex REPL: draft/verify/repair loop, playtest, build stages |
| `sense_bridge` | Camera/mic glance → SCRATCH[1..7], zero-retention |
| `gate_runner` | The release gate (image seal, manifest, harness, vault hermeticity) |
| `temple_launch` | QEMU launcher (`stdio` / `llm` modes) |
| `retina_face` | Apple Vision face geometry → 32-dim descriptor (macOS) |
| `voiceprint_cli`, `voice_calibrate` | MFCC descriptor, ROC calibration |
| `tool_verify_receipt` | Standalone receipt-chain verifier |
| `run_llm_loop`, `authorize_promote`, `final_check`, `capture_game`, `package_dmg` | Demo loop, human promotion, M0 check, framebuffer capture, DMG packaging |

## The verification model

1. **Host pre-gate** (`engine_scar::validate_holyrust`): braces, single-letter variables, no `while(1)`, no `|| && >> << **`, op budget.
2. **Ring-0 JIT**: compile into a fixed slot; errors come back as `[JIT_ERR]`.
3. **Verifier**: candidate runs are compared against the baseline for framebuffer CRC and return value; state-mutating candidates are rejected.
4. **Receipts**: SHA-256-chained JSONL ledgers; `tool_verify_receipt` re-derives the chain independently.
5. **Promotion**: never automatic; `authorize_promote` requires a human.

## The gate

`gate_runner` checks the kernel image seal, every file in the manifest, runs
`gate-tests/` (standalone Rust harness, 8 suites), and verifies the live
biometric vault was not mutated. `ALL_PASS` is the only acceptable result
before a commit is called verified.
