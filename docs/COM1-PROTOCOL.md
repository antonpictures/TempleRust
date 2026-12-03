# TempleRust Host–Kernel Contract: COM1 Protocol

**Status:** Draft contract — specification only  
**Scope:** Bare-metal kernel protocol and Mac-side user-space experiment engine  
**Version:** 1.0-draft  
**Normative terms:** MUST, MUST NOT, SHOULD, SHOULD NOT, and MAY are used as requirements.

## 1. Architectural boundary

TempleRust remains a bare-metal Ring-0 execution substrate. The Mac-side process owns the experiment engine, persistence, JSON ledger, candidate generation, static validation, benchmark analysis, and promotion decision.

The kernel MUST NOT contain an LLM client, prompt logic, experiment planner, JSON ledger, or autonomous reasoning loop. The kernel reports observed facts and performs narrowly defined operations requested through COM1.

The host MUST treat all kernel output as untrusted input until framing, syntax, sequence, and checksum validation succeed. A checksum detects accidental corruption; it does not authenticate the sender.

## 2. Transport and framing

### 2.1 Physical transport

- Transport: UART COM1, 8 data bits, no parity, 1 stop bit (8-N-1).
- Initial baud rate: 115200.
- Flow control: none in v1.
- One command or response occupies one LF-terminated line.
- CRLF MAY be accepted on input; emitters SHOULD use LF only.
- Maximum encoded line length: 512 bytes, excluding LF.
- Hex payloads MUST be uppercase or lowercase ASCII hex; the receiver MUST accept either.
- Binary data MUST NOT be written directly to the serial stream.

The exact UART base address, divisor, and initialization details are implementation-specific and MUST be recorded by the kernel implementation. This document does not assume that COM1 is currently implemented.

### 2.2 Machine-readable response sentinel

Every protocol response MUST begin at the first byte of a line with:

    @TR1 <sequence> <status> <type> <payload> <crc32>\n

Fields are separated by one or more ASCII spaces. `<sequence>` is an unsigned 32-bit decimal integer. `<status>` is `OK` or `ERR`. `<type>` is a short ASCII token such as `STATE`, `BENCH`, `ACK`, or `ERROR`. `<payload>` is a type-specific ASCII token sequence; use `-` when empty. `<crc32>` is eight hexadecimal digits.

Human-readable boot text, panic messages, and diagnostics MUST NOT use the `@TR1 ` prefix. The host ignores all non-matching lines. A line beginning with `@TR1 ` but failing validation is a malformed protocol frame, not ordinary log text.

A response is valid only if:
1. It is LF-terminated.
2. It is no longer than 512 bytes.
3. It begins with `@TR1 `.
4. It contains all required fields.
5. Its sequence matches the outstanding request.
6. Its CRC32 validates.
7. Its payload parses according to the declared response type.

The host MUST discard malformed, overlong, truncated, stale-sequence, and checksum-invalid frames. It MUST NOT partially apply their contents to SELF_MODEL.

### 2.3 Checksum definition

Use CRC-32/ISO-HDLC (reflected polynomial `0xEDB88320`, initial value `0xFFFFFFFF`, final XOR `0xFFFFFFFF`).

Calculate the checksum over the exact ASCII bytes from `@TR1` through the final byte of `<payload>`, excluding the single space before `<crc32>`, the checksum itself, and LF.

Example construction:

    prefix = "@TR1 42 OK ACK promoted name=wave_v2 active=ab12..."
    crc = CRC32_ISO_HDLC(ASCII(prefix))
    wire = prefix + " " + HEX8(crc) + "\n"

Receivers MUST validate the checksum against the received bytes; they MUST NOT normalize whitespace before computing it. State and benchmark responses are therefore protected, as are all other protocol response frames.

CRC32 is for accidental corruption only. The host MUST NOT treat it as a cryptographic signature or proof against a malicious kernel/host.

## 3. Request framing and sequencing

Host requests use:

    @TH1 <sequence> <command> <arguments>\n

Requests do not require a checksum in v1 because the UART link is local and the kernel's response is the authoritative receipt. The kernel MUST still enforce the 512-byte limit and strict parsing.

