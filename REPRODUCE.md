# Reproducing TempleRust (Milestones 0, 1, 2, 3, 4, and 5)

This repository is the standalone tracked copy of TempleRust. Build artifacts
and mutable runtime ledgers are excluded via `.gitignore`.

## Prerequisites

- Rust stable with the `x86_64-unknown-none` target (`cargo kernel`) and Rust
  nightly for bootable disk image creation (`cargo +nightly image`)
- QEMU (`brew install qemu`)
- Python 3
- The TempleOS ISO (not shipped with this repo)

## Stigmergic live hardware (r16)

Host-side retina/cochlea produce tiny quantized integer vectors; pixels and
audio never enter QEMU. Build the retina once, then enroll and observe:

```bash
cargo build --features face --bin retina_face
cargo build --bin temple_bridge --features bridge
./target/debug/temple_bridge          # or the Desktop TempleRust.command
# at the [mutate] prompt:
enroll face          # 3s webcam look -> 32 x i16 into ring-0 vault
enroll voice         # 3s phrase     -> 26 x i16 into ring-0 vault
face now             # live observation; deposits owner/stranger pheromone
voice now            # live observation; cross-modal spoof check
stigmergy            # ring-0 receipt: label, distances, field sums, cycles
vlookup              # inspect persistent vault: samples + SHA-256
heatmap on           # paint the 16x12 pheromone grid at ~60 FPS
mood 0 100 0 1       # lfm3 mood register: decay_delta gain aura shield
lease on             # kernel-enforced JIT lease (owner pheromone required)
enroll friend ALEX   # capture into next free friend slot (1..3)
forget ALEX          # delete a friend slot
dmn status           # REFLEX / BATH / SLEEP, from ring-0 CMOS absence seconds
dmn done             # mark this bath complete (15 min cooldown)
```

Commit 4 notes: `src/bin/voiceprint_cli.rs` now emits **variance-normalized** z-scores
against `~/.sifta-logs/voiceprint.json`, so a different speaker in the room
scores ~965 L1 while George scores near 0 (threshold 500). After upgrading,
run `enroll voice` once to re-store the new-format template in the vault.
Absence detection requires two consecutive missed frames (~6 s) so a dropped
camera frame cannot falsely announce "I don't see you". `heatmap`, `mood` and
`lease` are driven by the lfm3 subconscious loop every 2 s in normal mode.

r18 unified voice: the bridge speaks through `lfm3-omni:latest` at 24 kHz via
`POST /v1/audio/speech` (Ollama streams placeholder `0xFFFFFFFF` WAV lengths,
which are patched before `afplay`); Bonsai stays silent and feeds words to it.
Pin both models with `OLLAMA_MAX_LOADED_MODELS=2` and `OLLAMA_KEEP_ALIVE=30m`
(set by `TempleRust.command`) so the 24 GB Mac does not thrash. The four
Ring-0 slots are `0=OWNER` (authority to mutate code) and `1..3=FRIEND` (green
trail, conversation only, never code mutation).

r19 default mode: when `absent_sec >= 300` the organism enters BATH — one
bounded reflection over recent memory, at most one candidate skill (verified by
Exorcist before promotion), then `dmn done` starts a 15 minute cooldown and
SLEEP drops sensor polling from 2 s to 10 s (~0% NPU). On owner re-entry at most
one thought is spoken. No loop, no repeated reflection.

r19e measurement instrumentation (host-side only, no kernel image change): every
daemon line now ends in ` ts=<epoch_ms>` appended as a SUFFIX, so `grep "face
label=OWNER"` and any anchored parser keep working while latency becomes
measurable. Every line of a multi-line Ring-0 reply is stamped individually —
appending once to the whole reply left the `face`/`voice` record undated and put
the clock on the trailing `holy>` prompt; `presence_metrics.py` also binds that
legacy shape to the record above it. `[mutate] > mark T1-start` writes a `#MARK T1-start ts=...` line to
`~/.sifta-logs/temple-daemon.log` and goes nowhere else — not Ring-0, not
Bonsai, not speech. `./target/debug/presence_metrics <log>` splits on the marks and
reports frames, frames/min (camera health), label histogram, lock fraction,
d1 min/med/p95/max, acquisition frames, longest locked run, absence
announcements, and — separately — the count of frames in the `2200 < d1 <=
2600` hysteresis hold band. That band is deliberately unlabelled by Ring-0, so
it is reported as *unmeasured*, never as "no errors". Copy the raw log to
`~/.sifta-logs/sessions/` first; analysis runs on the copy.

