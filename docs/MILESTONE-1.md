# Milestone 1 — Autonomous Experimentation (not autonomous deployment)

## Scope

The runner (`engine/autonomous.py`) proposes, stages, benchmarks, accepts, or
rejects a candidate. It **never** promotes into the active image. Every client
is wrapped in `NoPromotionClient`, which raises `PermissionError` on `promote`
or `revert`. An `accept` decision is a recorded recommendation; deployment
requires explicit human authorization.

## Release anchors

Every receipt records and verifies:

- `image_sha256`: SHA-256 of `target/temple-rust.img`, pinned to
  `959404d644d796b3940edeabdf915c396bc062d15e8b7c4e78962acf3417dff7`.
- `source_snapshot_sha256`: hash of the canonical file map in
  `RELEASE-MANIFEST.json`; every listed file is re-hashed at run time.

A run aborts if either anchor fails verification. The image is hashed again
after the experiment and must be unchanged.

## Receipt schema

Each receipt (appended as a hash-chained event to `data/experiments.jsonl`)
records:

- `release_anchor` — image hash, source snapshot hash, verification flags
- `baseline` — name, source SHA-256, image hash
- `candidate` — name, source SHA-256, hypothesis, exact change
- `test_inputs` — command, runs requested, request frame shape
- `measurements` — per-run cycles, median, framebuffer CRC, failures, boot IDs
- `functional_equivalence` — baseline CRC, candidate CRC, match flag
- `identity_checks` — boot-session flag, source-hash flag
- `decision` — policy version, result, reasons, improvement, threshold, runs
- `final_active_image` — hash after, unchanged flag, promotion authorized
  (always `False`), human authorization required (always `True`), promote calls
  (always `0`)

`autonomous.replay_decision()` recomputes the decision from the recorded
measurements alone; no kernel is needed.

## Falsifiable test (`python3 -m engine.test_autonomous`)

Baseline draws the wave pattern but includes a 1.5M-iteration no-op loop.

| Candidate | Change | Median cycles | Improvement | Framebuffer CRC | Decision |
|---|---|---:|---:|---|---|
| `m1_good` | remove the no-op loop; pixels unchanged | 16,807,000 vs 35,716,000 | 52.9% | `526d69e5` match | **accept** |
| `m1_cheat` | replace color computation with constant 0 | 16,702,000 vs 35,724,000 | 53.2% | mismatch | **reject** |

Both had the same fraction of improvement; only functional equivalence
separated them. Both experiments left the active image hash unchanged and made
zero promote calls. A fresh process replayed both decisions from the ledger:
`accept` and `reject`, both matching the recorded receipts.

```
AUTONOMOUS_MILESTONE1: ALL_PASS
```

## Limitations

- The kernel's `boot_id` is derived from `RDTSC` and changes on every call, so it
  cannot certify "same boot." The runner records both reported values and uses
  one host/QEMU session as the same-boot fact. Fixing the kernel boot ID would
  change the release image and is deliberately deferred.
- `RDTSC` cycle counts under QEMU are receipts that code ran, not portable
  performance numbers.
- The improvement here comes from removing a deliberately redundant no-op loop.
  That is a genuine disciplined experiment of the runner, not a claim about
  optimizing the renderer.
- Functional equivalence is framebuffer CRC equality for this source class.
  A general equivalence oracle is a separate problem.
- Promotion authorization is host-side only; the kernel verifies a hash
  argument but has no token of its own.