- The host assigns monotonically increasing sequence numbers within a session.
- Sequence numbers MUST NOT be reused while a session is active.
- The kernel echoes the request sequence in exactly one terminal response.
- The host allows only one outstanding state-changing request at a time.
- A timeout does not prove that a command failed. The host MUST issue `state` and reconcile observed state before retrying a non-idempotent operation.
- Unknown commands and malformed arguments return `ERR ERROR` and MUST NOT change kernel state.

The kernel MAY emit asynchronous event frames using sequence `0` and type `EVENT`. The host MUST distinguish these from responses to outstanding requests.

## 4. Command set

All names and hashes are ASCII. Skill names match `[A-Za-z0-9_.-]{1,48}`. SHA-256 values are exactly 64 hexadecimal characters.

### 4.1 `state`

Request:

    @TH1 1 state

Returns a `STATE` frame containing at least:

- `kernel_version`
- `boot_id`
- `tick`
- `active_hook`
- `active_name`
- `active_hash`
- `staging_name` or `-`
- `staging_hash` or `-`
- `prev_name` or `-`
- `prev_hash` or `-`
- `cycle_counter` and its unit/source
- `framebuffer_width`
- `framebuffer_height`
- `framebuffer_crc`
- `slot_generation`

The payload is a space-separated sequence of `key=value` fields. Values MUST use the restricted token alphabet `[A-Za-z0-9_.:/+-]`; spaces are not permitted inside values. Unknown future keys MUST be ignored by older hosts. Required keys MUST be present exactly once.

### 4.2 Candidate transfer and staging

A staging operation is required because `bench` MUST never benchmark code that is already active or mutate the active hook. Candidate bytes are transferred into an inactive staging slot.

Begin:

    @TH1 2 stage_begin <name> <size_bytes> <sha256>

Chunk:

    @TH1 3 stage_data <name> <offset> <hex_bytes>

Commit:

    @TH1 4 stage_commit <name>

Rules:

- `size_bytes` MUST be positive and MUST NOT exceed the implementation-declared maximum skill size.
- Each `stage_data` chunk MUST contain no more than 192 decoded bytes (384 hex characters).
- Offsets MUST be contiguous and non-overlapping; duplicate or out-of-order chunks return an error unless the implementation explicitly documents idempotent retransmission.
- The kernel MUST verify the completed byte count and SHA-256 before marking the staging slot valid.
- A failed or interrupted transfer MUST leave the active slot unchanged and MUST NOT mark staging valid.
- `stage_commit` MUST return the verified staging hash and byte count.
- The host MUST compare the returned hash with its locally computed candidate hash.

The kernel MUST reject a candidate whose format, entry point, size, or declared ABI is unsupported. A successful stage operation is not permission to execute or promote the candidate.

### 4.3 `bench`

Request:

    @TH1 5 bench <name> <n>

`bench` MUST execute the named, verified staging candidate in an isolated benchmark context. It MUST NOT replace or mutate the active hook. The implementation MUST define what state is reset between repetitions and MUST apply the same reset procedure to baseline and candidate runs.

- `n` is an integer from 1 through 101.
- The host SHOULD request at least 11 repetitions for promotion evaluation.
- The kernel MUST report the actual completed run count.
- The kernel MUST report a per-run cycle count or a deterministic aggregate sufficient for the host to calculate the median.
- The kernel MUST report the output/framebuffer checksum for every run, or a documented deterministic aggregate that preserves exact equality checking.
- The kernel MUST report failures and incomplete runs; failed runs MUST NOT be silently omitted.
- Benchmark results MUST identify the tested name, SHA-256, slot generation, boot ID, and measurement source.
- The host MUST reject measurements taken across different boot IDs, slot generations, benchmark configurations, or measurement sources.

A `BENCH` response MUST include at least:

`name`, `hash`, `runs_requested`, `runs_completed`, `cycles[]`, `framebuffer_crc`, `failures`, `boot_id`, `slot_generation`, `cycle_source`.

If the 512-byte frame limit is insufficient for a full result, the protocol MUST add a documented multi-frame result mechanism before implementation; it MUST NOT silently truncate a result.

