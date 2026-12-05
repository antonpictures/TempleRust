---
name: fly_sense
kind: com1
command: fly sense
args: none
summary: Read the fly's interoception: TSC delta, luma, motion, serial.
---
Returns the fly's raw hardware senses from Ring 0: TSC delta since the last
sample, average luma of the framebuffer region it sees, motion energy, and
serial activity.

Use when you want to reason about what the fly is actually perceiving
(brightness, motion, load) rather than where it is.
Takes no arguments.
