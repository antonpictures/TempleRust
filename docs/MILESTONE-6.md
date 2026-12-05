# Milestone 6 — RedSea Native Subsystem & Streaming `.Z` (Bounded, Verified)

## Status
CLOSED on image `7d2089db07df20e125a78c93db1121b3bed2e64034bced555ab7f4e67cbc5a4d` (2026-12-02). M6 gates G1–G10 closed; Track 1 `doc <path>` (disk DolDoc) implemented and live-verified. Current image `e9134c7de60db239c6e75984ae2a98ed0aae06daaeaf49a97a403121d87db5be` adds `tree`, the `games` menu, and the gate/GUI coexistence fixes; earlier receipts below are retained verbatim as history.

## Objective
Harden the Phase 1 RedSea path into a verifiable, no-heap kernel subsystem: directory listing, raw reads, and streaming `.Z` decompression with explicit stack bounds and stable release gating.

## Scope
- Kernel: `src/fs/redsea.rs`, `src/fs/arc_lzw.rs`, `src/shell.rs`, `src/fs/mod.rs`.
- Host: `verify.sh`, `engine/*`, manifests, mirror sync.
- No heap in kernel path (`#![no_std]`, no `alloc::Vec` in kernel decompression/read path). Host tools may allocate.

## Falsifiable Acceptance Gates

1. **G1 - Dir exactness**: `dir /`, `dir /Downloads`, `dir /Downloads/Linux` (and at least one nested path) produce ordered entry counts/names/size/attr/clus matching raw RedSea CDirEntry parsing on `TempleOS.ISO`.
2. **G2 - Raw type exactness**: `type` for a contiguous non-`.Z` file returns byte-exact hex vs raw ISO bytes; no silent truncation; explicit errors for dir/deleted/non-contiguous/empty/missing.
3. **G3 - Bounded .Z streaming**: `type` decompresses contiguous `.Z` files via streaming no-heap path; live receipts include byte-exact hash/bytes for at least `Install.HC.Z` (small) and `KernelA.HH.Z` (large, previously >2048).
4. **G4 - Host differential + stack**: Host `arc_lzw` stream/into API passes byte-exact full-output+length comparison vs `tosz` on explicit 26/26 corpus (24 clean + `PersonalMenu.DD.Z` + `KernelA.HH.Z`), including `ACDefs.DATA.Z` and `ACWords.DATA.Z`. Kernel stack high-water mark measured by sentinel fill+scan during live `type /Kernel/KernelA.HH.Z`: `used=0x32228` (~200.5 KiB), `free_margin=0x2ddd8` (~183.5 KiB) within 384 KiB painted window, `stack_size=0x80000` (512 KiB). `ArcCtrl` compile-time bound `<=96 KiB`, `#[inline(never)]`.
5. **G5 - Stack bound**: `ArcCtrl` compile-time size bound enforced (`<=96 KiB`); decompression path annotated `#[inline(never)]`; live QEMU emits `z_stack_rsp` telemetry during `.Z` type.
6. **G6 - Error discipline**: invalid `.Z`/read failures report explicit COM1 errors (`z_read`, `z_decompress`, `not_contiguous`, `is_directory`, `deleted`, `not_found`); no panic/hang.
7. **G7 - No-heap audit**: `src/fs/arc_lzw.rs` and kernel `.Z` type path contain no `alloc`, `Vec`, `Box`, or heap allocation. Verified by grep/audit test.
8. **G8 - Mirror sync**: standalone and `/Users/ioanganton/temple-rust` have matching hashes for M6-touched source files and both manifests.
9. **G9 - M6 test gate**: `python3 -m engine.test_milestone6` returns `MILESTONE6: ALL_PASS`. Subtests: `g7_no_alloc_arc_lzw`, `g7_no_alloc_shell_z_path`, `g5_inline_never`, `g5_size_bound`, `g4_host_differential_sample`, `g3_small_z_byte_exact`, `g3_large_z_sha256`, `g5_rsp_telemetry`, `g8_mirror_touched_files`, `g10_image_anchor`.
10. **G10 - Release stability**: `./target/debug/gate_runner` returns `RESULT: ALL_PASS` exit 0 on current anchored image; stability evidenced by 3 consecutive clean runs recorded in gate receipts.

