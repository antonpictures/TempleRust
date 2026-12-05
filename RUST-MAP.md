# TempleRust — Rust file map

Every Rust file shipped in this repository, grouped by role. 65 files, ~15.2k lines.
Gate evidence: `verify.sh` r15-1 → `RESULT: ALL_PASS` (39 suites).

Build artifacts (`target/`), the TempleOS ISO (`iso/`), the extracted filesystem
(`extracted_templeos/`), mutable ledgers (`data/*.jsonl`) and the dead patch file
(`attic/gr-primitives.rs`) are intentionally **not** uploaded.

## Kernel core — `src/` (45 files)

`no_std`, integer-only, no heap. Runs in ring 0.

| File | What it does |
|---|---|
| `main.rs` | Kernel entry: framebuffer console and shell bring-up |
| `shell.rs` | Ring-0 shell — console + PS2 keyboard, COM1 mirror, all commands (`tree`, `dir`, `doc`, games) |
| `console.rs` | Linear framebuffer console, TempleOS 16-color palette, zero-heap scrollback |
| `font.rs` | 8x8 bitmap font, ASCII 0x20–0x7E |
| `serial.rs` | COM1 serial logger — the ring-0 black box |
| `proto.rs` | COM1 protocol v1: `@TH1` → `@TR1` with CRC-32 |
| `keyboard.rs` | PS2 scancode-set-1 polling keyboard, handles 0xE0 prefix |
| `mouse.rs` | PS2 AUX mouse polling, deterministic COM1 receipts |
| `msg.rs` | TempleOS-style fixed-ring message queue |
| `idt.rs` | Minimal x86-64 IDT: catches #UD/#GP/#PF/#DF, records fault vector, warm reboot |
| `recovery.rs` | Crash flight recorder in CMOS/RTC NVRAM (survives warm reset) |
| `hooks.rs` | Atomic kernel hook table for live hot-patching |
| `slots.rs` | Boot id, verified staging, atomic slot swaps, state CRC-32 |
| `telemetry.rs` | Read-only kernel telemetry for `holy> inspect` |
| `crypto.rs` | CRC-32, SHA-256 and hex helpers — zero alloc, zero float |
| `vga.rs` | Planar VGA 640x480 16-color, port IO skeleton |
| `audio.rs` | PC speaker 8254 PIT channel 2 square wave |
| `homeostasis.rs` | Computational homeostasis: integer drives, no heap or floats |
| `afteregypt.rs` | AfterEgypt — Mount Horeb / Burning Bush God-bit oracle |
| `boot_greeting.rs` | Boot greeting, generated locally by `tools/gen_boot_greeting.py` |
| `jit.rs` | HolyRust JIT: tiny expression compiler → x86-64 machine code |
| `reflex.rs` | Two weight-table mechanisms, pure integer `no_std` |
| `llama.rs` | TempleLlama TLMA4 — multi-layer fixed-point causal transformer in ring 0 |
| `presets.rs` | Built-in frame presets plus the TEMPLE MAZE raycaster |
| `doldoc.rs` | In-kernel DolDoc parser and left-canvas renderer |
| `varoom.rs` | Playable pseudo-3D road racer driven by a live JIT slot |
| `pong.rs` | Two-paddle integer game |
| `flapbat.rs` | One-key gravity/obstacle game |
| `tictactoe.rs` | 3x3 integer game |
| `blockdrop.rs` | DIAMOND DROP falling-block puzzle |
| `doodle.rs` | RDTSC-seeded procedural sprite generator |
| `holyc/mod.rs` | HolyC runtime module root |
| `holyc/slice1_math.rs` | Integer math matching Terry's `KernelB.HH` semantics |
| `holyc/string.rs` | HolyC string and memory runtime |
| `gr/mod.rs` | Gr 2D/3D integer-only vector graphics engine, translated from `AdamGrGr.HH` et al. |
| `gr/sprite.rs` | Authentic TempleOS CSprite binary plotter (`GrSpritePlot.HC`) |
| `fs/mod.rs` | Filesystem module root |
| `fs/redsea.rs` | No-alloc RedSea (TempleOS filesystem) reader, verified against the ISO |
| `fs/arc_lzw.rs` | Terry Davis Arc LZW (`.Z`) decompressor, no-alloc |
| `drivers/mod.rs` | Drivers module root |
| `drivers/ata.rs` | Bare-metal ATA PIO driver, LBA28 READ SECTORS |
| `rtc.rs` | Ring-0 wall clock via MC146818 CMOS ports `0x70`/`0x71`: `YYYY-MM-DD HH:MM:SS`, epoch seconds, `host(12,...)` temporal accessor |
| `stigmergy.rs` | Ring-0 biometric arena: 4 identity slots (OWNER + 3 friends), open-set margin matching, r19c OWNER lock hysteresis (integer Schmitt trigger: 3 frames to lock, narrow 2600 hold band, 2 strikes to unlock, `face none` releases immediately), 16x12x5 evaporating field with `CHEM_FRIEND` green trails, spatial kinematics, CMOS temporal state, REFLEX/BATH/SLEEP default-mode states (5 min absence, 15 min cooldown, one-thought wake), 60 FPS heatmap painter, `host(11/12,...)` JIT accessors, and a pheromone lease gating Ring-0 self-modification |
| `presence.rs` | r19e host-only pure logic (NOT in the kernel crate): `AbsenceGate` (40 s wall-clock grace, latched once, re-armed by `seen()`), `classify_mark` (`mark X` + bare `T<n>[a-z]?-(start\|end)`), and `auto_script` built-ins (`T4b`, `subgrace`/`T4c`, `T5`, `T6`, `gate`) plus generic `auto <label> <seconds>`. Shared with `tools/presence_gate.rs` so it is gate-testable without QEMU |

