# Milestone 5 — Live JIT-Rendered `varoom`, Real Shader Optimization & Human Key-Turn Promotion

## Why Milestone 5 exists

Milestones 1–4 proved the verification harness using a synthetic baseline that
contained an artificial `1.5M`-iteration no-op loop, while the playable games
(`maze` and `blocks`) lived in static Rust that the JIT loop could not evolve.

Milestone 5 closes that gap:

1. **`holy> varoom` (`src/varoom.rs`)** is a playable 16-color pseudo-3D road
   racer whose 3D curving road, grass, and alternating red/yellow rumble curbs
   are rendered every frame by **HolyRust JIT machine code**, with live
   `slot=<name>` and `road_kcycles=<RDTSC/1000>` telemetry on the HUD.
2. **Real optimization, zero fake sleep loops:** Baseline `varoom_v0` is a
   genuine naive pixel-shader loop (`100` scanlines × `560` pixels = `56,000`
   pixels) that recomputes scanline perspective width, `sin_q8` road curve, and
   curb color inside the inner `x` loop.
   - **Loop-invariant code motion (`VAROOM_HOIST_SOURCE`)** hoists scanline
     invariants out of `while(x<600)` into `while(y<640)` -> **~17% total frame
     cycle reduction** (`~31.2M` -> `~25.6M`), 100% pixel-identical across 4
     road states (`arg = 0, 1, 2, 3`).
   - **Horizontal span vectorization (`VAROOM_SPANS_SOURCE`)** uses 5-argument
     `host(3, x0, y, x1, color)` scanline spans -> **~36% total bench reduction**
     (`~31.2M` -> `~19.9M`; `4.5x` faster road shader after subtracting the
     fixed `host(4)` canvas clear, and **~10x faster** in live `varoom` where
     promoted `SLOTS[0]` runs without recompiling per frame), 100% pixel-identical.
3. **Explicit human key-turn deployment (`engine/authorize.py`,
   `tools/authorize_promote.py`):** Autonomous runners remain locked inside
   `NoPromotionClient` (`promote`/`revert` raise `PermissionError`). Only an
   explicit human command can promote an `accepted` receipt after verifying
   `chain_ok == True` and SHA-256 integrity, hot-swapping `SLOTS[0]` live in
   Ring 0 (`slot_generation: 0 -> 1`) so `holy> varoom` immediately runs the
   promoted shader without rebooting — with O(1) rollback (`--revert`).
4. **Pluggable two-tier LLM endpoint (`engine/llm_loop.py`):** Defaults to local
   Ollama (`eriktonon/nemotron-nano-uncensored:latest` or `lfm3-omni:latest`),
   and accepts any OpenAI-compatible endpoint via `TEMPLE_LLM_BASE_URL`,
   `TEMPLE_LLM_MODEL`, and `TEMPLE_LLM_API_KEY`. Any API key is held in memory
   for the HTTP header only and is never written to receipts, logs, or `repr()`.

## Kernel changes (new release anchor)

- `src/jit.rs`: expanded `JitPage` from `4,096`B (`1,024`B/slot) to `8,192`B
  (`2,048`B/slot, clearing NX on both 4 KiB pages); extended `host()` from max 4
  args to `1..=5` args (`id, a0, a1, a2, [a3=0]`) so `host(3, x0, y, x1, color)`
  passes `color` in `rcx`; added `run_entry_timed()`.
- `src/slots.rs`: `kernel_state_digest()` now hashes `10,708` enumerated bytes
  (`6,144`B for persistent `JIT_PAGE` slots `1..=3` instead of `3,072`B); added
  `active_jit_slot()`.
- `src/varoom.rs`, `src/main.rs`, `src/shell.rs`: playable `varoom` racer + HUD.

## Host-side VLM agent (zero kernel change)

`tools/run_vlm_agent.py --game blocks --steps 8` drives a **local vision model**
(`lfm3-omni:latest`) over the real game. Frames come from QEMU monitor
`screendump` (converted to PNG on the host); keys `a/d/w/s/q` go back over the
existing COM1 socket. `engine/vlm_agent.py` hash-chains every step with
`frame_sha256_before/after`, the model's raw reply, the normalized key, and
latency. A control test proves the model uses pixels: the same prompt with the
real frame returned `a=move left`, with a blank frame returned `q`.

