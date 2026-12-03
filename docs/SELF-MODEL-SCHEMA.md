# TempleRust SELF_MODEL Ledger Schema

**Status:** Draft contract — specification only  
**Schema version:** `templerust.self_model/v1`  
**Owner:** Mac-side user-space experiment engine  
**Authority:** Kernel receipts are evidence of observed execution state; host records are evidence of experiment orchestration and policy decisions.

## 1. Purpose and trust boundary

`SELF_MODEL` is a persistent, append-oriented ledger describing the kernel's observed identity, capabilities, installed skills, benchmark history, failures, and experiment outcomes.

The ledger MUST distinguish:
- **Kernel-observed facts:** values returned in validated COM1 frames.
- **Host-observed facts:** source hashes, build identifiers, VM configuration, timestamps, raw benchmark samples, and validation output.
- **Host decisions:** candidate accepted/rejected/inconclusive and whether promotion was authorized.
- **LLM proposals:** untrusted suggestions, never authoritative evidence.

An LLM-generated description MUST NOT populate a kernel-observed field. If a value has no corresponding validated receipt, store it as unknown/null or label it as a host observation.

## 2. Persistence model

Use newline-delimited JSON (JSONL) for the append-only event ledger, plus an optional materialized `self_model.json` snapshot rebuilt from the events.

- `events.jsonl`: append-only; one canonical JSON object per line.
- `self_model.json`: rebuildable projection; never the sole source of truth.
- `artifacts/`: source files, compiled images, raw benchmark output, and validation reports addressed by SHA-256.

Each event contains `event_id`, `schema_version`, `event_type`, `recorded_at`, `previous_event_hash`, and `event_hash`.

`event_hash` is SHA-256 over the canonical UTF-8 JSON encoding of the event with the `event_hash` field omitted. Canonicalization MUST use sorted object keys, UTF-8, no insignificant whitespace, and a single documented number/string encoding policy. The first event uses `previous_event_hash: null`; every subsequent event references the prior event hash.

This hash chain is tamper-evident, not physically immutable: an actor able to rewrite the entire ledger can recompute it. Preserve independent backups or signed checkpoints if stronger auditability is required.

## 3. Top-level snapshot shape

```json
{
  "schema_version": "templerust.self_model/v1",
  "kernel": {},
  "connection": {},
  "capabilities": [],
  "skills": [],
  "experiments": [],
  "latest_event_hash": null,
  "updated_at": null
}
```

### 3.1 `kernel`

```json
{
  "kernel_version": "string",
  "protocol_version": "TR1",
  "boot_id": "string",
  "last_tick": 0,
  "active_hook": "string",
  "slot_generation": 0,
  "last_state_receipt_id": "string"
}
```

All values in this object are derived from validated `STATE` receipts. Missing kernel fields remain null; they are not inferred.

### 3.2 `connection`

```json
{
  "transport": "serial",
  "port_label": "COM1",
  "baud_rate": 115200,
  "last_seen_at": "2026-01-01T00:00:00Z",
  "last_valid_sequence": 0,
  "invalid_frame_count": 0,
  "timeout_count": 0
}
```

Connection diagnostics are host observations, not kernel claims.

### 3.3 `capabilities`

Each capability has:
- `name`
- `status`: `available`, `unavailable`, or `unknown`
- `source_receipt_id`
- `observed_at`

Only capabilities explicitly advertised by the kernel or proven by a successful protocol operation may be marked `available`.

### 3.4 `skills`

A skill record represents one named skill and its version history:

```json
{
  "name": "wave",
  "active_version_hash": "64-hex-sha256-or-null",
  "staging_version_hash": "64-hex-sha256-or-null",
  "previous_version_hash": "64-hex-sha256-or-null",
  "versions": [
    {
      "version_hash": "64-hex-sha256",
      "source_hash": "64-hex-sha256",
      "git_or_src_hash": "64-hex-sha256",
      "artifact_hash": "64-hex-sha256",
      "created_at": "2026-01-01T00:00:00Z",
      "status": "candidate",
      "baseline_cycles": null,
      "candidate_cycles": null,
      "framebuffer_crc": null,
      "benchmark_receipt_ids": [],
      "validation_receipt_ids": [],
      "promotion_receipt_id": null,
      "revert_receipt_id": null
    }
  ]
}
```