### 4.4 `promote`

Request:

    @TH1 6 promote <name>

The kernel MUST promote only the currently verified staging candidate with the specified name and hash. The host MUST send the hash as an additional argument in the implemented command, even though the abbreviated command form above shows the minimum syntax:

    @TH1 6 promote <name> <expected_sha256>

The kernel MUST compare the expected hash with the staging slot's verified hash immediately before promotion.

Promotion semantics:

1. Confirm staging is valid and matches the expected hash.
2. Confirm the candidate passed the host's validation policy (host supplies an explicit authorization token/decision in the final command design; a bare `promote` request is not sufficient authorization).
3. Atomically switch the active hook/slot reference to staging.
4. Move the former active name/hash into the single-depth previous slot.
5. Increment `slot_generation`.
6. Return an `ACK` receipt containing the new active hash, previous hash, and generation.

The active hook MUST never point to a partially written staging image. The slot-reference update MUST be performed in a kernel-defined critical section with interrupts/preemption controlled as appropriate to the actual execution model.

The kernel MUST NOT independently decide that a candidate is faster or better. It only verifies the staged object and performs the explicitly authorized switch.

### 4.5 `revert`

Request:

    @TH1 7 revert <expected_active_hash> <expected_prev_hash>

Revert MUST be an O(1) slot/reference swap; it MUST NOT require recompilation. Both expected hashes are required to prevent a stale host command from reverting an unexpected state.

On success:
- previous becomes active;
- former active becomes previous;
- slot generation increments;
- a receipt reports both hashes and the new generation.

If either expected hash does not match current state, return an error without changing state. Revert is unavailable if no valid previous slot exists.

## 5. Two-slot model and atomicity

The kernel exposes two executable slots:

- `active`: the only slot referenced by the live hook.
- `staging`: candidate slot, never referenced by the live hook until successful promotion.

It also retains one previous-version reference (`prev`) for single-step rollback. The previous slot is not a third candidate workspace; it is the retained former active image.

The kernel MUST preserve these invariants:

1. `active` always references a fully validated image.
2. Staging writes never alter active bytes or the active hook.
3. Promotion changes the active reference atomically.
4. A failed promotion leaves active and previous unchanged.
5. Revert changes references only; it does not compile or rewrite executable bytes.
6. Every state transition increments a monotonic `slot_generation` and emits a receipt.

**Crash-safety qualification:** if active/staging/previous metadata and skill bytes exist only in RAM, these guarantees cover interrupted commands and recoverable kernel faults during a boot session, not power loss or reboot. Power-loss durability MUST NOT be claimed unless slot metadata and image bytes are committed to a defined persistent storage format with ordering, checksums, and recovery rules. The current project README describes an in-memory filesystem and does not establish such persistence.

## 6. Benchmark comparability and promotion policy

The host-side experiment engine owns the promotion decision. The default policy is:

- At least 11 successful baseline runs and 11 successful candidate runs.
- Same kernel build, boot ID, VM configuration, framebuffer dimensions, skill inputs, reset procedure, cycle source, and benchmark harness version.
- Exact equality of the baseline and candidate `framebuffer_crc` for every deterministic output comparison.
- Candidate median cycle count at least 5% lower than baseline median.
- No candidate failures, traps, watchdog expirations, or validation errors.
- The candidate source hash and compiled image hash are recorded separately if they differ.

Calculate:

    improvement = (baseline_median - candidate_median) / baseline_median

Accept only if:

    improvement >= 0.05

The host MUST retain all raw samples and calculate the median; it MUST NOT rely on a kernel-reported percentage. A noisy or incomparable run is `INCONCLUSIVE`, not a win. If the benchmark is nondeterministic, exact framebuffer equality is not a valid gate; that benchmark must define a separate deterministic output oracle before it can be eligible for automatic promotion.

A 5% threshold is a starting policy, not a universal statistical guarantee. The host SHOULD additionally report dispersion (for example, median absolute deviation) and repeat the experiment when the measured improvement is near the noise floor.

## 7. Failure behavior