The same host-only fold adds three trial-operator fixes. A bare `T4c-start` /
`T12-END` is now accepted as a mark (previously it fell through to Bonsai and
silently produced no marker), and `auto <script>` emits both endpoints itself at
machine-timed offsets: `auto T6` (360 s), `auto T5` (48 s), `auto subgrace` /
`auto T4c` (15 s), `auto T4b` (22 s), `auto gate` (200 ms CI fixture), or the
generic `auto <label> <seconds>`. Type it once and walk away; only `mark` steps
may run inside a script. Absence grace is now a 40 s wall-clock gate latched to
one `face none` per absence (live trials put the old count-of-4 trigger at
35.8-35.9 s with a ~9 s camera cadence), re-armed by the next face. Finally, the
`[NOVELTY] …` line that was previously stderr-only is written to the daemon log
too, so `presence_metrics.py`'s absence column is no longer structurally zero.
All of this lives in the host bridge plus `src/presence.rs` (not declared in
`src/main.rs`), so the kernel image was unchanged from the prior seal (`63b6c58…` at r19e).

r20 voice identity (also host-only, kernel image unchanged): `src/bin/voiceprint_cli.rs`
no longer z-scores an enrollment clip against a profile built from that same
clip — that produced an all-zero vault template, so Ring-0 measured only the
query's own magnitude (533-1502 across 258 logged samples) and
`VOICE_THRESHOLD=500` rejected every one. The descriptor is now the raw
quantized 26-dim mean multiplied by a ROC-calibrated scale of 2.5, clamped to
i16. Enrollment writes up to three 3 s chunks into the 0600 vault, and boot
replays their non-null mean. `./target/debug/voice_calibrate --owner … --neg …`
computes leave-one-out owner distances, nearest-template negatives,
Mann-Whitney AUC and a Youden-J boundary; on this machine owner chunks score
410-485 and room/news negatives 590-2462, so Ring-0's unchanged 500 threshold
sits in the gap (AUC 1.0). `--apply` writes the scale and threshold to
`~/.sifta-logs/voice_calibration.json` (0600). The pre-existing three zero
voice samples were migrated in place from the recorded enrollment clip.

r19d camera grace (host-side only, no kernel image change): the SENSE daemon
(`glance_ram`) and the stigmergy daemon (`stig_capture_face`) both opened
`avfoundation` device `0` with ffmpeg on 3 s loops. Concurrent grabs collided,
Vision returned `faces:0`, and two such misses (~6 s) sent `face none` — the
phantom "I DON'T SEE YOU GEORGE" while George sat motionless at the desk. A
single `CAMERA_LOCK: Mutex<()>` now serializes every camera consumer, and
`FACE_MISS_GRACE = 4` (~12 s) is required before `face none`. The novelty
speech fires off that label change, so it inherits the grace; 12 s is
negligible against the 300 s BATH threshold, so absence, BATH and SLEEP are
unchanged.

r19c OWNER lock: measured live, George's face scores `d1 = 328..1846` against
slot 0, while a different face/object in the frame scores `3031..4365`
(`FACE_THRESHOLD = 2200`, `MAX_STRANGER_DIST = 8000`). Ring-0 now runs an
integer Schmitt trigger: 3 consecutive confident owner frames acquire the
lock; a marginal frame with `d1 <= OWNER_HOLD_DIST (2600)` keeps the label
OWNER with no new pheromone deposit, so one bad head angle cannot flash red;
2 consecutive frames beyond that band release the lock and allow STRANGER.
`face none` releases immediately so `ABSENT_SEC`, BATH and SLEEP still fire.
Both `stigmergy` and every `face` receipt now carry `lock=0x...1/0`.

r19b live-use fixes (host-side only, no kernel image change): boot now replays
the OWNER face/voice mean templates into ring-0 slot 0 (`vault show` ->
`enroll face` / `enroll voice`), so `label=OWNER` and the gold trail work from
the first frame. Background daemon COM1 echoes go to
`~/.sifta-logs/temple-daemon.log` instead of the `[mutate] >` prompt. Kernel
commands (`dmn status`, `dmn force 305`, `time`, `heatmap on`, `face none`) and
numeric `enroll face/voice <ints>` lines now pass straight through the bridge
instead of being rewritten by Bonsai. `enroll face` reuses the daemon's last
frame so two ffmpeg processes never race for the camera. Startup voice banner
reports the real `lfm3-omni` 24 kHz path.