Hash definitions:
- `source_hash`: SHA-256 of the exact source bytes supplied to the compiler.
- `git_or_src_hash`: Git commit SHA when source is committed; otherwise SHA-256 of a canonical source manifest. Do not put a Git SHA in this field if no Git commit exists.
- `artifact_hash`: SHA-256 of the exact compiled bytes staged in the kernel.
- `version_hash`: MUST equal `artifact_hash` in v1 unless a documented composite identity scheme is adopted.

`baseline_cycles` and `candidate_cycles` are median cycle counts for the corresponding comparable benchmark sets. Raw samples remain in the experiment record. `framebuffer_crc` is the exact output checksum used for equality checking; the checksum algorithm and pixel serialization must be recorded in the benchmark configuration.

Allowed version statuses:
- `candidate`
- `validated`
- `active`
- `previous`
- `rejected`
- `reverted`
- `superseded`
- `unknown`

A status transition MUST be backed by an event and, where applicable, a kernel receipt.

## 4. Experiment record

```json
{
  "experiment_id": "uuid",
  "skill_name": "wave",
  "baseline_hash": "64-hex-sha256",
  "candidate_hash": "64-hex-sha256",
  "source_hash": "64-hex-sha256",
  "git_or_src_hash": "64-hex-sha256",
  "artifact_hash": "64-hex-sha256",
  "status": "inconclusive",
  "objective": "Reduce median cycles without changing deterministic output",
  "hypothesis": "string",
  "benchmark": {
    "harness_version": "string",
    "kernel_version": "string",
    "boot_id": "string",
    "slot_generation": 0,
    "vm_config_hash": "64-hex-sha256",
    "input_hash": "64-hex-sha256",
    "reset_policy": "string",
    "cycle_source": "string",
    "runs_requested": 11,
    "runs_completed": 11,
    "baseline_cycle_samples": [],
    "candidate_cycle_samples": [],
    "baseline_cycles": null,
    "candidate_cycles": null,
    "baseline_framebuffer_crc": "string",
    "candidate_framebuffer_crc": "string",
    "framebuffer_match": false,
    "baseline_failures": 0,
    "candidate_failures": 0,
    "improvement_fraction": null,
    "dispersion": {}
  },
  "receipts": {
    "stage_receipt_id": null,
    "baseline_bench_receipt_ids": [],
    "candidate_bench_receipt_ids": [],
    "validation_receipt_ids": [],
    "promotion_receipt_id": null,
    "revert_receipt_id": null
  },
  "decision": {
    "result": "inconclusive",
    "policy_version": "promotion-policy/v1",
    "reasons": [],
    "authorized_at": null,
    "authorized_by": "host-policy-engine"
  },
  "created_at": "2026-01-01T00:00:00Z",
  "completed_at": null
}
```

Experiment status is one of:
- `proposed`
- `building`
- `staged`
- `validating`
- `benchmarking`
- `eligible`
- `promoted`
- `rejected`
- `inconclusive`
- `reverted`
- `failed`

Decision result is one of `accept`, `reject`, or `inconclusive`.

## 5. Receipt model

Every parsed protocol response that changes or reports kernel state MUST be preserved as a receipt. Preserve the exact raw line bytes (or their hex/base64 representation) and parsed fields.

```json
{
  "receipt_id": "uuid",
  "source": "kernel_com1",
  "protocol": "TR1",
  "boot_id": "string",
  "sequence": 42,
  "response_type": "BENCH",
  "status": "OK",
  "raw_line_sha256": "64-hex-sha256",
  "raw_line_base64": "string",
  "crc32": "8-hex-digits",
  "parsed_payload": {},
  "received_at": "2026-01-01T00:00:00Z",
  "previous_event_hash": "64-hex-sha256-or-null",
  "event_hash": "64-hex-sha256"
}
```

