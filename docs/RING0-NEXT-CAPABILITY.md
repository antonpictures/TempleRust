# Next Ring-0 Capability — Design (not yet implemented)

Three candidates, ranked by leverage under the hard constraints:
`no_std`, ring-0, zero floats, zero heap, 512-byte JIT skill slots, 2 KiB one-off slot.

## A. Multi-slot contention (chosen first)

**Goal:** two swimmers propose competing skills for the same slot; the kernel keeps
the one with lower `rdtsc` cycles that preserves pixel invariants.

**Why first:** reuses `SKILL_PAGE`, `kernel_state_digest()`, and `engine/replay_log.py`
with zero new kernel code. The host already measures `road_kcycles` in `test_varoom_m5.py`.

**Smallest implementation (host-side):**
1. `engine/slot_contention.py`: `contend(candidates, state_crc)` → for each candidate,
   send `save <name> <code>` then `jit <code>`, read `inspect` for cycles, compare
   `framebuffer_crc` from `state`, keep the winner, log `{candidate, cycles, crc, pre, post}`.
2. Loser's slot is reverted with the existing `reset` + re-save of the prior skill —
   no kernel mutant, no promotion authority change.
3. Gate: `engine/test_slot_contention.py` with 3 stub candidates, assert winner has
   min cycles and equal CRC; assert receipt chain verifies; assert image unchanged.

## B. Skill composition

`save combo <name>` chains two existing skills via `exec a;exec b`. Currently `exec`
is single-slot. Would need a small kernel change (new `combo` arm in `src/shell.rs`),
new image hash, and re-anchoring of 20 suites. Higher cost — do after A.

## C. Visual shader / scanner

A JIT radar `save radar ...` using `host(5/6)` sin/cos table + `host(3)` spans.
Fits in one-off slot (2 KiB) but not a 512-byte skill unless branchless and simple.
Demonstration value high; architectural novelty low. Do as a film prop after A.

## Order

A → gate → seal → B (if wanted) → C (film). All host-side until B.
