# R14 Diagnostic Plan (2026-12-03)

## Exact r13 build identity

There is **no git repo** in `/Users/ioanganton/TempleRust-standalone`, so there is no commit hash.
The build r13 pass 1 actually ran is identified by:

- image SHA256: `54f489f96006744cbda376fbdf27bb0b2bba9cbc37098652f9ce974b17ad9ab1`
- STANDALONE manifest snapshot: `da78388e8eebabed900e8a87ed0c4e2cf25cbdf2d6fc71a09ef8b10b990290b6`
- relevant host file hashes at that snapshot:
  - `verify.sh` = `e1efede65ea3836a`
  - `engine/replay_log.py` = `42d0e4a763600c5f`
  - `engine/test_llm_decoupling.py` = `43384532ced2a29e`
  - `engine/test_wait_prompt_race.py` = `e619180c7e238dc0`
  - `engine/test_conformance.py` = `14bced7364ae1325`
  - `engine/test_autonomous.py` = `0091d5dea9d22720`

r13 result: `EXIT1=1 EXIT2=0`; pass 1 failed `test_conformance` and `test_autonomous`; pass 2 was ALL_PASS.
Pass-1 per-suite logs were overwritten by pass 2, so the exact traceback is lost. That is the harness bug fixed before r14.

## Harness fix and proof

`verify.sh` now:
- writes per-pass logs to `/tmp/temple-gate-logs/<snapshot16>/<pass>/<suite>.log`;
- archives the whole failing pass to `/tmp/temple-gate-archive/<utc>-<snapshot16>-pass<N>/logs`;
- keeps only the last 5 archives per snapshot;
- supports `TEMPLE_GATE_INJECT_FAIL=<suite>` and `TEMPLE_GATE_SUITES="..."` for diagnostics only (defaults unchanged: 39 suites, no injection).

Injected-failure proof (`/tmp/gate_inject_test.log`):
- `TEMPLE_GATE_SUITES="test_sha256_vectors test_conformance" TEMPLE_GATE_INJECT_FAIL=test_conformance GATE_PASS=diag ./verify.sh`
- exit 1, `[GATE] archived failing logs: /tmp/temple-gate-archive/20261203T164400Z-a6c727c33fb2e76e-passdiag`
- both suite logs survived in that archive.

After this harness edit, manifests re-anchored to:
- STANDALONE 152 `a6c727c33fb2e76e`
- RELEASE 143 `6899147ace95ca74`

## Flake acceptance criterion (fixed BEFORE running repro)

Baseline for repro: the r13 build identity above (image 54f489f9, snapshot da78388e8e); the kernel image is unchanged, and the conformance/autonomous test files are unchanged.

For each of `test_conformance` and `test_autonomous`:

1. **Idle:** 5/5 standalone PASS.
2. **Loaded:** 5/5 standalone PASS while 4 CPU-burner processes run concurrently.
3. If any run fails, capture the exact traceback and treat it as a real race — fix before r14.
4. If 10/10 pass, still do NOT claim “proven non-flaky”; record “5/5 idle + 5/5 loaded, no repro” and proceed to r14.
5. **r14 seal condition:** two sequential `./verify.sh` passes, both `RESULT: ALL_PASS`, both exit 0, with per-pass logs archived, AND the standalone criterion above. No weaker seal.

## Environmental delta to test

- r13 pass 1 was the **cold** run (first after global QEMU kill and lock removal); pass 2 was immediately after and **warm** (page cache, socket paths, bridge binary cached).
- The 25-min autocode tick was already deleted before r13 launch, so it was NOT alive during either pass.
- The GUI QEMU (`-display cocoa`, pid 11934) was alive during both passes; `verify.sh` only kills `-display none`, so it is not the differentiator.

## Open decision (independent of r14)

`docs/SCOPE.md` explicitly refuses UEFI/AHCI/Linux-style boot and declares BIOS+QEMU sealed. `docs/MILESTONE-7.md` lists physical boot gates (UEFI GOP, AHCI/NVMe, APIC/PIC+PIT, physical UART). This contradiction is unresolved and must be decided separately before any physical-hardware robot claim. Do not bury it in gate work.

## Repro results (2026-12-03)

- Idle: `test_conformance` 5/5 PASS, `test_autonomous` 5/5 PASS.
- Loaded (4 CPU burners), before protocol readiness fix: `test_conformance` 4/5 FAIL (`COM1 response timeout` on run 5), `test_autonomous` 5/5 PASS.
- Fix applied: `engine/protocol.py` `TempleClient.__init__` now waits through boot prompt/idle before framed I/O (host-side harness only; kernel image unchanged).
- Loaded after fix: `test_conformance` 5/5 PASS. `test_autonomous` initially failed 5/5 with `release anchor mismatch` (expected; manifests not re-anchored after protocol.py edit).
- Re-anchored manifests: STANDALONE 152 `ba1904cc23475c44`, RELEASE 143 `0d6684c9eb02d560`.
- Loaded after re-anchor: `test_autonomous` 3/5 PASS; 2 failures are `RuntimeError: bench failed ... code=FRAME_TOO_LONG` under CPU contention. This is the kernel's fixed 512-byte `@TR1` frame limit (`src/proto.rs:212-219`), not a COM1 readiness race.

## Block

The acceptance criterion (5/5 idle + 5/5 loaded) is NOT met for `test_autonomous` under artificial CPU load. Do not seal r14 by weakening it silently. Human decision required:

- A) Document `FRAME_TOO_LONG` under heavy contention as a known kernel protocol limit; keep r14 seal on the original sequential gate + 5/5 idle for autonomous + 5/5 loaded for conformance.
- B) Approve a kernel change to enlarge the BENCH frame buffer (>512 bytes), which requires a new image hash, new manifest, full re-gate, and an explicit `docs/SCOPE.md` amendment.

No kernel changes were made. Current sealed baseline remains `54f489f9...`.

## Owner decision
- Option 1 accepted 2026-12-03: document FRAME_TOO_LONG under synthetic 4-core starvation as a known 512-byte protocol limit; do not change the kernel. r14 seal criterion: sequential 2/2 ALL_PASS + conformance 5/5 loaded + autonomous 5/5 idle.
