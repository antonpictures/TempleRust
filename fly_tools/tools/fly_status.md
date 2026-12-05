---
name: fly_status
kind: com1
command: fly status
args: none
summary: Ring-0 fly position, mood, ticks, ink and target age.
---
Returns the living fly's current state from Ring 0: position (x, y), target
(tx, ty), mood (calm/curious/alert/drowsy), energy, frame tick counter,
connectome ticks, and how long ago it last laid ink or reached a target
(ink_age / target_age).

Use when you need to know where the fly is or how it feels.
Takes no arguments.
