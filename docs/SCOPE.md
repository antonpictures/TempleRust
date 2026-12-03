# TempleRust Scope — Standing Decision

Recorded 2026-11-29. This file exists so a future agent does not "improve" the
kernel into a different project and silently invalidate the release anchors.
It is a scope decision, not a claim that other systems are inferior.

## What TempleRust is

- A **sealed toy**: `no_std` Ring-0 x86-64 kernel booting in QEMU, with a fixed
  1280×720 16-color split framebuffer, PS/2 keyboard, COM1, a hand-rolled JIT,
  and a fixed-point integer oracle.
- A **host-driven verifier**: the kernel reports facts; the Mac owns staging,
  benchmarking, policy, promotion decisions, and the hash-chained SELF_MODEL
  ledgers. See `docs/COM1-PROTOCOL.md` for the contract.
- A **gated local-LLM loop** (Milestone 4): a local model proposes HolyRust
  candidates; `NoPromotionClient` forbids `promote`/`revert`; every attempt is
  receipted; the kernel image is byte-identical before and after.
- A **one-person, user-developer system**: small enough to hold in one head,
  documented at fixed paths, with every release pinned by a manifest and image
  hash. `README.md` is the folder map; `REPRODUCE.md` is the gate list.

## What TempleRust is not

Not a real OS, not general-purpose, not networked, not a TempleOS clone, and
not a host for an autonomous agent that can deploy its own changes. Ring 0, no
MMU protection, RWX JIT pages, and QEMU as the outer fault boundary are
intentional toy constraints.

## Explicit refusals

| Proposal | Decision | Reason |
|---|---|---|
| Guest networking, NIC drivers, Gopher/FTP | **Refuse** | Host COM1 bridge already provides the experiment channel; a guest stack would change the kernel image and invalidate all anchors. |
| VBE / variable resolution / 32-bit color / higher FPS | **Refuse** | `framebuffer_crc` is the functional-equivalence oracle; changing pixel format or resolution changes every prior receipt. |
| AHCI/SATA, UEFI/Limine boot | **Refuse** | BIOS + raw image is reproducible and sufficient in QEMU; bootloader/image bytes are sealed. |
| Renaming HolyRust → ZealC, importing an external `LANG_SPEC.md` grammar | **Refuse** | That is a different language and a different project. Our grammar is derived from `src/jit.rs` and pinned in `docs/MILESTONE-4.md` and the M4 prompt. |
| Automatic promotion or a larger autonomous mandate | **Refuse** | Human authorization is non-negotiable; `NoPromotionClient` must remain enforced. |
| Multi-frame `BENCH` streaming | **Defer** | Separate future task, explicitly deferred in the Milestone 3 directive; it expands the COM1 protocol. |
| Any other kernel-image change | **Human decision only** | Requires a new release anchor, full gate re-run, new tag and tarball. Never fold it into a docs-only commit. |

Modern forks such as ZealOS are legitimate projects with different goals
(usable hardware support, modern boot, networking). TempleRust deliberately
keeps the smaller target; we take only their documentation-and-clarity
discipline, not their feature set.

## Change rule

1. Docs/host-only changes: allowed, but regenerate `RELEASE-MANIFEST.json`,
   re-run all eight gates, commit, tag, and archive a fresh snapshot.
2. Kernel changes: require explicit human approval, a new image hash, a new
   manifest, a full gate re-run, and a new freeze tag. Historical freeze tags
   and receipts are never rewritten.
3. Frozen receipts (`data/*-receipt*.jsonl`, `data/chain-receipt.jsonl`) are
   never overwritten; new runs go to gitignored mutable ledgers.

## Known operational limits

- **Routing heuristic in the bridge.** The bridge routes input to `exec <name>`
  when the input exactly matches a known skill name, and routes `save`/`jit`/
  `patch` lines containing `host(` directly to the kernel. This is a string
  check, not a semantic parse. A prose sentence that happens to match a skill
  name, or a natural-language `save` that contains `host(`, could be misrouted.
  Note as a known limit; fix with a proper grammar-aware parser if needed.
- **`if(...)` is supported.** The TempleRust JIT supports `if`/`else` and
  `while` with single-letter variables and integer expressions. The earlier
  claim that `if` was unsupported was wrong and has been corrected (tested
  empirically: `if(x==1){y=2;}0` compiles to 115 bytes).
- **Voice quality.** The bridge default voice was changed from `Zarvox` to
  `Reed` (Siri en_US) for better quality. This is cosmetic and does not affect
  any receipt or kernel state.
