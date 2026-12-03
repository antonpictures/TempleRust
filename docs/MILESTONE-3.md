# Milestone 3 — Hardened Kernel State Fingerprint

## Scope

Milestone 3 replaces the Milestone 2 `kernel_state_crc32()` mutation detector
with a **SHA-256 state digest** computed by the kernel's existing verified
SHA-256 implementation (`src/crypto.rs::sha256`). No new cryptographic
dependency, no BLAKE3, no new COM1 command, no protocol expansion, no change to
the promoter boundary, and no new intelligence feature.

All Milestone 0/1/2 anchors, tags, manifests, images, receipts, and snapshots
remain untouched. `NoPromotionClient` is unchanged.

## What is hashed (exact byte layout)

`kernel_state_digest()` builds one contiguous 8,192-byte stack buffer and hashes
the first **7,636 bytes** with `crypto::sha256`. The concatenation order is fixed:

| Order | Component | Bytes | Source |
|---:|---|---:|---|
| 1 | `SCRATCH[0..8]` as little-endian `i64` | 64 | `src/jit.rs` (`append_state_bytes`) |
| 2 | 8 skill names (16B each) + lengths (`u64` LE) + frame flags (1B) | 200 | `src/jit.rs` |
| 3 | `SKILL_PAGE` (all 4,096 bytes) | 4,096 | `src/jit.rs` |
| 4 | `JIT_PAGE[1024..4096]` — persistent slots 1 (`SLOT_FRAME`), 2 (`SLOT_CMD`), 3 (`SLOT_FRAME_B`) | 3,072 | `src/jit.rs` |
| 5 | `ON_FRAME` pointer (`u64` LE) | 8 | `src/hooks.rs::raw_ptrs` |
| 6 | `CUSTOM_CMD` pointer (`u64` LE) | 8 | `src/hooks.rs::raw_ptrs` |
| 7 | `slot_generation` (`u64` LE) | 8 | `src/slots.rs` |
| 8 | `SLOTS[0]` active: valid, frame, name_len, name, code_len, source_hash, hook_ptr | 74 | `src/slots.rs` (`append_slot_bytes`) |
| 9 | `SLOTS[2]` prev: same 7 fields | 74 | `src/slots.rs` |
| 10 | Console cursor: `col`, `row`, `origin_col`, `origin_row` (`u64` LE each) | 32 | `src/console.rs::cursor_state` |
| | **Total** | **7,636** | |

## What is deliberately excluded

- Left-canvas pixels and right-pane text pixel bytes — already covered by
  `framebuffer_crc`, and hashing ~2 MB per `state` call would be wasteful.
- `SLOTS[1]` (staging) — intentionally mutated by `stage_*` before every bench;
  including it would make baseline and candidate initial states incomparable.
- `JIT_PAGE[0..1024]` (`SLOT_ONEOFF`) — rewritten by every JIT compile/bench run.
- Console foreground/background colors, `TICK`, keyboard buffer, TempleLlama
  inference state, and all other memory not enumerated above.

This is a fingerprint of the listed components, **not** a whole-machine
integrity proof. Ring 0 has no MMU protection; arbitrary writes outside the
enumerated structures are neither prevented nor detected by this digest.

## Wire representation

The kernel keeps the **full 256-bit** digest internally (used for the `sok`,
`s0 == s1`, and `state_selfcheck` comparisons). The framed fields expose the
**first 8 bytes as 16 lowercase hex characters** (a 64-bit SHA-256 prefix):

- `STATE.state_crc`
- `BENCH.s0`, `BENCH.s1`
- `reset_scratch` ACK `state_crc`

Reason: the 512-byte single-frame limit. A measured `BENCH` payload with
`n=11` was 455 bytes against a 486-byte budget (31 bytes spare); 16 hex chars
per digest costs +16 bytes and fits, while a full 64-hex digest would overflow
and return `code=FRAME_TOO_LONG`. No multi-frame mechanism was added.

## Verification gates (`python3 -m engine.test_state_digest`)

20 gates pass. They mutate each covered component through **existing** shell
commands (`jit`, `patch frame`, `patch cmd`, `save`, `reset`, `about`, `clear`)
and existing protocol commands (`stage_*`, `bench`, `reset_scratch`, `promote`,
`revert`) and assert the digest moves:

- `digest_computation_does_not_mutate_state`, `reset_scratch_digest_matches_state_digest`
- `staging_slot_excluded_from_digest`, `scratch_write_breaks_sok_and_s0_s1`
- `scratch_change_changes_digest`, `reset_scratch_restores_digest`
- `cursor_change_changes_digest`, `clear_changes_cursor_digest`, `clear_is_idempotent`
- `skill_change_changes_digest`, `identical_skill_change_is_deterministic`, `skill_byte_change_changes_digest`
- `patch_frame_changes_digest`, `jit_page_byte_change_changes_digest`, `hook_pointer_change_changes_digest`
- `patch_cmd_changes_digest`, `custom_cmd_pointer_change_changes_digest`
- `promote_changes_generation_and_slots_digest`, `revert_changes_generation_and_slots_digest`, `active_slot_is_cube_after_revert`

`python3 -m engine.test_sha256_vectors` now also asserts `digest_prefix_hex16`
equals the first 16 hex characters of `sha256` for every NIST and block-boundary
vector: `SHA256_PREFIX_VECTORS: ALL_PASS`.

## Release anchors

- Milestone 3 image SHA-256:
  `a5f083dbf2dd809884d9367827b59517b105fc99510914a7beb73ef2697e4dab`
- Milestone 2 image (preserved): `5c5c0ed4ebccaf9baf0dc987721e7e39d88609c423c9e6bf95c583d88f4b8302`
- Milestone 0/1 image (preserved): `959404d644d796b3940edeabdf915c396bc062d15e8b7c4e78962acf3417dff7`

## Limitations

1. A 64-bit wire prefix has a birthday bound near 2^32. It is much stronger than
   the old 32-bit CRC but is not a full 256-bit remote fingerprint.
2. Coverage is the enumerated 7,636 bytes only; see exclusions above.
3. `RDTSC` cycles under QEMU remain execution receipts, not portable benchmarks.
4. Promotion remains host-gated; the kernel has no human-authorization token.
5. Multi-frame `BENCH` streaming remains a separate future task.
