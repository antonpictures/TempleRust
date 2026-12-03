# HN post draft (plain title, no hype — updated through Milestone 5)

**Title:** TempleRust: A toy Ring-0 Rust kernel where an LLM optimizes a JIT road shader over COM1

**URL:** _(fill in the published repo URL — do not post a local path)_

---

I built a toy `no_std` x86-64 kernel in Rust that boots in QEMU, partly as a
tribute to Terry Davis's "small enough to hold in one head" philosophy. It isn't
a real operating system: everything runs in Ring 0, there is no memory
protection, the JIT pages are RWX, floats/SSE are disabled at compile time, and
the only I/O is a 1280×720 16-color split framebuffer, PS/2 keyboard polling,
and UART COM1 (`0x3F8`).

Inside it is a 600-line x86-64 JIT compiler for a tiny integer language
(26 single-letter variables, `if`/`while`, integer ops, and a 10-entry `host()`
table for pixel/span drawing and Q8.8 `sin`/`cos`) plus three tiny playable
programs (`varoom`, `maze`, `blocks`) and a read-only `inspect` command.

The part I wanted to test is a strict host–kernel split for LLM-proposed code
optimizations:

- **The kernel only reports facts.** Over COM1 (`@TH1 <seq> <cmd>` ->
  `@TR1 <seq> <status> <type> <payload> <crc32>`), it stages candidate source
  with SHA-256 verification, runs `n` benchmark repetitions for a given input
  `arg`, and reports per-run `RDTSC` cycles, left-canvas `framebuffer_crc`, the
  64-bit return value, cross-repetition mismatch counts, and a 64-bit prefix of
  a 10,708-byte SHA-256 fingerprint over kernel scratch/skill/JIT/slot/cursor
  structures.
- **The host owns verification and forbids self-promotion.** Every autonomous or
  LLM run wraps the serial client in `NoPromotionClient`, which raises
  `PermissionError` on `promote` or `revert`. A candidate is accepted only if it
  improves median cycles by >= 5% across 4 distinct inputs × 11 repetitions
  (`44` runs) while matching `framebuffer_crc` pixel-for-pixel, matching return
  values, showing zero cross-run drift, and leaving the kernel state SHA-256
  unchanged. Every attempt is written to a hash-chained JSONL ledger.
- **Real shader target (`holy> varoom`):** Rather than deleting a fake sleep
  loop, `varoom` renders its curving 3D road, grass, and rumble curbs through a
  HolyRust JIT shader. Baseline `varoom_v0` naively recomputes perspective width,
  `sin_q8` curve offset, and curb color inside the inner pixel loop (~31.2M
  cycles/frame). Hoisting scanline invariants out of the inner `x` loop cuts
  bench cycles by ~17%; replacing per-pixel plots with horizontal `host(3,...)`
  spans cuts total bench cycles by ~36% (~4.5x faster shader after subtracting
  the fixed canvas clear), with identical `framebuffer_crc` across all 4 road
  states.
- **Human key-turn hot-swap:** Only an explicit human CLI
  (`tools/authorize_promote.py`) can promote an `accepted` ledger entry into the
  live Ring-0 frame slot (`slot_generation: 0 -> 1`) without rebooting, or
  revert to the previous slot in O(1) (`1 -> 2`).

What is actually tested (`REPRODUCE.md`, 9 automated gates):

- `test_sha256_vectors`: NIST + block-boundary vectors (`0..=256`B) against
  Python `hashlib` (caught a real two-block `len % 64 >= 56` padding bug).
- `test_conformance` (15 gates): CRC-32 framing, sequence echo, `FRAME_TOO_LONG`
  bounds, corrupt-stage SHA rejection, promote/O(1) revert, and active-socket
  timeout + stale-frame reconciliation.
- `test_adversarial` (Milestone 2): 5 orthogonal candidates proving multi-input
  overfit, run-10 self-wiping time-bomb, silent `SCRATCH` corruption, and
  return-value cheats are each rejected for their exact reason. Also caught a
  real kernel bug where `@TH1` commands printed `holy> ` to the console and
  perturbed cursor state between runs.
- `test_state_digest` (20 gates): mutating each covered kernel region moves the
  SHA-256 state fingerprint; observing it (`inspect` / `state`) does not.
- `test_llm_loop` & `test_varoom_m5`: deterministic + live Ollama (`nemotron`)
  and pluggable OpenAI-compatible loop tests, human-only live promotion, tamper
  rejection, and O(1) rollback.

Limits (be skeptical of these):

- QEMU toy only. Ring 0, RWX JIT pages, no MMU isolation, no drivers.
- `RDTSC` inside QEMU measures virtualized TSC deltas with host scheduling
  jitter; it is an execution receipt inside one controlled session, not a
  portable hardware benchmark.
- The SHA-256 state digest covers 10,708 enumerated kernel bytes (64-bit prefix
  on the wire to stay inside the 512-byte single-line frame cap), not whole RAM.
- Equivalence is `framebuffer_crc` + return value + state digest across tested
  inputs, not formal equivalence proof.
- Neither the tiny 473 KB fixed-point aphorism model in the kernel nor the
  external LLM loop is "alive" or self-governing; it is a bounded code-search
  loop where a human holds the deploy key.

Source, build steps, pinned image hashes, and all 9 test suites are in the repo.
Happy to answer questions about the JIT encoder, the COM1 protocol, or the bugs
the adversarial gates caught.
