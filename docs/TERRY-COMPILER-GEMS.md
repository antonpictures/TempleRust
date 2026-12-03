# Terry Davis on Compiler Architecture — Nuggets from the TempleOS Compiler Walkthrough

This document captures the architectural gems from Terry Davis's compiler walkthrough
transcript, translated and applied where relevant to TempleRust's JIT and interpreter design.

## Nuggets & Principles

1. **Merged Lexer, Preprocessor, and Punctuation**
   - *Terry's Design:* No separate preprocessor file or intermediate token streams; `lex` is a function called directly by the parser with preprocessor `#include`/`#define` built in. Punctuation marks (like `;`, `{`, `}`) are returned directly as their ASCII values rather than unique token enums.
   - *TempleRust Application:* Our JIT compiler (`src/jit.rs`) similarly parses straight ASCII streams on the fly with zero intermediate files, minimal allocation, and single-pass expression evaluation.

2. **Stack Machine Intermediate Representation**
   - *Terry's Design:* The parser outputs stack machine intermediate code (reverse Polish notation), which optimization passes then simplify and convert to register allocations.
   - *TempleRust Application:* Our HolyRust JIT compiles high-level arithmetic and `host()` calls directly into x86-64 machine code via a lightweight stack-based expression compiler (`src/jit.rs`).

3. **Minimal Abstraction & No Bloat**
   - *Terry's Design:* "One of my principles in this operating system is minimal abstraction... I don't want function I don't want anything you have to go look up... no macro functions, no typedefs."
   - *TempleRust Application:* Enforced strictly in TempleRust: `no_std`, `no_main`, zero floats, zero heap allocation, no complex macro wrappers, and pure integer Q15/Q16 math in `src/llama.rs`.

4. **Direct Machine Code Generation (No Assembly Files)**
   - *Terry's Design:* "We don't make assembly source... we make machine code right in the back end, not assembly code... just-in-time is easier than ahead-of-time."
   - *TempleRust Application:* TempleRust's JIT emits raw x86-64 machine code directly into executable pages (`JIT_PAGE`, `SKILL_PAGE`) with zero external assembler invocation.

5. **Position-Independent and Relocatable Code**
   - *Terry's Design:* Position-independent code patched at load/run time via explicit address offset tables.
   - *TempleRust Application:* TempleRust JIT slots run with explicit `host_table` base pointers passed via System V AMD64 ABI (`extern "sysv64" fn(host_table: *const usize, tick: u64) -> i64`).
