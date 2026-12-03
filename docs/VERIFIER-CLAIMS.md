# What the verifier proves — and what it does not

This is the honest boundary of `tools/verify_receipt.py`. Read this before
presenting any receipt as independently verified.

## What it actually proves

Given a JSONL ledger as input, the pure-stdlib checker independently re-derives:

1. **Hash-chain integrity.** Every `event_hash` equals SHA-256 of the canonical
   event body (all fields except `event_hash`), and every
   `previous_event_hash` equals the prior event's hash. A mid-ledger edit is
   detected.
2. **Internal decision consistency.** For each `experiment` event it recomputes
   per-input medians from raw `cycles[]`, recomputes the minimum improvement
   fraction, and checks the recorded `improvement_fraction`, `reasons` and
   `result` against the measured pixel/return/repeat/state flags. A verdict that
   contradicts its own samples is detected.
3. **Source and promotion integrity.** For `llm_attempt` events it recomputes
   `sha256(source)` and checks the recorded `source_sha256`; it checks
   `promote_calls == 0` and `promotion_authorized == False` everywhere.
4. **Image seal as recorded.** It checks `release_anchor.image_sha256 ==
   final_active_image.sha256`, `unchanged == True`, and that the hash is either
   the current manifest image or one of the manifest's historical images.

## What it does NOT prove

- **The samples really came from the kernel.** Anyone who controls the host
  engine controls the numbers written into `cycles[]`. The verifier proves the
  ledger is internally consistent, not that the recorded execution happened.
  This is the same boundary already stated in `docs/COM1-PROTOCOL.md`: the host
  must treat kernel output as untrusted until framed/validated, and a checksum
  is not authentication.
- **The binary image hash is not bit-for-bit reproducible.** The verifier reads hashes
  from receipts and `RELEASE-MANIFEST.json`; it does **not** hash
  `target/temple-rust.img`. Rebuilding from a clean clone produces a working
  kernel, but Cargo debug metadata and bootloader packaging cause its SHA-256
  hash (`dde18294...`) to differ from the session anchor (`1ae75b7e...`). The
  anchor records the exact binary tested in our session, not a deterministic
  compilation output.
- **The whole ledger could not be rewritten.** Someone with write access can
  regenerate every hash from genesis. The chain is tamper-*evident* against
  partial edits, not immutable, and there is no external timestamp anchor or
  signature.
- **Held-out inputs eliminate overfitting.** They narrow the window: the
  proposer sees `SEARCH_INPUTS = [0,1,2,3]`, while
  `HELDOUT_INPUTS = [5,7,11,13,17,19,23,29]` are fixed in `engine/heldout.py`
  and run only in the final verdict. If the candidate generator could read that
  file, or the list leaked into a prompt/log, the gap reopens.
- **Functional equivalence in general.** Equivalence here means
  `framebuffer_crc` + return value + repeat consistency + the 10,708-byte
  SHA-256 state fingerprint across the tested inputs. It is not formal
  equivalence, and `RDTSC` under QEMU is a controlled execution receipt, not a
  portable hardware benchmark.

## Clean-clone check (2026-11-29)

```
git clone /Users/ioanganton/temple-rust <tmp>/temple-rust
cd <tmp>/temple-rust
python3 tools/verify_receipt.py data/varoom-receipt-m5.jsonl \
  data/llm-receipt-m4.jsonl data/adversarial-receipt.jsonl data/vlm-agent-receipt.jsonl
# RECEIPT_VERIFIER: ALL_PASS
```

Clone HEAD `af0dd88`, clean tree, **no** `target/` directory. The verifier
passed with no build artifacts and no mutable ledgers present, which shows it
depends only on tracked files. This is a clean-clone check on the same Mac, not
a cross-machine attestation.

## Held-out leak check

`python3 -m engine.test_heldout_leak` (`HELDOUT_LEAK_MILESTONE5: ALL_PASS`)
scans the system prompt, the live demo goal, and every recorded `goal`/
`feedback` field for explicit held-out set disclosure, requires a negative
control to fire, and verifies that `run_loop` calls
`ho.assert_no_leak([goal, feedback])` before each LLM call. Raw digits inside
shader source (for example `arg*29`) are intentionally not treated as leaks.

## How to check it (outside reader commands)

If you have downloaded a release tarball and want to independently audit these claims, run these commands from the unpacked root:

### 1. Verify the kernel image binary matches the release anchor
```bash
shasum -a 256 target/temple-rust.img
```

**NOTE ON REPRODUCIBILITY & IMAGE HASHES:**
- **Release session anchor:** `1ae75b7e4457a0bd13bcc3c76701b86c549c3bde0d9b5688f1bf50616ceda9df` (the exact binary tested in our session).
- **Clean rebuild from clone:** `dde18294d334acb487cb4a36e6cdc8b690b59654341b4309ceb6cd5225c96f1a`.
- **Why they differ:** Cargo debug metadata, local mtime/path differences in the `bootloader` crate, and UEFI/BIOS staging order cause binary build hashes to vary across different host toolchain invocations. Rebuilding from source produces a fully functional, verified kernel, but it is **not bit-for-bit reproducible** to the exact release anchor byte. The manifest tracks both the historical release anchor and the current local rebuild path.


### 2. Run the standalone receipt verifier (zero engine dependencies)
```bash
python3 tools/verify_receipt.py data/varoom-receipt-m5.jsonl \
  data/llm-receipt-m4.jsonl data/adversarial-receipt.jsonl data/vlm-agent-receipt.jsonl
# Expected: RECEIPT_VERIFIER: ALL_PASS
```

### 3. Run the complete test suite (builds image, runs all 11 automated suites)
```bash
cargo kernel
cargo +nightly image
python3 -m engine.test_sha256_vectors
python3 tools/final_check.py
python3 -m engine.test_conformance
python3 -m engine.test_self_model_chain
python3 -m engine.test_autonomous
python3 -m engine.test_adversarial
python3 -m engine.test_state_digest
python3 -m engine.test_llm_loop
python3 -m engine.test_varoom_m5
python3 -m engine.test_vlm_agent
python3 -m engine.test_heldout_verifier
python3 -m engine.test_heldout_leak
```

### 4. Test the clean-clone assumption yourself
```bash
CLONE=$(mktemp -d)/temple-rust
git clone https://github.com/... "$CLONE"   # or copy the tarball root
cd "$CLONE"
python3 tools/verify_receipt.py data/varoom-receipt-m5.jsonl
# Expected: PASS (no target/ image needed for verifier)
```

