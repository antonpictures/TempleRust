# TempleRust AGI nuggets — verified against the actual codebase

Source: injected "dirt" summarizing the *TempleOS* documentary; every claim below was checked
against `/Users/ioanganton/TempleRust-standalone`. Where the injected summary differs from the
code, **the code wins** (corrections in **bold**).

Premise check: original TempleOS is 640×480 / 16-color Ring-0 with a *text* file manager. This
repo is a *TempleRust* rewrite; it is intentionally **not** a pixel-for-pixel TempleOS clone.
**TempleRust Ring-0 has no on-disk filesystem** (no ATA/FAT; boots from a raw image; shell `ls`
lists *learned skills*, not files). Host-side `data/` + `engine/` exist outside Ring-0.

## What is already TRUE here (not just inspiration)

- `#![no_std]`, integer-only, **zero-float, zero-heap** Ring-0 kernel. Only `src/bin/temple_bridge.rs`
  is host `std`. No external crates in the kernel beyond `bootloader_api`/`x86_64`.
- Self-hosted in-kernel compiler `src/jit.rs` + host `exorcist_validate`, emitting `sysv64` code into
  a JIT page at runtime. `SCRATCH` is `[i64; 8]`, slots `0..=7`. `host(8,i,...)=scratch[i&7]`,
  `host(9,i,v,0)=set`. `host()` ≤ 5 args. HolyRust: single-letter `a..z`, `while`, `if`, `return`;
  no `for`, no `&&`/`||`, no `>>`/`<<`, no `**`, no `!=`, no infinite `while(1)`.
  **JIT slot = 2048 bytes** (not 512); `patch frame` source ≤ ~460 chars; kernel shell line buffer 512;
  bridge Exorcist ≤500 chars / ≤48 math-ops for `patch frame`. (My `CREATURE_FRAME` compiles to 2040 B.)
- Fixed tiny schema drives the "no hallucination + deterministic verify" property. (Not `~1.5k` total
  LOC; kernel `src/*.rs` ≈ 5.4k LOC + `src/bin/temple_bridge.rs` ≈ 1.5k. Not `<512`-byte JIT.)
- Deterministic integer **`splitmix64`** (`src/reflex.rs`, `pub const fn`); `hash_token_ascii`,
  `hash_pair`. No floats in Ring-0.
- Timing as entropy source exists: `host(5,a0..a3)=sin_q8`, `host(6)=cos_q8`, `host(7)=tick`,
  `host_tick`, `rdtsc`. **No** explicit hardware-jitter `AfterEgypt` oracle wired to idle mutation yet.
- Tiny-primitive generation: `patch frame`, `host(3,...)` horizontal line + `host(0,...)` pixel +
  `host(4,0,0,0)` clear + `host(10,ascii,x,y,color)`; `host(3,x0,y,x1,c)` draws one row and nothing
  when `x0==x1`. Speech-reactive creature is symbolic HolyRust, not raw pixels/audio over COM1.
- `patch frame` keeps existing code if compilation fails; kernel `src/recovery.rs` flight recorder +
  scar rollback + `hooks::reset_all()` + `jit::compile_frame_slot(src, avoid_ptr)` picking
  `SLOT_FRAME` vs `SLOT_FRAME_B`. (A fully **atomic** swap + auto-revert-on-fault wrapper is NOT yet
  guaranteed for `patch_frame`; `compile_frame_slot` is used at boot. Not `dual-slot rollback` on every mutation.)
- **Air-gapped core + host bridge:** Ring-0 has no networking/ATA/codecs; only narrow COM1. But framing
  is `src/proto.rs` `@TH1 <seq> <cmd> <args> → @TR1 <seq> <status> <type> <payload> <crc32>`, `MAX_FRAME=512`.
  **Not** a `0xFE` binary nerve cord. COM1 `say/jit/patch` + `jit host(9,i,v,0);0` are the COM1 nerve cord.
- **Stigmergicode / stigmergy:** `engine/sifta_scar.py` (`.scar` pheromone ledger `data/scars.jsonl`,
  exponential decay, proof-of-swimming, stigmergic HUD via `jit host(3)/host(10)`),
  `engine/test_sifta_stigmergy.py`, `engine/multi_model_handoff.py`. Passing gate. PLUS in-kernel
  W-table `WTableSpinalCord`, `PAIR:`/`PHRASE:`, `EditOverlay`, `UNKNOWN_THRESHOLD=50`, reflex priorities,
  `splitmix64`, `SIM`, `scars`, `prev_*`/`HOST_SURPRISE`, `stigmergy` scar field.