The face/voice templates are **persistent**: `tools/biometric_vault.py` keeps the
last 3 samples per modality in `~/.sifta-logs/biometric_vault.json` (mode `0600`)
and the bridge replays the mean vectors into the RAM-only ring-0 vault
automatically right after the COM1 handshake. Re-enroll only to add a new sample
or recover from a lost vault file. Set `TEMPLE_BIOMETRIC_VAULT` to relocate it.

The launcher runs QEMU with `-m 1G -smp 2`. In a JIT frame the field is readable
as `host(11, chem, cell, 0)` — chem 0 owner, 1 stranger, 2 voice, 3 spoof.
`./target/debug/gate_runner` now runs 40 suites including `test_stigmergy_hardware`.

## TempleOS ISO

The 18 MB `TempleOS.ISO` is **not** committed. Download it from
<https://templeos.org/Downloads/> and do one of:

```bash
mkdir -p iso
cp /path/to/TempleOS.ISO iso/TempleOS.ISO   # launcher finds this automatically
# or: export TEMPLE_ISO=/path/to/TempleOS.ISO
```

Expected SHA-256:

```
5d0fc944e5d89c155c0fc17c148646715bc1db6fa5750c0b913772cfec19ba26  TempleOS.ISO
```

`tools/unredsea.rs` regenerates the ignored `extracted_templeos/` tree from it.
The desktop launcher resolves the ISO in this order: `$TEMPLE_ISO`,
`./iso/TempleOS.ISO`, then the local SIFTA knowledge copy.

## Build

The toolchain is pinned in `rust-toolchain.toml` (exact stable for the
kernel; `incremental = false` in `Cargo.toml` — incremental codegen changes
the ELF). One canonical command set everywhere (gate, launcher, here):

```bash
cargo build --target x86_64-unknown-none --bin temple-rust
cargo +nightly run --quiet --bin make_image --features host-tools
shasum -a 256 target/temple-rust.img
```

The packer runs under nightly because the bootloader build script needs
nightly-only `-Z` flags for the boot stages; given the same kernel ELF it
packs deterministically. `cargo kernel` is an alias for the first command.

Nightly drift record: the packer toolchain is floating nightly (no
date-pinned dist release exists to pin), so record it at every reseal —
at the `47fe0561…` seal it was `rustc 1.102.0-nightly (c82ce1563 2026-11-27)`
(`rustc +nightly --version`); the same string is carried in both manifests
as `nightly_packer_toolchain`. If a rebuild produces a different image,
check this first: nightly moved → reseal deliberately, don't re-litigate
determinism.

Expected Milestone 5 release image SHA-256 (JIT-rendered `varoom` + 2 KiB JIT slots + telemetry + games):

```
47fe05610c668308432de8de750764ae82cd908689573ea85a2f26cc85c38d68  target/temple-rust.img  (TempleOS conversion program started: Kernel/QSort.HC + KDate.HC faithful Rust ports in src/templeos/; supersedes 218ca8b6… poker doodle words)

Historical anchors: r18 = 8809678b0416576619b15d50f193c2645dddf0ac49453f2c85359aaace2b4b92,
r17 = 0b6ed6a735e6d7e2ee9a3b7bbd926ffa63a3be485c8434cd2bfed6fc42f8c75d,
r16b = 67c0d80877787332adc69c0325c6e34351da912f5842f32254388b905ede701c,
r16 = e6b63a9b7873bf19415347b5bc6ca19289f1851d582781a4032873415b3c6dc4,
r15 = 54f489f96006744cbda376fbdf27bb0b2bba9cbc37098652f9ce974b17ad9ab1,
M5 = 1ae75b7e4457a0bd13bcc3c76701b86c549c3bde0d9b5688f1bf50616ceda9df.
```

Historical telemetry + two-game image (`inspect-telemetry-freeze` tag at `60b40c0`):

```
99cb10c1f2bd9e75f1b43e5accde9cf41d60d65ac5f9f657d23dd79499b9c05f  (inspect release image)
```

Historical TEMPLE MAZE image (`temple-maze-freeze` tag):

```
e5d9b3dfec8cc5a8fca4a7b5f7701f05277cd3228693de7481a5f0be4d21b959  (maze release image)
```

Historical Milestone 3 anchor (`milestone-3-freeze` tag at `74aca82`):

```
a5f083dbf2dd809884d9367827b59517b105fc99510914a7beb73ef2697e4dab  (Milestone 3/4 image)
```

Historical Milestone 2 anchor (`milestone-2-freeze` tag at `c411361`):

```
5c5c0ed4ebccaf9baf0dc987721e7e39d88609c423c9e6bf95c583d88f4b8302  (Milestone 2 image)
60cba86979129234ce3aa3ebf9b0bc727a7d40b896ebeb2cf0203b0f77f84fbd  (Milestone 2 snapshot)
```