A receipt is accepted only after COM1 framing, sequence, syntax, and CRC32 validation. Preserve rejected raw frames separately in diagnostics; never treat them as valid receipts.

Receipts are not cryptographically authenticated by CRC32. If hostile-host or hostile-device threat models become relevant, add message authentication/signatures with provisioned keys; do not describe the v1 CRC as authentication.

## 6. Promotion policy

Policy identifier: `promotion-policy/v1`.

A candidate is eligible only when all conditions hold:

1. At least 11 successful baseline runs and 11 successful candidate runs.
2. Same kernel version, boot ID, VM configuration hash, input hash, benchmark harness version, reset policy, cycle source, and framebuffer dimensions.
3. Both sets contain exactly the requested number of completed runs; no hidden omission of failed runs.
4. Zero candidate traps, timeouts, watchdog expirations, or validation failures.
5. Baseline and candidate framebuffer CRC values match exactly for deterministic visual tasks.
6. Candidate median cycle count is at least 5% lower than baseline median.
7. Source hash, build/artifact hash, staging receipt, and all benchmark receipts are present and mutually consistent.

Formula:

```text
improvement_fraction =
    (baseline_median_cycles - candidate_median_cycles)
    / baseline_median_cycles
```

Accept only when `improvement_fraction >= 0.05`.

The host MUST calculate medians from raw samples. It MUST retain all samples and report dispersion (at minimum median absolute deviation). If the observed improvement is close to the measured noise floor, repeat the experiment or mark it `inconclusive`.

If framebuffer output is nondeterministic, exact CRC equality MUST NOT be silently waived. Define a separate deterministic output oracle and a separately versioned policy before allowing such a benchmark to authorize promotion.

Passing the policy makes a candidate **eligible**; it does not itself change the kernel. The host then issues an explicit promotion request with expected hashes. Only a validated kernel promotion receipt changes the snapshot's active version.

## 7. State reconciliation

On every connection and after every timeout, host restart, kernel reboot, promotion, or revert:

1. Query `state`.
2. Validate the complete response frame.
3. Compare `boot_id`, active/staging/previous hashes, and `slot_generation` with the ledger.
4. Append a reconciliation event describing matches and discrepancies.
5. Update the materialized snapshot only from validated receipts.
6. If state conflicts with the ledger, mark affected versions `unknown` until resolved; never invent a successful promotion or revert.

A changed `boot_id` means cycle samples from different boots are not directly comparable unless the benchmark contract explicitly establishes comparability.

## 8. Stigmergic trace

The append-only event stream is the shared environmental memory. Each event SHOULD include:
- `event_type`
- `skill_name`
- `experiment_id`
- `observed_state`
- `objective`
- `result`
- `receipt_ids`
- `event_hash`

Later processes may use traces to choose what to investigate, but traces are evidence only to the extent that they link to validated receipts. LLM-authored hypotheses and summaries MUST be stored under a clearly labeled proposal/annotation field and MUST NOT overwrite kernel-observed facts.

## 9. JSON validation requirements

The implementation MUST validate:
- exact `schema_version`;
- enumerated status values;
- SHA-256 strings as 64 hex characters;
- CRC32 strings as 8 hex characters;
- nonnegative integer cycle counts and run counts;
- `runs_completed <= runs_requested`;
- required receipt references;
- event hash-chain continuity;
- uniqueness of `event_id` and `receipt_id`;
- valid timestamps in RFC 3339 UTC form.

Unknown optional fields MAY be preserved for forward compatibility. Unknown enum values MUST be rejected or quarantined, not silently coerced.

## 10. Honest claims enabled by this ledger

With this schema, the project may claim that it records reproducible, receipt-backed experiments and can compare candidate skill versions under an explicit promotion policy.

It may not claim general intelligence, self-understanding, autonomous goal formation, or guaranteed improvement merely because it stores a self-model or runs an iterative code-generation loop.
