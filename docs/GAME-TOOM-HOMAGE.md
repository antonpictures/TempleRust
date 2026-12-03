# TEMPLE MAZE — a native homage game

`maze` is a small first-person wireframe maze built into TempleRust itself.
It is **not** TOOM, DOOM, or any port of the `Church-of-Templeos` source. That
upstream project is a full HolyC DOOM engine (~32 MB, 86 files) requiring
TempleOS's C drive, WAD assets, `F64` floats, classes, mouse, and filesystem.
TempleRust has none of those: its language is the tiny integer-only HolyRust in
`src/jit.rs`. A direct port would mean rebuilding TempleOS, which `docs/SCOPE.md`
explicitly refuses.

## What was actually added

- `src/presets.rs`: a fixed-point DDA raycaster — 16×16 grid map, Q8 position,
  Q8 angle table from the existing sine LUT, integer-only wall distance and
  height, 156 vertical wall strips, distance/side colour shading, ceiling and
  floor bands. No floats, no allocation, no new dependency.
- `src/shell.rs`: `maze` command and help line. `q` exits back to `holy>`.

Controls: `w`/`s` move forward/back, `a`/`d` turn, `q` quit. Arrow keys are
extended scancodes and are not mapped.

## What it proves

- A playable program can live inside the toy kernel without changing its
  execution model: still `no_std`, Ring 0, zero floats/SSE.
- Current release image SHA-256:
  `99cb10c1f2bd9e75f1b43e5accde9cf41d60d65ac5f9f657d23dd79499b9c05f`
  (adds read-only telemetry and the second native game, DIAMOND DROP).
  Historical image: `b84de73a96942bd57f4729950f92570de10ce6c3b01d3b7eeef1ed308a321d83`.
  All earlier freeze anchors are preserved.
- The full adversarial and LLM gates still pass — adding the game did not
  weaken verification or touch promotion boundaries.

## Provenance

Inspired by the TempleOS/DOOM spirit and the `Church-of-Templeos` org's TOOM
project (`https://github.com/Church-of-Templeos/TOOM`). No upstream code was
copied, and no license was assumed. This is an independent homage written here.
