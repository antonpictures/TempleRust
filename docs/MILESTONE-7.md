# TempleRust M7 — Embodied Autonomy and Hardware Independence

Status key: **PLANNED / IMPLEMENTED / TESTED / VERIFIED / FAILED / HARDWARE / UNVERIFIED**.  
Rule: no claim upgrades. "Exists" = code inspected; "Works" = executed; "Passes" = test output observed; "Verified" = evidence reproducible/inspected.

## Deliverables & Acceptance Tests

| Deliverable | Acceptance test | Status | Evidence / Notes |
|---|---|---|---|
| Ear Layer 2 (speaker identity) | Reproducible speaker verification tests; local consent-based enrollment (`0600`); measured FAR/FRR on real room/background fixtures | IMPLEMENTED, TESTED, **VERIFIED (synthetic fixtures only)**; **FAR/FRR UNVERIFIED** | `engine/test_ear_identity.py` 16/16. 29-suite 2/2 ALL_PASS on `e8dbb57b…` before audio re-anchor. Real owner vs YouTube/room-noise WAV calibration not yet measured. |
| Native audio (8254 PIT) | Kernel-generated sound without host TTS; QEMU `-audiodev wav` non-silence receipt | **VERIFIED** | `src/audio.rs`, shell `snd/godsong/nosnd`, `engine/test_audio.py`. 31-suite 2/2 ALL_PASS on `7d98a006...`. PC speaker square-wave tone path (PIT mode 3), **not** PCM/HDA. |
| PS/2 mouse | Actual pointer events in kernel (`GetMsg`/message queue) | **PARTIALLY VERIFIED** (polling + msg queue) | `src/mouse.rs`, `src/msg.rs`, aux init, 3-byte packets, `[MSG]` key/move/l-down/l-up receipts, `msgscan`. `engine/test_mouse.py`, `engine/test_msg.py`. 37-suite 2/2 ALL_PASS on `90289d52...` (msgget/msgpop included). `scanmsg`/`getmsg` mask+blocking semantics **VERIFIED**. 37-suite 2/2 ALL_PASS on `73837df8...` (`/tmp/vovernight-r10-1.log`, `/tmp/vovernight-r10-2.log`, EXIT1=0 EXIT2=0). getmsg outlined #[inline(never)] to avoid exec() stack-frame bloat. DolDoc LK click hitbox/dispatch **VERIFIED**. 38-suite 2/2 ALL_PASS on `54f489f9...` (`/tmp/vovernight-r11-1.log`, `/tmp/vovernight-r11-2.log`, EXIT1=0 EXIT2=0). |
| Homeostasis | Measurable drive-state feedback: Perceive -> Update Drive State -> Act -> Observe Consequence -> Adapt (Energy, Social/Safety, Curiosity) | **VERIFIED** | `src/homeostasis.rs`, shell drives/drive commands, `engine/test_homeostasis.py`. 32-suite 2/2 ALL_PASS on `29b77b2b...`. |
| 3D projection | Deterministic rendering tests (`Mat4x4`, `GrLine3`, mesh/fill/z or painter) | **PARTIALLY VERIFIED** (wireframe + trig) | `gr3d` wireframe cube CRC, `trigtest` Q24 sin/cos deterministic receipts. `engine/test_gr3d.py`, `engine/test_trig.py`. 37-suite 2/2 ALL_PASS on `90289d52...` (r8f) and on rollback seal `4c1f51ae...` (`/tmp/vovernight-r9b-1.log`, `/tmp/vovernight-r9b-2.log`, EXIT1=0 EXIT2=0). Full Mat4x4 pipeline, GrLine3, mesh fill, z-buffer, remaining CSprite elements still PLANNED. |
| Physical boot | Successful boot on documented hardware, split into discrete gates | PLANNED / HARDWARE | Gates: (1) UEFI GOP framebuffer, (2) AHCI/NVMe block read, (3) APIC/PIC+PIT IRQ routing, (4) physical UART/COM1 bridge. No "booted" claim without per-gate receipts. |
| Mutation log prompt race | `MutationLog.wait_prompt` must not return on a stale prompt or drop framed bytes | IMPLEMENTED,TESTED (gate pending) | `engine/replay_log.py` preserves trailing data, waits through last prompt; `engine/test_wait_prompt_race.py` 20 cycles ALL_PASS. `engine/protocol.py` now waits through boot prompt before framed I/O (host-side). Known limit: BENCH `@TR1` frame is fixed 512 bytes (`src/proto.rs`), so `test_autonomous` can emit `FRAME_TOO_LONG` under 4-core CPU starvation; idle and real gate are unaffected. Accepted by owner 2026-12-03. | `engine/replay_log.py` preserves trailing data, waits through last prompt; `engine/test_wait_prompt_race.py` 20 cycles ALL_PASS. |
| Recovery / fault isolation | Controlled failure and recovery tests; no full kernel collapse | **VERIFIED** | `readfail/sensfail`, bad JIT containment, ud2->warm reboot->[RECOVERY]/system OK. `engine/test_fault_recovery.py`. 33-suite 2/2 ALL_PASS on `fcf658c0...`. |

## Evidence Scorecard (rolling)

| Milestone | Implemented | Tested | Passed | Failed | Hardware | Unverified |
|---|---|---:|---:|---:|---|---|
| Ear Layer 1 (wake/PTT) | yes | yes | yes | 0 | QEMU | Real acoustic false-wake rate |
| Ear Layer 2 (voiceprint) | yes | yes | yes (synthetic) | 0 | QEMU | Real FAR/FRR, real owner/non-owner recordings |
| LLM decoupling | yes | yes | yes | 0 | QEMU | Long-running disconnect/reconnect stress |
| Native audio (PIT) | yes | yes | yes | 0 | QEMU wav | Real hardware PC speaker; duration calibration |
| Homeostasis | yes | yes | yes | 0 | QEMU | Real sensor-driven drives; bridge-connected drive adaptation |
| Fault isolation | yes | yes | yes | 0 | QEMU | Real hardware faults; power-loss storage corruption |
| Physical boot | no | no | no | — | none | all |

## Notes / Risks

- **PC speaker != general audio.** PIT channel 2 square wave only. Do not claim PCM/HDA/codec support.
- **Voiceprint calibration.** `tools/voiceprint.py` threshold is uncalibrated for real speakers; do not claim real identity security from synthetic gate.
- **Image seal integrity incident (2026-12-02):** during audio work, `target/temple-rust.img` was overwritten and the exact sealed `e8dbb57b…` image could not be restored (no backup; rebuild non-reproducible). The in-flight 30-suite gate may have mixed images; its result must be treated as **UNVERIFIED**. Recovery: rebuild, re-gate cleanly, seal new hash.
- **Physical hardware** requires documented board, boot media, serial capture, and per-gate receipts.
