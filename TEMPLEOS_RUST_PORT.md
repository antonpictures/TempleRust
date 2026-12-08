# TempleOS → Rust conversion

Started 2026-12-07 at the owner's direction: convert Terry Davis's
TempleOS code (HolyC, public domain) to Rust, file by file, faithfully —
not a from-scratch reimagining hastily inspired by it. The existing
TempleRust kernel/shell/games remain original Rust work (the runtime
these conversions link into); this program converts TempleOS's own
algorithms, formats and data structures into tested Rust modules under
`src/templeos/` (and topical dirs where they already live).

## Scale (honest)

- `extracted_templeos/` (extracted from `TempleOS.ISO`, untracked by git):
  **500 `.HC` files + 7 `.HH` files**.
- `Kernel/` alone: 73 files, ~16k lines (top level) plus `Mem/`.
- A faithful full conversion is a long, systematic program, not a
  weekend rewrite. Order is leaf-first: dependency-free algorithms and
  data formats first (each with gate tests pinning Terry's exact
  behavior), then string/format layers, then task/memory/scheduler
  semantics, then Adam/Compiler/Apps/Demo.

## Conversion rules

1. One TempleOS source file → one Rust module, with a header naming the
   exact source file and functions (see `src/templeos/qsort.rs`).
2. Algorithms, constants and data layouts preserved bit-for-bit where
   the HolyC semantics are defined. Deviations are forced (Rust safety,
   no-alloc kernel, out-params → returns) and documented in the module
   header — never silently "improved".
3. Every converted module gets gate tests (`gate-tests/tests/templeos_port.rs`
   or a topical suite) with expected values computed from Terry's
   formulas, before it is called done.
4. Reference `.HC` sources stay in `extracted_templeos/` (untracked);
   converted Rust is what ships.

## Status

### Converted and gate-tested ✓

| TempleOS source | Rust module |
|---|---|
| `Kernel/QSort.HC` (`QSortI64`, `QSort2a`, `QSort2b`, `QSort`) | `src/templeos/qsort.rs` |
| `Kernel/KDate.HC` pure conversions (`YearStartDate`, `Struct2Date`, `Date2Struct`, `DayOfWeek`, `First/LastDayOfMon/Year`, `Bcd2Bin`) + `KernelA.HH` types/constants | `src/templeos/kdate.rs` |

### Faithful ports that predate this program ✓

| TempleOS source | Rust module |
|---|---|
| `Downloads/Linux/TOSZ.CPP` (`CArcCompress` …) — decompressor | `src/fs/arc_lzw.rs` |
| `Adam/Gr/GrSpritePlot.HC` + `Gr.HH` (CSprite binary format) | `src/gr/sprite.rs` |
| DolDoc format (`Doc/`, `Kernel/Doc`) — parser/renderer, partial | `src/doldoc.rs` |
| `Bible.TXT` on the ISO — god-word/passage bank (data) | `src/afteregypt.rs` |
| HolyC string/memory runtime semantics — partial | `src/holyc/string.rs` |

### Pending (in order)

- `Kernel/KDate.HC`: `NowDateTimeStruct`/`Now` — CMOS RTC reads
  (ports 0x70/0x71, struct byte overlay, `sys_semas` lock); port
  against the existing RTC layer when converting `KUtils`/`KInts`.
- `Kernel/KMathA.HC`, `Kernel/KMathB.HC` — math primitives.
- `Kernel/StrB.HC`, `StrA.HC`, `StrPrint.HC`, `StrScan.HC` — string
  library; first audit against the partial `src/holyc/string.rs`.
- `Kernel/KHashA.HC`, `Kernel/KHashB.HC` — hash tables.
- `Kernel/KDefine.HC`, `Kernel/KDataTypes.HH`, `Kernel/KernelA/B/C.HH`
  — constants/types (reference for all other conversions).
- `Kernel/KUtils.HC`, `Kernel/KMisc.HC`, `Kernel/KExts.HC`.
- `Kernel/Compress.HC` — compressor side (decompressor already ported).
- `Kernel/FunSeg.HC`, `Kernel/Mem/*` — memory management semantics.
- `Kernel/KLoad.HC`, `Kernel/KTask.HC`, `Kernel/Sched.HC`,
  `Kernel/MultiProc.HC`, `Kernel/KMain.HC` — loader/task/scheduler.
- Then `Adam/`, `Compiler/`, `Apps/`, `Demo/` file-by-file.