- Malformed command: return `ERR ERROR`; no state change.
- Unknown command: return `ERR ERROR`; no state change.
- Invalid name/hash/size/offset: return `ERR ERROR`; no state change.
- Stage transfer interrupted: discard or invalidate staging; active remains unchanged.
- Candidate benchmark trap/timeout: record failure; active remains unchanged.
- Promotion hash mismatch: reject; active remains unchanged.
- Revert precondition mismatch: reject; all slots remain unchanged.
- Serial timeout: host queries `state` and reconciles; it does not assume success or failure.
- Kernel panic: no guarantee of a response; host marks the operation outcome unknown and reconciles after reboot.

## 8. Versioning and compatibility

The `@TR1` / `@TH1` prefixes identify protocol major version 1. Incompatible framing or semantic changes require a new major prefix. Additive response fields are allowed. Hosts MUST ignore unknown optional fields and reject missing required fields.

The first valid response after connection SHOULD include protocol version, kernel version, boot ID, and capability list. The host MUST query `state` before any state-changing command.

## 9. Explicit non-goals

This contract does not claim:
- that the in-kernel pattern model is conversational or generally intelligent;
- that candidate generation is autonomous merely because an LLM proposes code;
- that a successful compile proves correctness;
- that CRC32 authenticates kernel output;
- that RAM-only slot swaps survive power loss;
- that a benchmark win proves general capability improvement.

The measurable claim enabled by this contract is narrower: a host-controlled experiment can stage a candidate, obtain kernel-observed benchmark receipts, compare it against a baseline, authorize promotion under a declared policy, and retain a one-step rollback reference.

---

## v1.0 Implementation Addendum (2026-11-28)

This section records what the current TempleRust kernel implementation actually does
versus what this draft contract specifies. It is normative for v1.0 interop testing and
MUST be updated before any protocol-affecting change ships.

### Implemented in kernel (v0.6, protocol frame level)

- Physical transport: UART COM1 (0x3F8), 8-N-1, divisor programmed to `0x01` (115200 baud @ 1.8432 MHz), FIFO enabled, DTR/RTS asserted.
- Framing: LF-terminated lines, max encoded length 512 bytes excluding LF, no echo of protocol lines.
- Request: `@TH1 <seq> <command> <args...>\n`. Sequence is a u32 decimal echoed in the response.
- Response: `@TR1 <seq> <status> <type> <payload> <crc32>\n` where `<crc32>` is 8 hex digits.
- Checksum: CRC-32/ISO-HDLC (poly `0xEDB88320` reflected, init `0xFFFFFFFF`, final XOR `0xFFFFFFFF`)
  computed over the ASCII bytes of `@TR1` through the last payload byte, excluding the space
  before the hex CRC, the hex itself, and LF.

### Implementation receipts (QEMU, HolyRust JIT path)

- Kernel CRC-32/ISO-HDLC implementation was validated in-QEMU against Python's `zlib.crc32`
  on a live `@TR1` frame: **match** (CRC validated, frame accepted).
- Milestone 0 gate on headless QEMU: `@TH1 1 state` answered with
  `@TR1 1 OK STATE ... framebuffer_crc=<8 hex> <crc32>` where `<crc32>` = CRC of the prefix
  bytes and the frame was self-consistent. Kernel-side arithmetic (`jit 1+2*3`) returned `7`.
- Unknown commands currently return `ERR ERROR` with `code=NOT_IMPLEMENTED` and MUST NOT
  mutate kernel state; this satisfies the failure-behavior section for the implemented subset.

### Frame-limit handling (v1.0 final)

The 512-byte limit is enforced on the *encoded response line*. A result that cannot fit in a
single frame is **never** emitted as a truncated `OK` frame. Validation is performed before the
frame is written:

- `BENCH` computes the exact size of the full payload (all `cyclesN` fields) against the
  per-frame payload budget. If it does not fit, the kernel returns
  `@TR1 <seq> ERR ERROR code=FRAME_TOO_LONG <crc32>\n` and leaves all slots unchanged.
  On the tested source a 21-run result exceeds the budget and returns this error; an 11-run
  result fits and carries all `cycles0..cycles10` fields.
