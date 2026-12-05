---
name: draw
kind: com1
command: draw <subcommand> ...
args: clear | line x0 y0 x1 y1 | circle cx cy r color | rect x y w h color | fill x y w h color | pixel x y color | text x y STRING
summary: Draw one primitive on the Ring-0 canvas.
---
Draws a single primitive on the Ring-0 canvas (832x712, 16 colors).

Subcommands:
  clear                    - clear the canvas
  line x0 y0 x1 y1          - line between two points
  circle cx cy r color     - circle outline
  rect x y w h color       - rectangle outline
  fill x y w h color       - filled rectangle
  pixel x y color          - single pixel
  text x y STRING          - text at (x, y)

Coordinates are integers inside the canvas. Color is 0..15.
Example argument: circle 400 350 30 10