Live run: 8/8 valid keys, 8/8 frames changed, `chain_ok=True`. The deterministic
gate `python3 -m engine.test_vlm_agent` (`VLM_AGENT_MILESTONE5: ALL_PASS`) proves
real PNG frames, bounded steps, invalid-key fallback, frozen receipts untouched,
and `kernel_image` unchanged — no new anchor was needed.

## FLAPBAT homage (Milestone 5 add-on)

`holy> flapbat` is a new original single-key game in `src/flapbat.rs`:
integer vertical position/velocity (`VY += 1; BAT_Y += VY`), `w`/space to flap,
RDTSC-seeded scrolling pillar gaps, score counter, and collision reset. No
floats, no allocation, no upstream code. It is also wired into the VLM agent
and `tools/capture_game.py` for real-time visual-loop tests.

Gate: `python3 -m engine.test_flapbat` (`FLAPBAT_MILESTONE5: ALL_PASS`).

## FLAPBAT physics / playtest measurements — corrected with kernel counters

Earlier estimate of ~40 fps from 20 `screendump` samples was **wrong** — capture
overhead contaminated the interval, so the derived 0.93 s pillar interval is
retracted. Real numbers come from kernel counters exposed by `inspect`
(`flap_frames`, `flap_collisions`):

| Measurement | Value |
|---|---|
| Kernel frames (60-step VLM run) | 1,374 frames in 72.5 s → **≈ 18.9 fps** |
| Kernel frames (fast scripted control) | 757 frames in 39.5 s → **≈ 19.2 fps** |
| Gap height | `190` px |
| Pillar spacing | `112` px |
| Scroll | `3` px/frame → 37 frames between pillars → **≈ 1.95 s** at ~19 fps |
| Gravity / flap | `VY += 1` per frame; flap sets `VY = -9` |
| Bat bounds | collide at `y<=16` or `y>=692`; gap centers `150..510` |

**Latency vs collisions (60 steps each, hash-chained):**

| Run | Avg latency | Collisions / 100 frames |
|---|---:|---:|
| `lfm3-omni` vision loop | 1,140 ms | 5.82 |
| Fast scripted `w` control | 589 ms | 5.81 |

Conclusion: in these runs, doubling decision latency produced **no measurable
increase in collision rate**. The earlier guess that the VLM "cannot keep up"
is unsupported and retracted. The receipts prove 60 valid flaps, 60 changed
frames, and `chain_ok=True` in both runs; they do not prove survival or a
latency/collision correlation. This is a measured negative result, not a claim
about model quality.

## Independently auditable receipts + held-out inputs

- `tools/verify_receipt.py` is a **pure-stdlib** checker (no `engine/` imports).
  It re-derives the SHA-256 hash chain, recomputes medians and improvement from
  raw `cycles`, checks that recorded `reasons`/`result` match the measured
  pixel/return/repeat/state flags, verifies source hashes and promotion
  boundaries, and checks the kernel image seal against the manifest's current
  and historical image hashes. It accepts all frozen ledgers and rejects a
  tampered copy.
- `engine/heldout.py` separates `SEARCH_INPUTS = [0,1,2,3]` (shown to the
  proposer) from `HELDOUT_INPUTS = [5,7,11,13,17,19,23,29]` (never shown). A
  candidate must also pass a held-out verdict on 8 unseen road states before it
  is considered robust. The accepted hoisted shader passed with 14.8% minimum
  improvement across those unseen inputs. No kernel change was required.
- Gate: `python3 -m engine.test_heldout_verifier`
  (`HELDOUT_VERIFIER_MILESTONE5: ALL_PASS`, 8 gates).

## Falsifiable gate (`python3 -m engine.test_varoom_m5`)

12 gates verify: no fake busy loop in `varoom_v0`, 4 distinct road-state CRCs,
curb-skipping cheat rejected, loop-invariant hoisting accepted (`>= 10%`),
horizontal span vectorization accepted (`>= 25%`), `NoPromotionClient` enforced,
unaccepted/tampered promotion rejected, live human `promote` (`slot_generation=1`,
`active_name=varoom_opt`), O(1) human `revert` (`slot_generation=2`,
`active_name=cube`), pluggable OpenAI-compatible endpoint acceptance, and zero
API-key leakage in ledger receipts (`VAROOM_MILESTONE5: ALL_PASS`).