- `respond()` applies the same guard generically to every frame type as a defense in depth.
- A documented **multi-frame result mechanism is not implemented** in v1.0. Hosts that need
  more than 11 cycle samples per result must issue multiple `bench` requests within one boot
  and merge results host-side. For promotion evaluation the host already uses 11 runs, which
  fits; the policy requires at least 11 runs, so this does not block the promotion flow.
- `bench` also rejects `n` outside 1..=101 with `ERR ERROR code=BAD_N`, and an unset staging
  slot with `ERR ERROR code=NO_STAGED`.

### Known implementation deltas (tracked, not yet shipped)

- `state` reports `active_name=-`, `active_hash=-`, staging/prev fields as `-`, and
  `slot_generation=0` even after a swap. The slot state machine itself is real (staging is
  verified by SHA-256, promotion requires a matching hash and swaps atomically, revert restores
  the previous slot in O(1)); only the reporting fields are still placeholders.
- The kernel does not implement an authorization token for `promote`/`revert`. The host owns the
  decision and passes the expected SHA-256 as an argument; the kernel verifies that argument
  against the staged source before swapping.
- Promotion policy (median comparison, framebuffer equality, boot/slot/source consistency,
  failure count) is implemented **host-side** in `engine/policy.py`; the kernel only reports facts.

### Experiment-engine interface decisions (v1.0)

- Benchmark repetitions: kernel `bench` accepts `n` in 1..=101; the host uses 11 representative
  runs per evaluation because of the single-frame limit.
- Promotion policy string: `promote if median(candidate) + 5% <= median(baseline) and all runs pass`.
- Promotion hash argument: `@TH1 6 promote <name> <expected_sha256>` (hash required as an argument).

### Final conformance receipt (v1.0)

`python3 -m engine.test_conformance` against the final image reported `CONFORMANCE: ALL_PASS`
for 12 gates: STATE frame validity, sequence echo, malformed-frame tolerance, bench bounds,
explicit `FRAME_TOO_LONG` on oversized results, staged bench roundtrip (SHA-256 and all cycle
fields), policy accept, promote flow, O(1) revert, `events.jsonl` hash-chain integrity, and
timeout followed by a valid STATE reconcile. The Milestone 0 gate (`jit 1+2*3` -> `7` and a
CRC-valid `@TR1 1 OK STATE` frame) was re-run on the final image and passed.

---

## v1.1 Implementation Addendum — Kernel Integrity & Adversarial Verification (2026-11-29)

### Kernel integrity repairs shipped in v1.1

1. **SHA-256 two-block padding (`src/crypto.rs`):** Inputs with `len % 64 >= 56` now pad across
   two 64-byte blocks (`0x80` followed by big-endian bit length at bytes `120..128`), validated
   against NIST vectors and Python `hashlib.sha256` across block boundaries (`0..=256` bytes).
2. **Stable `boot_id` (`src/slots.rs`, `src/main.rs`):** Sampled once at boot (`init_boot_id()`)
   and held constant across all `STATE` and `BENCH` responses within one QEMU boot session.
3. **Strict staging & exact slot names (`src/slots.rs`):** `stage_begin` validates `1..=512` byte
   length and 64-hex SHA-256; `stage_data` enforces `<= 192` decoded bytes per chunk and strict hex;
   `stage_commit` verifies both byte count and SHA-256 against `stage_begin` expectations and
   returns `size=<bytes> sha=<64-hex>`; slot lookup uses exact byte-length matching, never prefix.
4. **Real `STATE` slot reporting (`src/proto.rs`):** `STATE` now reports live `active_hook`
   (`cube` or `jit`), `active_name`, `active_hash`, `staging_name`, `staging_hash`, `prev_name`,
   `prev_hash`, `slot_generation`, `state_crc`, and `state_selfcheck`. To fit comfortably within the
   single-line 512-byte frame budget when all three slots are populated, `STATE` reports 16-hex-char
   SHA-256 prefixes (`64` bits) for slot hashes (`-` when unset); `stage_commit`, `BENCH`,
   `promote`, and `revert` continue to carry and verify full 64-hex-char SHA-256 digests.