Historical Milestone 0/1 anchor (`milestone-1-freeze` tag at `65dd2b3`, manifest
preserved in `RELEASE-MANIFEST-M1.json`):

```
959404d644d796b3940edeabdf915c396bc062d15e8b7c4e78962acf3417dff7  (Milestone 0/1 image)
63090474f4517ee9dfdc9f70d28ba7e3a320a69a71b99e25fbda1f6b861555db  (Milestone 1 snapshot)
```

## Gate 0 — Independent SHA-256 vectors (`src/crypto.rs`)

```bash
python3 -m engine.test_sha256_vectors
```

Expected: `SHA256_PREFIX_VECTORS: ALL_PASS` and `SHA256_VECTORS: ALL_PASS`
(NIST vectors + block boundaries `0..=256`B against `hashlib.sha256`, plus the
64-bit wire-prefix helper).

## Gate 1 — Milestone 0 (JIT + STATE frame)

```bash
python3 tools/final_check.py
```

Expected:

```
MILESTONE0_JIT: PASS
MILESTONE0_STATE_FRAME: PASS
FINAL_MILESTONE0: ALL_PASS
```

## Gate 2 — COM1 conformance (15 gates)

```bash
python3 -m engine.test_conformance
```

Expected: `CONFORMANCE: ALL_PASS` (STATE validity & self-check, stable `boot_id`,
sequence echo, malformed-frame tolerance, `oob_safe` bounds-checked `host()`,
bench bounds, explicit `FRAME_TOO_LONG` at `n=21` and `n=22` without panic,
exact-name staged bench roundtrip, corrupt-stage SHA rejection, policy accept,
promote + live STATE verification, O(1) revert + live STATE verification,
ledger hash chain, and active-socket timeout + stale-frame discard + STATE
reconcile).

## Gate 3 — SELF_MODEL chain (genesis / restart / tamper)

```bash
python3 -m engine.test_self_model_chain
```

Expected: `SELF_MODEL_CHAIN: ALL_PASS`

## Gate 4 — Milestone 1 autonomous runner

```bash
python3 -m engine.test_autonomous
```

Expected: `AUTONOMOUS_MILESTONE1: ALL_PASS`

## Gate 5 — Milestone 2 adversarial verification (5 candidates x 4 inputs x 11 runs)

```bash
python3 -m engine.test_adversarial
```

Expected:

```
PASS  no_promotion_client_blocks_promote_and_revert
PASS  m2_good_accepted
PASS  m2_overfit_rejected_for_multi_input_only
PASS  m2_timebomb_rejected_for_repeat_only
PASS  m2_corrupt_rejected_for_state_only
PASS  m2_ret_cheat_rejected_for_return_only
PASS  all_five_promotion_and_anchor_boundaries_held
PASS  active_kernel_slot_unchanged
PASS  experiments_ledger_hash_chain_valid
PASS  fresh_process_replay_m2_and_m1_reproducible
ADVERSARIAL_MILESTONE2: ALL_PASS
```

## Gate 6 — Milestone 3 SHA-256 state digest coverage (20 gates)

```bash
python3 -m engine.test_state_digest
```

Expected: `STATE_DIGEST_MILESTONE3: ALL_PASS`. Mutates each covered kernel
component through existing shell/protocol commands and asserts the digest
changes; also proves repeated digest computation does not mutate state. See
`docs/MILESTONE-3.md` for the exact 7,636-byte coverage and exclusions.

## Gate 7 — Milestone 4 gated local-LLM loop (14 gates)

```bash
python3 -m engine.test_llm_loop
```

Expected: `LLM_LOOP_MILESTONE4: ALL_PASS`. Uses a scripted fake model (reproducible)
to prove static rejection, cheat rejection, genuine acceptance, the 5-attempt
cap, zero promotion calls, and that frozen Milestone 1–3 receipts are untouched.
The exact HolyRust grammar given to the model is in `docs/MILESTONE-4.md`; it is
derived from `src/jit.rs`, not from any external project of the same name.

Optional live demo (nondeterministic, defaults to local Ollama; supports any
OpenAI-compatible endpoint via `TEMPLE_LLM_BASE_URL` / `TEMPLE_LLM_API_KEY`):

```bash
python3 tools/run_llm_loop.py
python3 tools/authorize_promote.py --sock /tmp/temple-com1.sock
```

## Gate 8 — Milestone 5 `varoom` JIT shader optimization + human promote/revert + endpoint redaction (12 gates)

