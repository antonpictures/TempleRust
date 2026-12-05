# TempleRust: The Mutation Arena & Artificial Life Playground
## Master Implementation Blueprint for the Next Coder

**Core Concept:** Turn TempleRust into an immediate, technically addictive playground for artificial life and live machine-code mutation that any developer can clone, program, benchmark, and share in under 15 minutes without needing an LLM or GPU.

---

## 1. Architectural Anchor (What Already Exists)

```
[Mac Host / Developer]
  ├─ ./target/debug/temple_launch --arena          (Immediate zero-dependency ALife sandbox, NO LLM required)
  ├─ [mutate] >                (Interactive conversational & mutation CLI via temple_bridge.rs)
  ├─ cortex_hud                (Desktop talking face + live typewriter subtitles via eframe)
  └─ COM1 Serial (@TH1 / @TR1) (Verified deterministic nerve cord, 512B frames, CRC32)
         │
[Ring-0 TempleRust Kernel (no_std, zero-heap, zero-float, sealed bd1f4869…)]
  ├─ Left Canvas (0..832px)    (Creature, energy bars, live disassembled JIT bytecode inspector)
  ├─ Right Console (832..1280) (28 cols x 36 rows, holy> shell, 2x typography, scaled font)
  ├─ HolyRust JIT (2048B slot) (Integer x86-64 encoder: while, if, host calls 0..10)
  ├─ W-Table & Reflexes        (Channel 18 AUTO_CACHE, EditOverlay, splitmix64, <0.1ms reflex)
  └─ CMOS Flight Recorder      (Fault trap, scar ledger, auto-rollback to known-good slot)
```

---

## 2. The 3 Core Deliverables (Priority Ranked)

### Deliverable 1: One-Command Zero-LLM Launch (`./target/debug/temple_launch --arena`)
**Goal:** A developer clones the repo, runs one command, and within 3 seconds sees a live digital organism fighting for energy, mutating its own bytecode, and passing deterministic challenges without downloading Ollama or models.

**File Changes:**
1. `run.sh`:
   - Add flag `--arena` / `arena`.
   - Boots QEMU with pre-baked `arena_preset` or pipes initial challenge script over COM1.
2. `src/presets.rs`:
   - Add `arena_loop()`: A 2D Gridworld on the left canvas (`832x720`).
   - 3 autonomous swimmer entities (represented as compact pixel clusters/creatures).
   - Random energy dots (green color 10), hazard obstacles (red color 4).
   - Each entity runs a distinct HolyRust bytecode program in `SKILL_PAGE` slots 0, 1, and 2.

---

### Deliverable 2: Live Machine-Code Inspector (`inspect` / HUD overlay)
**Goal:** Show the developer the literal x86-64 machine code their mutations generate at 60 FPS, bridging high-level intent to hardware bare metal.

**File Changes:**
1. `src/telemetry.rs` & `src/jit.rs`:
   - Add `jit_disasm_view(slot: usize)`: Dumps the active instruction stream of the running creature into a clean visual sidebar on the left canvas (x: 560..820).
   - Opcode color highlights:
     - `0x55, 0x48, 0x89` (Prologue/Epilogue) -> Dark Gray (8)
     - `0x48, 0xB8` (Immediate Constants) -> Light Cyan (11)
     - `0xFF, 0xD0` (Host Calls) -> Yellow (14)
     - `0x0F, 0x84 / 0xE9` (Jumps/Loops) -> Light Red (12)
2. `src/bin/cortex_hud.rs`:
   - Add tab toggle (`Space` or click face) to reveal the live disassembly hex dump alongside the subtitle box.

---

### Deliverable 3: The Mutation Challenge Mode (`challenge <id>`)
**Goal:** "LeetCode for Bare-Metal Autonomous Creatures." Provide a suite of intentionally flawed or inefficient HolyRust routines and challenge the developer (or an LLM) to mutate them to pass test vectors with minimum instruction count.

**Challenge Schema (`data/challenges/` or embedded in `src/reflex.rs`):**

| Challenge ID | Name | Flawed Baseline | Objective | Metric |
|---|---|---|---|---|
| `CH-01` | **Avoid Hazard** | Creature walks straight into red tiles | Mutate direction when `host(8,3,...)` detects hazard | Survival ticks > 1,000 |
| `CH-02` | **Energy Optim** | Takes 48 math ops & 340 bytes bytecode | Reduce bytecode to < 120 bytes while keeping full trajectory | Bytecode size + cycles |
| `CH-03` | **Saccade Reflex**| Eye `g` tracking lags behind webcam centroid | Tune Q8.8 spring-damper to settle in < 3 frames without overshoot | Settling error < 2px |

**Evaluation Engine:**
- Candidate submitted via `temple_bridge.rs` command: `challenge submit <code...>`
- Ring-0 executes test vectors via `bench_source()` (`rdtsc` cycles measurement).
- Output: Reproducible signed receipt:
  ```json
  {
    "challenge": "CH-02",
    "status": "PASS",
    "baseline_bytes": 340,
    "candidate_bytes": 118,
    "cycles": 4210,
    "sha256": "3a8f...b901"
  }
  ```

---

## 3. Implementation Steps for the Next Coder

### Step A: Implement the Gridworld ALife Arena (Ring-0)
1. In `src/presets.rs`, create `pub fn arena_loop()`:
   - State: `creatures: [Creature; 4]`, `grid: [u8; 64 * 48]`.
   - Update loop: Each tick, evaluate creature's sensor registers (`SCRATCH[0..7]`), call the JIT function in slot `i`, move creature according to return value (0=Stay, 1=Up, 2=Down, 3=Left, 4=Right).
   - Feed/starve logic: Eating food increments `energy` (`SCRATCH[6]`), stepping on hazard decrements energy. If `energy == 0`, creature undergoes death/reset.

### Step B: Wire CLI & Shortcuts in `src/bin/temple_bridge.rs`
1. Add commands to the interactive prompt:
   - `arena`: Switches Ring-0 to `arena_loop()`.
   - `spawn <x> <y> <code>`: Injects a new autonomous agent into the arena.
   - `inspect [slot]`: Toggles live disassembly visualizer on left pane.
   - `challenge [id]`: Loads an optimization or survival challenge.
   - `leaderboard`: Prints local benchmark scores of all verified mutations.

### Step C: Zero-LLM Fallback Mode
1. Ensure running `./target/debug/temple_launch --arena` or double-clicking `TempleRust.command` works seamlessly even if Ollama is not installed or running.
2. If `127.0.0.1:11434` connection fails, bridge prints:
   `[BRIDGE] Ollama offline -> Running in Sovereign Local Mode (Rule engine + ALife active)` and continues without failing or hanging.

---

## 4. Invariant Rules (DO NOT BREAK)

1. **Kernel Image Stability:** Any changes to `src/console.rs` or Ring-0 kernel files must be followed by `cargo kernel && cargo +nightly image`, updating `IMG_SHA` in `verify.sh`, and re-anchoring both manifests.
2. **JIT Code Limits:** JIT compiled machine code for any frame or hook MUST strictly remain under `2048` bytes (`SLOT_SIZE`).
3. **No Floats / No Heap in Ring-0:** All ALife math, energy economies, and physics must be pure integer (fixed-point Q8.8 or integer grid coordinates).
4. **Air-Gapped Core:** Keep all networking, file logging, and high-level evaluation host-side in `temple_bridge.rs` or `engine/`. Ring-0 only executes and reports facts over COM1.
