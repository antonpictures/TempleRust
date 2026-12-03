# TEMPLE RUST — a toy TempleOS in Rust

**Thesis:** TempleOS in spirit, Rust in body. A tiny `no_std` x86-64 OS that boots in QEMU,
runs entirely in ring 0, has a 16-color VGA framebuffer, a cooperative shell, a HolyC-style
JIT you can type into at runtime, and a fixed-point LLM as its "oracle" — all under `scratch/`.

**Not:** a TempleOS clone, a general-purpose OS, networked, POSIX-compatible, or safe to run
on bare metal. It is a stunt: reproducible, readable, and demoable in a VM.

**Body rule:** everything lives here in `scratch/temple-rust/`. No root-level instruction
files, no copies of the project, no secrets in commits.

---

## Architecture at a glance

```
QEMU x86-64
 └─ bootloader crate → Rust kernel (x86_64-unknown-none, no_std, no libc)
     ├─ ring-0 single address space, cooperative tasks (yield, no preemption)
     ├─ VGA 640×480 / 16-color planar framebuffer (mode 12h), font + blit
     ├─ PS/2 keyboard (IRQ1) → line editor → shell
     ├─ bump allocator + one fixed executable JIT page (hand-rolled x86-64 encoder)
     ├─ "HolyRust" mini-language: numbers, arithmetic, vars, if/while, print, draw(x,y,c)
     ├─ DolDoc-lite: text objects with embedded clickable commands
     └─ TempleLlama: Q-format fixed-point transformer, attention rendered on VGA
          ↑
    COM1 serial bridge ← host script (LLM writes HolyRust → live kernel patch)
```

---

## Phases (each ends with a demo you can see)

### Phase 0 — Toolchain + boot
- Install `x86_64-unknown-none` target and QEMU (`brew install qemu`).
- Cargo workspace, `#![no_std] #![no_main]`, custom panic handler, boot via `bootloader`.
- Acceptance: `qemu-system-x86_64` shows `TEMPLE RUST 0.1` + a blinking cursor on the framebuffer.

### Phase 1 — Display, keyboard, shell
- Planar VGA 16-color driver (4 planes, ports `0x3C4`/`0x3CD`), 8×16 bitmap font, `putc`/`puts`/`cls`.
- 8042 PS/2 keyboard IRQ1, scancode table, line editor with backspace/history.
- Commands: `help`, `cls`, `ver`, `peek <addr>`, `poke <addr> <val>`, `yield`, `reboot`.
- Acceptance: type `help` and see a colored menu; `poke` changes a screen byte live.

### Phase 2 — HolyRust JIT (the signature stunt)
- Tiny expression language → hand-encoded x86-64 (`mov`, `add`, `imul`, `cmp`, `jmp`, `call`, `ret`).
- Emit into a buffer, copy to an executable page, call as a function pointer from ring 0.
- REPL: `jit 1+2*3` → `7`; `jit draw(10,10,4)` paints a pixel.
- Acceptance: a function defined and JIT-compiled from the shell modifies live framebuffer state.

### Phase 3 — DolDoc-lite + live kernel patching
- Text objects with embedded commands (`[[cmd]]`), cursor-follow hyperlinks, `cat <doc>`.
- `patch <symbol> <holyrust>` replaces a shell/graphics routine pointer at runtime — no reboot.
- Acceptance: patch the border-draw routine from the shell; border color changes immediately.

### Phase 4 — TempleLlama (fixed-point inference, no floats)
- Port `llama2.c` math to Rust in Q8.8/Q4.16: tokenizer, matmul, RoPE, attention, softmax, sampling.
- Weights baked in with `include_bytes!` from a converted `.bin` (tiny model first).
- Render attention heads as 16-color bars on the VGA framebuffer.
- Acceptance: `oracle "tell me a story"` → tokens appear textually, attention viz animates.

### Phase 5 — LLM-over-serial kernel developer
- 16550 COM1 driver, line receiver; host script streams LLM-generated HolyRust into the shell.
- Demo prompt: "add a rotating torus wallpaper" → LLM writes JIT code → torus appears, no reboot.
- Acceptance: host sends one code block; VM visibly changes its own wallpaper.

### Phase 6 — Polish
- 3D rotating torus wallpaper (fixed-point sine table), PC-speaker beep, QEMU screenshot → PPM.
- `demo` command runs the whole 60-second guided tour.

---

## Ground rules / risk notes
- **Containment:** QEMU only. Ring 0 + no memory protection + JIT means a bug can wedge the VM, not the Mac.
- **Toolchain risk:** `bootloader` crate compatibility with rustc 1.100 — pin versions in `Cargo.lock` if needed.
- **No QEMU yet:** install before Phase 0 demo. `rustup target add x86_64-unknown-none`.
- **Weights:** keep any model file small and outside git if large; no secrets ever.
- **Naming:** project folder `scratch/temple-rust/`; single artifact; no body-root writes.

## Start here (next commands)
1. `rustup target add x86_64-unknown-none && brew install qemu`
2. `cargo init --name temple-rust` inside this folder; add `bootloader`, `x86_64` deps.
3. Phase 0 skeleton → boot string → screenshot → receipt in the SIFTA app.

*Created 2026-11-28 as a playful local build. Not published to GitHub unless asked.*