5. **Two-slot JIT frame swap (`src/jit.rs`, `src/slots.rs`):** `promote` compiles staged source into
   an inactive executable frame slot (`SLOT_FRAME` / `SLOT_FRAME_B`) before atomically swapping
   `SLOTS[0]` and `ON_FRAME`; `revert` swaps `SLOTS[0] <-> SLOTS[2]` and restores the prior
   `ON_FRAME` pointer (`cube_frame` or compiled JIT frame) in O(1) without recompilation.
6. **Bounds-checked `host()` + scratch ABI (`src/jit.rs`):** `host(id, ...)` checks unsigned
   `id < 10` in emitted machine code (out-of-bounds or negative IDs return `0` without dereferencing
   outside `HOST_TABLE`). `host(8, idx, 0, 0)` reads and `host(9, idx, val, 0)` writes an 8-slot
   `i64` `SCRATCH` array (`idx & 7`). Keyword `arg` reads the 64-bit benchmark input passed in `rsi`.
7. **Parameterized `bench` + repeat & state detectors (`src/proto.rs`):**
   Request syntax: `@TH1 <seq> bench <name> <n> [arg]` (`n` in `1..=101`, optional signed `i64`
   `arg`, default `0`; buffer holds all `101` samples without out-of-bounds panic).
   Additive `BENCH` response fields:
   - `a=<i64>`: benchmark `arg` supplied to the JIT entry point
   - `r=<i64>`: return value from repetition `0`
   - `cm=<u32>`: count of repetitions `1..n-1` whose `framebuffer_crc` differed from repetition `0`
   - `rm=<u32>`: count of repetitions `1..n-1` whose `i64` return value differed from repetition `0`
   - `sok=<0|1>`: `1` iff `s0 == s1`
   - `s0=<hex8>`, `s1=<hex8>`: `kernel_state_crc32()` before repetition `0` and after repetition `n-1`
8. **Explicit scratch initialization (`reset_scratch`):** `@TH1 <seq> reset_scratch` zeroes
   `SCRATCH` and returns `ACK` (`op=reset_scratch scratch_zero=1 state_crc=<hex8> state_selfcheck=1`).
   `bench` never resets `SCRATCH` internally, preserving cross-repetition mutation detection while
   allowing the host to establish identical initial state before baseline and candidate runs.
9. **Host stale-sequence reconciliation (`engine/protocol.py`):** After a client timeout, `send()`
   discards late responses with `frame.seq < request.seq` until the matching sequence arrives.

### v1.2 Addendum — SHA-256 state fingerprint (Milestone 3)

`kernel_state_crc32()` is superseded by `kernel_state_digest()`, a full SHA-256
digest over an enumerated 7,636-byte kernel-state buffer (see
`docs/MILESTONE-3.md` for the exact layout and exclusions). The wire fields
`STATE.state_crc`, `BENCH.s0`, `BENCH.s1`, and `reset_scratch.state_crc` now carry
the **first 16 hex characters (64-bit prefix)** of that digest; the kernel
compares full 32-byte digests internally for `sok` and `state_selfcheck`.
The 64-bit wire prefix is required by the 512-byte frame limit — a full 64-hex
digest would overflow a `BENCH` result with `n=11`. No new command or frame type
was introduced. Coverage is a fingerprint of listed structures, not a
whole-machine integrity proof.

### Security & measurement qualification (normative)

- `kernel_state_crc32()` was a **32-bit ISO-HDLC CRC mutation detector**, not a
  cryptographic hash and not a whole-RAM proof. It covered `SCRATCH`, the named
  skill registry and `SKILL_PAGE`, persistent JIT slots (`SLOT_FRAME`,
  `SLOT_CMD`, `SLOT_FRAME_B`), `ON_FRAME`/`CUSTOM_CMD` pointers,
  `slot_generation`, `SLOTS[0]` (`active`), `SLOTS[2]` (`prev`), and console
  cursor coordinates. It has been replaced in Milestone 3 by the SHA-256 digest
  above with the same coverage and a stronger fingerprint.
- `RDTSC` cycle counts under QEMU remain execution receipts, not portable hardware benchmarks.
