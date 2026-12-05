# TempleRust Gems — from the TempleOS transcript

This document captures the relevant gems from the TempleOS video transcript that
apply to TempleRust. TempleOS is Terry Davis's full operating system; TempleRust
is a deliberately small toy kernel. Only the gems that fit TempleRust's scope
are listed here.

## Gems that apply to TempleRust

1. **Ring-0 everything.** "Everything runs in Ring 0... there's no separation
   of privileges." TempleRust runs everything in Ring 0 with no memory
   protection. This is intentional and documented in `docs/SCOPE.md`.
2. **Small games.** TempleOS games are hundreds of lines of code including 3D
   sprites. TempleRust has `cube`, `maze`, `blocks`, `flapbat`, `doodle`,
   `varoom` — all small, all in Rust or HolyRust.
3. **Oracle (God Word / God Passage).** TempleOS uses a timer-based RNG to
   generate random words and Bible passages. TempleRust has `oracle GOD SAYS`.
4. **God Doodle (Shift+F6).** Terry used RDTSC entropy to draw procedural
   sprites. TempleRust has `doodle` — an RDTSC-seeded mandala generator.
5. **Simpler syntax than C.** TempleOS's HolyC auto-prints strings and doesn't
   need `main()`. TempleRust's HolyRust JIT is even simpler: single-letter
   variables, integer-only, no functions, no classes.
6. **Full control over hardware.** TempleOS gives complete hardware control.
   TempleRust gives full Ring-0 access in QEMU (RWX JIT pages, framebuffer,
   COM1, PS/2).
7. **Fast execution.** "It's going to be much faster in TempleOS... it just runs
   as fast as it possibly can." TempleRust's JIT compiles directly to x86-64
   machine code with no interpreter overhead.
8. **Everything is a text file.** TempleOS stores sprites and code in the same
   text format. TempleRust stores HolyRust source as ASCII in skill slots.
9. **No bloat.** "The entire OS had to fit within 120,000 lines of code."
   TempleRust's kernel is ~1,500 lines of Rust.

## Gems that do NOT apply to TempleRust

- **DolDoc widgets** ($LK$, $MA$) — TempleRust has no document system.
- **CD support / mounting drives** — TempleRust has no filesystem.
- **Holy Spirit menu / Q&A** — TempleRust has `oracle`, not a Q&A system.
- **God Song (F6)** — TempleRust has no audio output.
- **Task manager (TaskRep)** — TempleRust has no task scheduling.
- **Bible embedded in OS** — TempleRust has no Bible.
- **Sprites embedded in source code** — TempleRust has no sprite format.
- **CD image mounting** — TempleRust has no CD support.
- **Auto-print strings** — TempleRust's HolyRust has no strings.
- **No main function needed** — TempleRust's JIT compiles expressions, not
  programs with entry points.

## Relevant LLM bridge knowledge

The bridge's SYSTEM_PROMPT (in `src/bin/llm_bridge.rs`) should include:
- HolyRust grammar (single-letter vars, integer-only, no strings)
- Available commands: `save`, `save frame`, `exec`, `frame`, `jit`, `patch`,
  `reset`, `cube`, `varoom`, `maze`, `blocks`, `flapbat`, `doodle`, `inspect`,
  `oracle`, `evolve`, `ls`, `help`, `reboot`
- Host syscalls: `host(0,x,y,color)`, `host(3,x0,y,x1,color)`,
  `host(4,0,0,0)`, `host(5,angle,0,0)`, `host(6,angle,0,0)`,
  `host(7,0,0,0)`, `host(8,idx,0,0)`, `host(9,idx,val,0)`
- Rule: promotion is NEVER automatic; a human must explicitly authorize it
- Rule: candidates that mutate state or change pixels/return value are rejected

See also: `docs/MILESTONE-4.md` for the exact HolyRust EBNF.
