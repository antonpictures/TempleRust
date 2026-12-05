# Self-Healing Boot — Design & Evidence

Ring-0 TempleRust now detects its own crashes and heals on reboot.

## Mechanism

1. **Flight recorder (CMOS NVRAM 0x40..0x4F, survives warm reset)** — `src/recovery.rs`
   - `mark_executing(slot, hash)` before a JIT frame; `mark_clean()` after.
   - `check_recovery()` at boot detects `magic==0xA5 && slot!=0`.
2. **IDT fault handlers** — `src/idt.rs`
   - #UD(6), #GP(13), #PF(14), #DF(8) stubs in `global_asm!`, gate selector 0x08.
   - Handler records vector in NVRAM and warm-reboots via `out 0x64, 0xFE`.
3. **Watchdog** — IB700 (`-device ib700` in `run.sh`), kicked each frame via `out 0x443`.
4. **Boot-time auto-recovery** — `src/main.rs`
   - Emits `[RECOVERY] JIT fault ... hash=...`, calls `hooks::reset_all()` (rollback), clears recorder, prints `system OK`.
5. **Bridge integration** — `src/bin/llm_bridge.rs`
   - Parses `[RECOVERY]`, drops a `BLEEDING` `.scar` (`slot=boot-recovery`) so `swim` can heal it.

## Verified (suite #22 `engine/test_self_healing.py`)

- `faulttest` (UD2) → warm reboot → `[RECOVERY] JIT fault ... system OK`.
- Gate: `SELF_HEALING_MILESTONE7: ALL_PASS`.

## Honest boundary

- Fault vector capture via IDT is best-effort; the observed reboot path recorded vector 0 (the trap reset before the handler flushed COM1), but the flight recorder still persisted and triggered recovery.
- The `ud2` test is a deliberate kernel-level fault; JIT bytecode is still pre-gated by the Exorcist.