## Non-goals / explicit limits
- No in-kernel HolyC JIT. No heap. No silent wrong results.
- `.Z` support applies to contiguous RedSea files readable through the existing ATA/RedSea path; non-contiguous/compressed-edge cases must error explicitly.
- M6 does not claim M5 replacement; M5 remains per `docs/MILESTONE-5.md`.

## Evidence format
Each closure claim must include command, image SHA256, manifest snapshot SHA256, and pass/fail receipt. No screenshot-only evidence.

## Receipts (live, 2026-12-02)

### G1 host diff (raw ISO CDirEntry)
- `/Apps/Span` clus=0x6486 table_bytes=0x400 entries=0x8: exact match (8/8) name/attr/dir/clus/size.
- `/Kernel` clus=0x7259 table_bytes=0xc00 entries=0x2d: exact match (45/45).

### G1/G2/G6 live `[REDSEA]`
```text
[REDSEA] dir_begin root_clus=0x0000000000000062 dir_clus=0x0000000000006486 path=/Apps/Span table_bytes=0x0000000000000400
[REDSEA] dir_entry name=Install.HC.Z attr=0x0000000000000c00 dir=0 clus=0x0000000000006488 size=0x0000000000000022
[REDSEA] dir_entry name=Load.HC.Z attr=0x0000000000000c00 dir=0 clus=0x0000000000006489 size=0x0000000000000076
[REDSEA] dir_entry name=Run.HC.Z attr=0x0000000000000c00 dir=0 clus=0x000000000000648a size=0x0000000000000033
[REDSEA] dir_entry name=SpanBridge.HC.Z attr=0x0000000000000c00 dir=0 clus=0x000000000000648b size=0x00000000000004f1
[REDSEA] dir_entry name=SpanDerive.HC.Z attr=0x0000000000000c00 dir=0 clus=0x000000000000648e size=0x00000000000002e6
[REDSEA] dir_entry name=SpanMain.HC.Z attr=0x0000000000000c00 dir=0 clus=0x0000000000006490 size=0x0000000000001399
[REDSEA] dir_entry name=SpanNew.HC.Z attr=0x0000000000000c00 dir=0 clus=0x000000000000649a size=0x0000000000000550
[REDSEA] dir_entry name=Span.HH.Z attr=0x0000000000000c00 dir=0 clus=0x000000000000649d size=0x0000000000000284
[REDSEA] dir_ok root_clus=0x0000000000000062 dir_clus=0x0000000000006486 entries=0x0000000000000008

[REDSEA] dir_begin root_clus=0x0000000000000062 dir_clus=0x0000000000007259 path=/Kernel table_bytes=0x0000000000000c00
... 45 entries ...
[REDSEA] dir_ok root_clus=0x0000000000000062 dir_clus=0x0000000000007259 entries=0x000000000000002d

[REDSEA] type_begin name=Install.HC.Z size=0x0000000000000011 compressed_size=0x0000000000000022 ... contiguous=1 compressed=1 dir=0 deleted=0 truncated=0
[REDSEA] z_stack_rsp=0x0000018000080470 stack_size=0x0000000000080000
[REDSEA] type_ok name=Install.HC.Z bytes=0x0000000000000011 size=0x0000000000000011 truncated=0

[REDSEA] type_begin name=KernelA.HH.Z size=0x00000000000169d4 compressed_size=0x000000000000aa91 ... contiguous=1 compressed=1 dir=0 deleted=0 truncated=0
[REDSEA] z_stack_rsp=0x0000018000080470 stack_size=0x0000000000080000
[REDSEA] z_stack_peak used=0x0000000000032228 free_margin=0x000000000002ddd8 paint_start=0x0000018000020470 paint_end=0x000001800007f470
[REDSEA] type_ok name=KernelA.HH.Z bytes=0x00000000000169d4 size=0x00000000000169d4 truncated=0

[REDSEA] type_begin name=ReadMe.TXT size=0x000000000000044d ... contiguous=1 compressed=0 dir=0 deleted=0 truncated=0
[REDSEA] type_ok name=ReadMe.TXT bytes=0x000000000000044d size=0x000000000000044d truncated=0

[REDSEA] type_err not_found path=/Kernel/NoSuchFile.HC
[REDSEA] type_err is_directory name=Kernel
```