## Binaries — `src/bin/` (4 files)

| File | What it does |
|---|---|
| `temple_bridge.rs` | Native host bridge (3.1k lines): camera, microphone and Ollama cortex ↔ ring-0 OS over COM1; r19b restores OWNER vault replay at boot, logs daemon telemetry to `~/.sifta-logs/temple-daemon.log`, and passes `dmn`/`time`/`heatmap`/numeric-enroll straight to Ring-0; r19d serializes both ffmpeg camera consumers behind `CAMERA_LOCK`; r19e appends `ts=<epoch_ms>` to daemon lines, logs `[NOVELTY]` to the daemon log, latches `face none` once per absence via `AbsenceGate`, accepts bare `T4c-start` trial marks, and runs `auto <script>` timed replay |
| `cortex_hud.rs` | Floating borderless desktop HUD — talking face and persistent subtitles (egui) |
| `make_image.rs` | Host tool: kernel ELF → bootable BIOS disk image (`cargo image`) |
| `test_reflex.rs` | Reflex probe binary |

## Host tools — `tools/` (25 files)

Host-side, `std`, outside the kernel. Probes and differential test gates.

| File | What it does |
|---|---|
| `unredsea.rs` | Full-tree RedSea extractor — the proven working version |
| `redsea_probe.rs` | Host probe reading the ISO through a plain file |
| `m2_walk_probe.rs` | Recursive RedSeaFs walk, diffed against `unredsea` output |
| `holyc2rust.rs` | Minimal HolyC → Rust transpiler (lexer/parser/codegen skeleton) |
| `doldoc_gate.rs` | DolDoc parser gate on `RedSea.DD` |
| `doldoc_render_gate.rs` | DolDoc renderer gate — plain text + 16-color, checkable output |
| `doldoc_edge_cases.rs` | DolDoc tricky-pattern gate from `DocDolDocOverview.DD` |
| `gr_circle_gate.rs` | Midpoint circle point-set gate |
| `gr_ellipse_gate.rs` | Two-region midpoint ellipse gate |
| `gr_flood_fill_gate.rs` | Flood-fill correctness gate |
| `gr_math_gate.rs` | M4 graphics math gate (separate `std` crate) |
| `gr_primitives_gate.rs` | `gr_line` / `gr_plot` coordinate gate |
| `gr_regpoly_gate.rs` | Regular-polygon vertex/symmetry gate |
| `m5_slice1_gate.rs` | M5 differential gate for 5 pure integer math functions |
| `m5_slice2_gate.rs` | HolyC string/runtime truth-vector gate |
| `m5_slice3_gate.rs` | Transpiler lexer/parser/codegen gate |
| `m5_slice4_gate.rs` | No-trig integer transpiler gate |
| `presence_gate.rs` | r19e rustc gate for `src/presence.rs`: 39.999 s stays silent, 40 s announces once, latch holds, `seen()` re-arms; mark aliases and `auto` built-ins |
| `voice_calibrate.py` | r20 ROC calibration: leave-one-out owner scores, nearest-template negatives, Mann-Whitney AUC, Youden-J threshold; `--apply` writes `voice_calibration.json` (0600) |

## Tests — 1 file

| File | What it does |
|---|---|
| `tests/filesystem_tests.rs` | Filesystem tests against the extracted TempleOS tree with a mock block device |

## Non-Rust support

- `engine/*.py` — the 30 `test_*.py` gate suites `verify.sh` runs, plus the LLM/vision
  experiment loop (`autonomous.py`, `llm_loop.py`, `vlm_agent.py`, …). The COM1 cortex bridge
  and host senses are Rust: `src/bin/llm_bridge.rs`, `src/bin/sense_bridge.rs`.
- `tools/*.rs` / `src/bin/*.rs` — the r20 voice descriptor lives in `src/bin/engine_voiceprint.rs` (26 x i16 **non-null** descriptor: raw quantized MFCC mean scaled by the ROC-calibrated 2.5, multi-chunk enrollment via `voiceprint_cli chunks`); ROC/AUC calibration is `src/bin/voice_calibrate.rs`. The persistent biometric vault lives in `src/bin/temple_bridge.rs` (`vault_add`, mode 0600, mean vector replay at boot).
- `src/bin/retina_face.rs` — Apple Vision face geometry via objc2, built with `cargo build --features face --bin retina_face`. Apple Vision face geometry → 32 x i16 integer descriptor; one frame in memory, discarded immediately. Pixels never enter QEMU.
- `tools/presence_metrics.py` — r19e log analyzer (`--selftest` fixture included): marks, frames/min, label histogram, lock fraction, d1 stats, censored hold band, acquisition, longest run, absence announcements.
- `engine/test_stigmergy_hardware.py` — gate suite: integer field math mirror, persistent VLookup mean-vector checks, live ring-0 `enroll face` / `face` / `voice` / `stigmergy` receipts and spoof contradiction test; r19e adds timestamp/host-mark/grace/novelty-log assertions.
- `engine/test_presence_host.py` — 41st gate suite: compiles `tools/presence_gate.rs`, checks the analyzer's absence column, and verifies bridge wiring for marks, `auto`, grace and `[NOVELTY]` logging.
- `engine/test_voice_calibration.py` — 42nd gate suite: descriptor/ROC selftests, no self-z-score, leave-one-out ROC, multi-chunk enrollment wiring, and real recorded-utterance ROC separation (when the wavs are present).
- `docs/` — milestone writeups, COM1 protocol, verifier claims, video guide.
- `run.sh`, `verify.sh` — launcher and release gate (42 suites + image/manifest hashes).
