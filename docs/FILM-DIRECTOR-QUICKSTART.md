# Film director quick start — TempleRust visuals

Everything below is already working. No kernel changes, no screen-recording
permission, no fabricated frames.

## 1. Build once

```bash
cd /Users/ioanganton/temple-rust
cargo kernel
cargo +nightly image
```

## 2. Play interactively (on your Mac)

```bash
./target/debug/temple_launch          # QEMU window + stdio serial
```

At the `holy>` prompt (or in `src/bin/llm_bridge.rs`, where explicit `save`/`jit`/`patch` lines with `host(` now go straight to the kernel):

| Command | Visual | Keys |
|---|---|---|
| `varoom` | pseudo-3D curving road, sky/sun, race car, live HUD | `a`/`d` steer, `w`/`s` speed, `q` quit |
| `flapbat` | one-key obstacle game: green pillars, gaps, bat, score | `w`/space flap, `q` quit |
| `maze` | first-person wireframe maze (fixed-point raycaster) | `w`/`s` move, `a`/`d` turn, `q` quit |
| `blocks` | falling-block puzzle on black, 10×16 grid | `a`/`d` move, `w` rotate, `s` drop, `q` quit |
| `cube` | rotating wireframe cube on black | automatic; nothing to press |
| `inspect` | deterministic read-only telemetry (terminal text) | none |
| `jit 1+2*3` | JIT machine-code dump + `jit ret=7` | none |
| `oracle GOD SAYS` | fixed-point aphorism + attention bars | none |

## 3. Capture real frames as PNGs (best for editing)

```bash
python3 tools/capture_game.py --scene varoom --frames 24 --interval 0.4 --out /tmp/varoom-shots
python3 tools/capture_game.py --scene blocks --frames 12 --keys d,w,s --out /tmp/blocks-shots
python3 tools/capture_game.py --scene cube --frames 6 --interval 2.0 --out /tmp/cube-shots
python3 tools/capture_game.py --scene maze --frames 6 --keys w,d,w --out /tmp/maze-shots
```

Each output is a real 1280×720 QEMU framebuffer capture via QEMU monitor
`screendump`, converted to PNG on the host. Use a longer `--interval` for
`cube` (the frame hook redraws every 2000 ticks).

Verified: `varoom` frames all differ; `blocks` frames differ when keys are sent;
`cube` frames change with a 2 s interval.

## 4. Turn frames into video

```bash
ffmpeg -framerate 24 -i /tmp/varoom-shots/varoom_%03d.png \
  -c:v libx264 -pix_fmt yuv420p /Users/ioanganton/Desktop/varoom-clip.mp4
```

Add narration with macOS `say` (no cloud TTS):

```bash
say -v "Ava (Premium)" -o /tmp/narration.aiff "Your line here."
ffmpeg -i /Users/ioanganton/Desktop/varoom-clip.mp4 -i /tmp/narration.aiff \
  -c:v copy -c:a aac -shortest /Users/ioanganton/Desktop/varoom-final.mp4
```

## 5. Ready-made artifacts on the Desktop

- `TempleRust-varoom.png` — road racer with HUD
- `TempleRust-blocks.png` — falling blocks
- `TempleRust-maze.png` — wireframe maze
- `TempleRust-demo-female.mp4` — 2:24 six-scene demo with female narration
- `TempleRust-demo.mp4` — same demo with male narration

## 6. Automated visual agent (optional B-roll)

```bash
python3 tools/run_vlm_agent.py --game blocks --steps 8
```

Local `lfm3-omni` reads real frames and sends keys through COM1; every step is
hash-chained to `data/vlm-agent.jsonl`.

## Honest framing for an audience

The visuals are a toy 16-color QEMU kernel, not a modern game engine. Say so.
The interesting part is that every frame and every decision is captured and
receipted, and the AI cannot promote its own changes.