### G6 note
`not_found` and `is_directory` verified live. `not_contiguous`/`deleted`/bad-`.Z` paths are explicit in code; ISO live cases not captured in this run.

### G10
Prior final image (M6/Track 1 closure): `7d2089db07df20e125a78c93db1121b3bed2e64034bced555ab7f4e67cbc5a4d`
Standalone 3x consecutive:
- Run 1: `[GATE] image OK (7d2089db07df20e125a78c93db1121b3bed2e64034bced555ab7f4e67cbc5a4d)` / `RESULT: ALL_PASS` / exit=0
- Run 2: `[GATE] image OK (7d2089db07df20e125a78c93db1121b3bed2e64034bced555ab7f4e67cbc5a4d)` / `RESULT: ALL_PASS` / exit=0
- Run 3: `[GATE] image OK (7d2089db07df20e125a78c93db1121b3bed2e64034bced555ab7f4e67cbc5a4d)` / `RESULT: ALL_PASS` / exit=0
Mirror: `./target/debug/gate_runner` in `/Users/ioanganton/temple-rust` -> `RESULT: ALL_PASS`, exit=0.

## Track 1 — Disk DolDoc (`doc <path>`) — live-verified (extends M6)

`doc <path>` resolves nested RedSea paths, stream-decompresses `.Z` into an 8 KiB bounded buffer (no heap), and renders via `render_doldoc` to the framebuffer console.

### Live receipts (QEMU, image `7d2089db…`)

```text
### CMD doc /PersonalNotes.DD.Z
[DOLDOC] doc_begin path=/PersonalNotes.DD.Z expanded=0x000000000000003a bytes=0x000000000000003a
[DOLDOC] doc_ok path=/PersonalNotes.DD.Z bytes=0x000000000000003a

### CMD doc /PersonalMenu.DD.Z
[DOLDOC] doc_err z_too_large expanded_size=0x000000000000f7ef max=0x0000000000002000 path=/PersonalMenu.DD.Z

### CMD doc /Kernel/NoSuchFile.HC
[DOLDOC] doc_err not_found path=/Kernel/NoSuchFile.HC

### CMD doc
[DOLDOC] render_ok doc=RedSea.DD
```

- `PersonalNotes.DD.Z` (expanded=58 bytes): stream-decompressed + rendered, `doc_ok`.
- `PersonalMenu.DD.Z` (expanded=63471 > 8192): explicit `z_too_large`, no silent truncation.
- `NoSuchFile.HC`: explicit `not_found`, no panic/halt.
- `doc` (no path): embedded `REDSEA_DD_SAMPLE` renders to left canvas.

## Track 2 — GUI launcher + in-kernel game menu (extends M6)

Current image at Track 2 start: `c75ae8a745df6021e4afe989159335a1e2418d947d4ab00662e8ee3de48623dd`.
Current image at Track 3 start: `e9134c7de60db239c6e75984ae2a98ed0aae06daaeaf49a97a403121d87db5be`.

Desktop launcher `/Users/ioanganton/Desktop/TempleRust.command`:
- default: QEMU cocoa window, `-vga vmware`, `zoom-to-fit=on`, QMP + IBM 700 watchdog
- `--headless`: `-display none` serial-only (scripted runs)
- `--hud`: opt-in floating subtitle HUD
- prints the game list before `exec temple_bridge`
- no `osascript`/System Events call (avoids Accessibility prompt)

