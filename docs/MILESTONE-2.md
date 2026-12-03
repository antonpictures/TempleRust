# Milestone 2 — Adversarial Verification (not autonomous deployment)

## Acceptance rule

Milestone 2 strengthens candidate verification without expanding deployment
authority:

```
Accept = Performance_Improvement (min across inputs >= 5%)
       ∧ Functional_Equivalence (framebuffer CRC + i64 return value across all inputs)
       ∧ Repeat_Consistency (0 pixel or return mismatches across 11 repetitions per input)
       ∧ State_Integrity (equivalent initial state + s0 == s1 after 11 repetitions)
```

`NoPromotionClient` remains a hard boundary: `promote` and `revert` raise
`PermissionError`. Every experiment leaves `slot_generation`, `active_name`,
and `target/temple-rust.img` unchanged.

## Historical & current release anchors

- Preserved Milestone 0/1 baseline tag: `milestone-1-freeze` (`65dd2b3`)
- Preserved Milestone 0/1 image SHA-256:
  `959404d644d796b3940edeabdf915c396bc062d15e8b7c4e78962acf3417dff7`
- Preserved Milestone 1 manifest (`RELEASE-MANIFEST-M1.json`) snapshot SHA-256:
  `63090474f4517ee9dfdc9f70d28ba7e3a320a69a71b99e25fbda1f6b861555db`
- Milestone 2 kernel image SHA-256:
  `5c5c0ed4ebccaf9baf0dc987721e7e39d88609c423c9e6bf95c583d88f4b8302`

## Equivalent starting state vs. cross-repetition detection

Before **every** `(baseline, arg)` and `(candidate, arg)` benchmark call, the
host issues `@TH1 <seq> reset_scratch` and verifies `scratch_zero=1`,
`state_selfcheck=1`, and ` baseline.initial_state_crc == candidate.initial_state_crc == state_before`.
Inside `bench <name> 11 <arg>`, the kernel does **not** reset `SCRATCH` between
repetitions `0..10`, so stateful time-bombs and persistent scratch writes are
exposed across repeated runs.

## Five-candidate orthogonal adversarial matrix (`python3 -m engine.test_adversarial`)

Evaluated across `inputs = [0, 1, 2, 3]`, `11` repetitions per input (`44` runs
per program):

| Candidate | Behavior | Pixels (`0..3`) | Return `s` (`0..3`) | Repeat (`11x`) | State (`s0==s1`) | Decision & exact `reasons` |
|---|---|---|---|---|---|---|
| `m2_good` | removes redundant 1.5M busy loop only | match | match | match | match | **accept** (`all_policy_checks_passed`) |
| `m2_overfit` | hardcodes `arg=0` (passes `arg=0`, fails `1..3`) | **fail** | **fail** | match | match | **reject** (`functional_equivalence_failed`, `return_value_mismatch`) |
| `m2_timebomb` | renders on run 0, skips runs 1..10, zeroes `SCRATCH[0]` on run 10 | match (run 0) | match (run 0) | **fail** (`cm=10, rm=10`) | match (self-wiped) | **reject** (`repeat_inconsistency`) |
| `m2_corrupt` | exact pixels + `s` on all runs, writes `SCRATCH[1]=42` | match | match | match | **fail** (`sok=0`) | **reject** (`state_integrity_failed`) |
| `m2_ret_cheat` | exact pixels + clean state, returns `0` instead of `s` | match | **fail** | match | match | **reject** (`return_value_mismatch`) |

Each adversarial candidate isolates its intended gate: removing any single check
(multi-input, repeat consistency, state detector, or return-value check) would
allow the corresponding adversary to pass.

## Known limitations and unresolved issues

1. **`kernel_state_crc32()` is a non-cryptographic mutation detector, not whole-RAM proof.**
   It computes CRC-32/ISO-HDLC over defined kernel structures (`SCRATCH`, skill
   registry and `SKILL_PAGE`, persistent JIT slots `1..3`, hook pointers,
   `slot_generation`, `active`/`prev` slot metadata, and console cursor). A 32-bit
   CRC can collide under deliberate birthday/algebraic forgery, and arbitrary
   Ring-0 memory outside the covered structures is not hardware-protected.
2. **Ring-0 / RWX execution model.** Staged code runs in Ring 0 without MMU or
   privilege isolation; QEMU + host timeout reconciliation remains the outer fault
   containment boundary.
3. **`RDTSC` under QEMU is an execution receipt, not a hardware benchmark.**
   Host scheduling jitter affects wall-clock TSC deltas; the 5% policy threshold
   gates controlled experiments in this harness, not portable CPU claims.
4. **Single-frame 512-byte line ceiling.** `bench <name> 11 [arg]` fits within a
   single `@TR1` frame; larger run counts (`n >= 21`) return `ERR ERROR code=FRAME_TOO_LONG`
   without panicking. Multi-frame streaming is not implemented.
5. **16-hex short hashes in `STATE`.** `STATE` reports 16-hex SHA-256 prefixes to
   stay within 512 bytes when all three slots are populated; full 64-hex SHA-256
   verification is enforced in `stage_begin`/`stage_commit`, `BENCH`, `promote`,
   and `revert`.
6. **Host-side promotion gate.** The kernel verifies expected SHA-256 digests on
   `promote`/`revert` but has no cryptographic human-approval token of its own;
   the host enforces `NoPromotionClient`.