- **Self-evolving loop:** senses `SCRATCH[0..7]` (+`SCRATCH[7]` TTS/eval-health), efference-copy
  prediction + `HOST_SURPRISE`, LLM cortex `ask_ollama`, `patch frame`/`jit`/`PAIR:`/`PHRASE:`,
  Exorcist `exorcist_validate`, kernel rollback, `CHANNEL_AUTO_CACHE = 18` auto-crystallize verified
  commands, then `<0.1ms`-class reflex. **Not** "Channel 18 AUTO_CACHE" (that's **channel 18** named
  `AUTO_CACHE`; not the string "Channel 18 AUTO_CACHE"). No `2.5-flash-lite`/`3.8-flash` baked in;
  Ollama `lfm3-omni:latest` + `huihui-qwen-27b:latest` + switchable. (No `fixed 64-slot`; W-table
  capacities differ.)

## The 6 TempleOS principles → honest TempleRust mapping + codeable todos

1. **Radical zero-dependency sovereignty / "zero bureaucracy"** (`[00:02:03]`,`[00:32:00]` Terry ring-0,
   no code he didn't write, self-hosted compiler/assembler).
   *Now:* `no_std` kernel + `jit.rs` + `exorcist_validate`, no OS underneath, no std in Ring-0, kernel
   sources are the trust root; host bridge is explicitly outside Ring-0.
   *Todo:* lock `SCRATCH`/`SCRATCH`-`masked` writes to `&7`; never add heap; keep Exorcist as the only
   COM1 gate; assert kernel-image SHA-256 `9f73a73a…` unchanged; **never** run LLM output unverified.

2. **Anti-future-proofing + fixed constraints / "finished & unchanging core"** (`[00:44:53]`,`[00:52:48]`
   "we never plan for the future", `~129k` line ceiling, fixed 640×480 16-color, expandable-format "turds").
   *Now:* tiny rigid schema (`SCRATCH[0..7]`, 2048B JIT, ≤460-char `patch frame`, 8 skill slots,
   `EditOverlay`, W-table), no heap/no floats, **sealed kernel image** + manifest, our own visual core
   (not TempleOS's stock assets). But TempleRust's own LOC is ~5.4k+1.5k, not ~1.5k total; not a 640×480
   TempleOS-identical UI.
   *Todo:* keep a hard LOC ceiling; reject oversize frames; reject unbalanced/forbidden HolyRust;
   snapshot `append_state_bytes` + CRC for reproducibility; **don't** promise TempleOS file-manager parity.
   *(File system note: original TempleOS has a visible text file manager; TempleRust does not. Host `data/`
   + `holy> ls`-skills are separate. "Make it look like TempleOS" is a distinct unimplemented feature.)*

3. **Hardware-timed entropy as an "oracle" without bloat** (`[00:30:51]`,`[00:38:27]` TSC jitter,
   `AfterEgypt`/Oracle, no Markov bloat, "covenant you get out what you put in").
   *Now:* deterministic `splitmix64`, `rdtsc`, `host(5/6/7)`, sensor-arrival deltas, `SURPRISE`.
   Not currently: a dedicated hardware-jitter idle oracle for spontaneous mutation.
   *Todo:* feed `rdtsc`/timer-jitter + sensor-arrival Δ into a small oracle; on low `SURPRISE` idle,
   sample jitter → spontaneous babble/explore/mutation candidate → still gate with Exorcist + rollback.
   Keep deterministic core + no floats.

4. **Generative multi-modal synthesis from tiny primitives** (`[00:38:27]`,`[00:42:39]` hymns/melodies,
   16-color vector drawings from tiny seeds/code; not stored heavy media).
   *Now:* `patch frame` + `host(3)/host(4)/host(0)/host(10)`, Q8.8 spring-damper kinematics
   (`step_spring_damper_q88`), speech-red/widening mouth, telemetry bars; LLM emits compact symbolic
   code, never raw pixel/audio streams over COM1.
   *Todo:* add a `host()` API for notes/melody + simple music from integer seeds (Ring-0 integer-only);
   evolve a compact creature genome `<460`B → mutate → verify → render; keep it symbolic.

5. **Air-gapped core + host bridge split / "using another OS alongside"** (`[00:03:14]`,`[00:03:35]`
   no networking/no modern drivers to stay uncorruptible; use a host OS alongside).
   *Now:* Ring-0 air-gapped; no sockets/codecs in kernel; only narrow COM1 `@TH1/@TR1` + `jit host(9,...)`;
   `temple_bridge.rs` host `std` does Ollama/say/camera/mic/ffmpeg/PMU; bridge holds no raw authority
   (Exorcist first).
   *Todo:* keep `proto` + `exorcist_validate` as the only boundary; version the COM1 protocol; never
   let COM1 text patch scratch outside `host(9,0..7,...)`. **Do NOT** assert `0xFE`; current = `@TH1/@TR1`+CRC32.

6. **Self-evolving loop: Offering → Oracle → Covenant = Action → Surprise → Distillation**
   (`[00:30:35]`,`[00:44:15]`).
   *Now:* Sense `SCRATCH` → predict (efference) → `HOST_SURPRISE` → wake cortex → propose small mutation
   → `exorcist_validate` + kernel rollback → crystallize verified reflex (`PAIR/PHRASE/EditOverlay` +
   channel-18 `AUTO_CACHE`) → `<0.1ms`. Stigmergic `.scar` + `W-table`.
   *Todo:* crystallize only if verified; add "verify after accept" re-test + auto-revert on fault; keep
   `CORTEX_BUSY`, dirty-check, `sim`; **no bloat** in codebase; keep `unknown`/`JIT_ERR` silent-failure
   handling. ("Mysticism" isn't a feature; this is the concrete loop.)

## Honest corrections to the injected "nuggets"

- `<512`-byte JIT → **2048** JIT slot; `<460`-char frame; **500**-char bridge Exorcist; **not** `<512`.
- `SCRATCH[0..7]` = **8** slots `0..=7`, **not** `0..7`-only-vs-8 ambiguity; no `scratch[20/21]`.
- `splitmix64` **exists**; no `splitmix64`-based PRNG stream required for the core; `host(5/6)` sin/cos.
- `~1,500-line codebase` → **~5.4k kernel + ~1.5k bridge**.
- `fixed 64-slot EditOverlay/W-table` → **different capacities**; `EditOverlay`, W-table; **not** all 64.
- `dual-slot rollback` → **`SLOT_FRAME/SLOT_FRAME_B` `compile_frame_slot`** + `recovery` rollback; **not**
  guaranteed atomic for `patch_frame`.
- `0xFE nerve cord` → **`@TH1→@TR1` + CRC32 COM1 protocol**, `MAX_FRAME=512`.
- `2.5-flash-lite / 3.8-flash` → not baked in; **Ollama `lfm3-omni:latest`** + **`huihui-qwen-27b:latest`**.
- `460 chars` vs `500` → source **~<460** for frames; bridge hard cap **500**; kernel line **512**.
- "fixed low-res 16-color" → my `CREATURE_FRAME` draws on **1280×720** 16-color; not 640×480.
- "TempleRust = original TempleOS look + file system" → **not** true; separate visual core, no Ring-0 FS.

## stigmergicode.com / stigmergicoin.com (requested sites)

- In-repo **"stigmergicode"** = stigmergy engine above; **working + tested**. Confirm: `./target/debug/gate_runner`
  (`test_sifta_stigmergy`) → ALL_PASS; `cargo run --bin test_reflex`.
- **stigmergicode.com** and **stigmergicoin.com** both **DNS-resolve** (Cloudflare `104.21.*` /
  `172.67.*`) but currently serve **HTTP 502** from origin ("error code: 502"). I **cannot** bring them
  online from here: no DNS/Cloudflare/origin access, no hosting/deploy. Honestly: origins are down.
- Powering them by `huihui-qwen-27b:latest`: model **is** present (`ollama list`, 10 GB). TempleRust
  cortex can `model huihui-qwen-27b` / `/model huihui-qwen-27b:latest` → `huihui-qwen-27b:latest`;
  **not** automatic for websites. A web app would need a separate deployable backend + origin fix +
  DNS; not built/claimed here.

## `/model` (and `/models`) fix applied

`/model`, `/models`, `/model <name>`, `model <name>`, `switch cortex to`, `change cortex to` are
**bridge commands** now; `/model` shows current + usage; `/models` lists live Ollama `/api/tags`;
`/model huihui-qwen-27b:latest` switches cortex. Removed `/no_think` injection + strip `/`-tokens
from LLM output (the old `say /model /no_think` contamination). `model huihui|27b`→`huihui-qwen-27b:latest`;
`model lfm|omni`→`lfm3-omni:latest`.
