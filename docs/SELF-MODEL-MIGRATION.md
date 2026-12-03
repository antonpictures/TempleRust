# SELF_MODEL one-time chain migration (2026-11-29)

## What was broken

`engine/self_model.py::append_event()` had two defects:

1. It computed `event_hash` **before** assigning `event_id` from `time.time_ns()`.
   Events that relied on the generated id were hashed without a field that was
   later written to the ledger.
2. It never set `previous_event_hash`. Every event claimed `None` as its parent,
   so `chain_ok()` rejected any ledger with more than one event.

The old ledger could therefore contain events that looked valid individually but
did not establish a continuous history. A valid per-event hash did **not** prove
an unbroken chain.

## What changed

- `append_event()` now copies the caller's dict, assigns `event_id`, reads the
  last `event_hash` in the file, writes `previous_event_hash`, and only then
  computes `event_hash` over the complete event. The caller's dict is not mutated.
- `engine/test_self_model_chain.py` runs a six-step gate: fresh ledger, three
  appends, engine restart in a fresh process, a fourth append, verification from
  genesis, and a tamper test on the second event. `SELF_MODEL_CHAIN: ALL_PASS`.

## The one-time migration

The live ledger at repair time contained two identical `conformance-gate9`
events (the gate-9 test appends the same event on each run). Both were rewritten
in place with corrected hashes and proper parent links. No data was dropped.

**Honesty note:** a byte-exact backup was not captured before the repair. The
pre-repair content is reconstructed deterministically from the known gate-9 test
input (`{"event_id": "conformance-gate9", "kind": "conformance", "gate": 9}`)
using the original buggy algorithm, and saved at
`data/events.pre-repair.reconstructed.jsonl`. It is a reconstruction, not a
salvaged file. `chain_ok()` returns `False` on it, which is the defect being
documented.

Verification after migration:

```
live ledger:            chain_ok = True
pre-repair reconstruction: chain_ok = False
tamper second event:    chain_ok = False
```

The mutable live ledger is intentionally not version-controlled. A frozen copy
of the verified chain is kept as `data/chain-receipt.jsonl` for reproducibility.
