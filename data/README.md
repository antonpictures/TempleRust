# Ledger snapshots and mutable ledgers

Frozen receipts are tracked; live ledgers are generated at runtime and are
gitignored (`.gitignore`). Every frozen file below validates with
`engine.self_model.chain_ok(path)` except the explicitly marked reconstruction.

## Frozen, verified chains

- `chain-receipt.jsonl` — verified hash chain copied from the live ledger after
  the 2026-11-29 migration (`chain_ok()` True).
- `autonomous-receipt.jsonl` — Milestone 1 autonomous experiment receipts
  (accept/reject with promotion disabled; `chain_ok()` True).
- `adversarial-receipt.jsonl` — Milestone 2 adversarial receipts: five
  orthogonal candidates against the SHA-256 state fingerprint's predecessor
  (`chain_ok()` True).
- `adversarial-receipt-m3.jsonl` — Milestone 2 receipts re-run on the Milestone 3
  image with the SHA-256 state digest (`chain_ok()` True).
- `llm-receipt-m4.jsonl` — Milestone 4 gated-LLM receipts: static rejection,
  cheat rejection, genuine acceptance and the 5-attempt cap (`chain_ok()` True).

## Reconstruction (not a verified chain)

- `events.pre-repair.reconstructed.jsonl` — deterministic reconstruction of the
  broken pre-migration ledger (`chain_ok()` False by design). It is a
  reconstruction, not a byte-exact backup. See `docs/SELF-MODEL-MIGRATION.md`.

## Mutable (gitignored)

- `events.jsonl` — live SELF_MODEL event ledger
- `experiments.jsonl` — current experiment receipts
- `llm-receipt.jsonl` — current gated-LLM ledger

Do not overwrite frozen receipts; new runs go to the mutable files and are
copied to a new dated/versioned frozen file only after the gate passes.