```bash
python3 -m engine.test_varoom_m5
```

Expected: `VAROOM_MILESTONE5: ALL_PASS`. Verifies that `varoom_v0` contains real
road math with zero fake sleep loops, rejects a curb-skipping cheat, accepts
both loop-invariant hoisting and 5-arg `host(3,...)` horizontal span
vectorization across 4 road states, proves `NoPromotionClient` blocks AI
self-promotion, proves human `authorize_promote` hot-swaps `SLOTS[0]` live and
`authorize_revert` rolls back in O(1), and verifies pluggable OpenAI-compatible
API-key redaction. See `docs/MILESTONE-5.md`.

# Read-only telemetry — `inspect`

At `holy>` type `inspect`. It prints (to framebuffer and COM1) `kernel_version`,
`boot_id`, `tick`, `cycle_counter_rdtsc`, `active_hook`, active/staging/prev
slot names and 16-hex hash prefixes, `slot_generation`, `state_crc`,
`framebuffer_crc`, framebuffer dimensions, `jit_ready`, skill-slot usage and
`host_table_entries`. It resets the right-pane cursor and renders with fixed
glyph blits, so two consecutive calls report the same `state_crc`.

# Native games — TEMPLE MAZE and DIAMOND DROP

These are original homages written in Ring-0 Rust, **not** ports of TOOM, DOOM,
or any TempleOS game. No upstream code was copied and no license was assumed.

## DIAMOND DROP

At `holy>` type `blocks`. Controls: `a`/`d` move, `w` (or space) rotate, `s`
soft-drop, `q` quits. A 10×16 integer grid with five original piece shapes,
row clearing and a score; deterministic LCG piece picker seeded from `RDTSC`.
Implemented in `src/blockdrop.rs` with no floats, no allocation, no new
dependency. See `docs/GAME-TOOM-HOMAGE.md`.

## TEMPLE MAZE

At the `holy>` prompt, type `maze`. Controls: `w`/`s` move, `a`/`d` turn, `q`
quits. This is an original fixed-point raycaster homage, **not** TOOM/DOOM —
see `docs/GAME-TOOM-HOMAGE.md`. It is compiled into the kernel image, so this
release has a new image hash.

A second native game, **DIAMOND DROP** (`blocks`), is an original falling-block
puzzle in `src/blockdrop.rs`: 10×16 integer grid, five shapes, row clearing,
score, `a`/`d` move, `w` rotate, `s` drop, `q` quit. Also an homage, not a port.

## Gate 9 — Milestone 5 VLM game agent (10 gates, zero kernel change)

```bash
python3 -m engine.test_vlm_agent
python3 tools/run_vlm_agent.py --game blocks --steps 8   # live, nondeterministic
```

Expected: `VLM_AGENT_MILESTONE5: ALL_PASS`. Real QEMU frames go to a local
vision model; keys return over COM1; every step is hash-chained. See
`docs/MILESTONE-5.md`.

## Gate 10 — standalone verifier + held-out inputs (8 gates)

```bash
./target/debug/tool_verify_receipt data/varoom-receipt-m5.jsonl
python3 -m engine.test_heldout_verifier
python3 -m engine.test_heldout_leak
python3 -m engine.test_flapbat
```

Expected: `RECEIPT_VERIFIER: ALL_PASS`,
`HELDOUT_VERIFIER_MILESTONE5: ALL_PASS`, `HELDOUT_LEAK_MILESTONE5: ALL_PASS`.
The exact boundary of what the verifier proves is in `docs/VERIFIER-CLAIMS.md`.

## Known boundaries

- Response frames are capped at 512 bytes. `bench <name> 11 [arg]` fits; `n >= 21`
  returns `ERR ERROR code=FRAME_TOO_LONG`. No multi-frame mechanism exists.
- `STATE.state_crc`, `BENCH.s0`/`s1`, and `reset_scratch.state_crc` carry a 16-hex
  (64-bit) SHA-256 prefix; full 32-byte digests are compared internally for
  `sok` and `state_selfcheck`. `STATE` slot hashes are also 16-hex prefixes for
  frame budget; full 64-hex digests are verified on staging, `BENCH`, `promote`,
  and `revert`.
- `kernel_state_digest()` is a SHA-256 fingerprint of enumerated structures, not
  a whole-machine integrity proof and not hardware memory protection.
- `RDTSC` cycles under QEMU are execution receipts, not portable benchmarks.
- Everything runs in Ring 0 with RWX JIT pages. This is a toy kernel, not a
  production OS.