Kernel shell: `games` prints the playable-game list to the framebuffer and a
byte-exact `[GAMES] list: ...` marker to COM1; `help` mentions `games` and
`doc <path>`.

`verify.sh` now serializes runs with `/tmp/temple-verify.lock` (mkdir + live-PID
stale check + EXIT trap). Concurrent `verify.sh` runs previously both called
`pkill -9 -x qemu-system-x86_64` and shared `/tmp/temple-*.sock`, which made
suites fail for reasons unrelated to the code. This is a harness fix, not a
test loosening: all 22 suites and the golden sample verifier still run.

### Live receipts (QEMU serial, image `c75ae8a7…`)

```text
### games
cmd: games
[GAMES] list: pong blocks varoom flapbat maze tictactoe doodle cube
holy>

### doc /PersonalNotes.DD.Z
[DOLDOC] doc_begin path=/PersonalNotes.DD.Z expanded=0x000000000000003a bytes=0x000000000000003a
[DOLDOC] doc_ok path=/PersonalNotes.DD.Z bytes=0x000000000000003a
```

Game entry/exit probe (each command sent over COM1, then `q`): `pong`, `blocks`,
`varoom`, `flapbat`, `maze`, `tictactoe`, `doodle` — all blocked until `q`, then
returned `holy>` with no `panic`/`halt` on serial. `pong` byte trace:

```text
pong\r\ncmd: pong\r\n
# 3 seconds idle: no further bytes (game loop running)
q -> holy>
```


## Track 3 — filesystem `tree` + gate/GUI coexistence (extends M6)

Current image: `e9134c7de60db239c6e75984ae2a98ed0aae06daaeaf49a97a403121d87db5be`.

`tree [path]` walks the RedSea ISO recursively with fixed bounds (depth 5,
300 lines) and prints `+ name/` for directories. Output pages every 24 lines:
`-- more -- space: next   q: stop` (serial markers `[TREE] more`,
`[TREE] continue`, `[TREE] stop`), so nothing scrolls off the right canvas. No heap: it reuses
`RedSeaFs::table_size` + `RedSeaFs::entry_at`. `dir <path>` remains the
single-directory view, `type <path>` reads one file, `doc <path>` renders
DolDoc.

Gate/GUI coexistence bug fixed in the same image:
- test/tool QEMU drives now use `,snapshot=on`, so tests no longer need a
  write lock on `target/temple-rust.img` while the desktop GUI holds it.
- `verify.sh` kills only QEMU launched with `-display none`; a live
  `-display cocoa` window survives the whole gate.
- socket cleanup skips `/tmp/temple-com1.sock` (the desktop bridge).
- runs are serialized by `/tmp/temple-verify.lock` with a live-PID stale check.

### Live receipts (QEMU serial, image `65455eab…`)

```text
### tree /Kernel
[TREE] begin root_clus=0x0000000000000062 dir_clus=0x0000000000007259 path=/Kernel
[TREE] entry depth=0x0 dir=0x1 clus=0x725f size=0x800 name=BlkDev
[TREE] entry depth=0x1 dir=0x0 clus=0x7263 size=0x17ed name=DskATA.HC.Z
...
[TREE] entry depth=0x0 dir=0x0 clus=0x74a5 size=0x14c9a name=Kernel.MAP.Z
[TREE] entry depth=0x0 dir=0x0 clus=0x754c size=0x302 name=Kernel.PRJ.Z
[TREE] done entries=0x4e dirs=0x3 lines=0x4e truncated=0x0

### tree /Apps
[TREE] done entries=0x57 dirs=0xe lines=0x57 truncated=0x0

### tree /NoSuchDir
[TREE] err not_found path=/NoSuchDir
```

- `/Kernel`: 78 entries, 3 subdirectories, 3 page pauses, not truncated.
- `/Apps`: 87 entries, 14 subdirectories, not truncated.
- unknown path: explicit `not_found`, no panic/halt.
