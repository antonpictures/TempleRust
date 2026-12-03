## 2026-12-03T04:xxZ Phase 0 - audio re-anchor
- Status: audio=TESTED (12/12 AUDIO_PIT ALL_PASS, image 7d98a006074f798452a3f78c8dc1a2103b9423ce6a18fbd9717d72b5b5f2400d, wav peak 24575 nz 51886). verify.sh updated to 31 suites, IMG_SHA updated, manifests re-anchored (standalone 141, release 132). Clean 2/2 gate launched.
- Evidence: /tmp/vovernight-audio.log (if saved), this terminal run; 2/2 logs /tmp/vovernight-1.log /tmp/vovernight-2.log pending.
- Blocker/risk: old sealed e8dbb57b image unrecoverable; prior 30-suite mixed run discarded as UNVERIFIED. Do not claim VERIFIED until 2/2 clean ALL_PASS.
- Next: confirm 2/2 ALL_PASS, then Phase 1 decoupling VERIFIED, then Phase 2 homeostasis.

## 2026-12-03T04:~ Phase 2 prep (while gate running)
- Status: homeostasis=IMPLEMENTED(source), TEST_WRITTEN, NOT_TESTED. `src/homeostasis.rs` + wired in `src/main.rs`,`src/shell.rs` (drives/drive feed/reassure/explore/poke/tick/reset, low_energy blocks evolve). `engine/test_homeostasis.py` written, py_compile OK. Kernel bin compiles. Not run against current image (audio image lacks homeostasis); do NOT rebuild image until clean 2/2 gate finishes.
- Evidence: cargo build --target x86_64-unknown-none --bin temple-rust (Finished 1.20s); python3 -m py_compile engine/test_homeostasis.py OK.
- Next: after 2/2 ALL_PASS seals audio image, include homeostasis in next re-anchor, run test_homeostasis, add to verify.sh, re-gate.

## 2026-12-03T05:~ Phase 0 recovery
- Clean 2/2 gate (31 suites) FAILED in both passes due to manifest anchor mismatch after editing engine/autonomous.py RELEASE_IMAGE_SHA256. 19 suites reported FAIL in gate; individual reruns showed 15/19 passed, 4 failed with manifest mismatch. Root cause: autonomous.py edited after manifest re-anchor. Fixed by re-anchoring manifests (standalone 143, release 134, snapshot 52e47a0198e77a00/deca4a11ae640709). Reran 4: ALL_PASS. Relaunching clean 2/2 gate.
- Evidence: /tmp/vovernight-1.log /tmp/vovernight-2.log (discarded as process-error UNVERIFIED), /tmp/vovernight-r2-1.log /tmp/vovernight-r2-2.log pending.
- Lesson: any tracked file edit requires manifest re-anchor before gate.

## 2026-12-03 Phase 0+1 VERIFIED
- Status: Native Audio=VERIFIED, LLM Decoupling=VERIFIED. Clean 2/2 ./verify.sh (31 suites) ALL_PASS on image 7d98a006074f798452a3f78c8dc1a2103b9423ce6a18fbd9717d72b5b5f2400d. Logs: /tmp/vovernight-r2-1.log, /tmp/vovernight-r2-2.log (EXIT1=0 EXIT2=0).
- Manifests: STANDALONE 143 52e47a0198e77a00, RELEASE 134 deca4a11ae640709.
- Next: Phase 2 Homeostasis re-anchor (source already implemented, kernel compiles, test py_compile OK). Build image, run engine.test_homeostasis, add to verify.sh, re-anchor manifests, clean 2/2 gate.

## 2026-12-03 Phase 2 Homeostasis re-anchor
- Status: Homeostasis=IMPLEMENTED,TESTED (engine.test_homeostasis ALL_PASS, 19/19 receipts) on image 29b77b2b02e828d506163c3464902efc6e55cd59dd3d8a4262a6c1920af650c4. verify.sh updated to 32 suites; manifests re-anchored (standalone 143 f3564ab57a36a803, release 134 491a3e1994cfc731). Clean 2/2 gate launched.
- Evidence: /tmp/vovernight-r3-1.log /tmp/vovernight-r3-2.log pending.
- Next: if 2/2 ALL_PASS, mark Homeostasis VERIFIED. Then Phase 3 controlled fault recovery gate.
- r3 gate aborted immediately: docs/MILESTONE-7.md hash mismatch (edited after manifest anchor). Manifests re-anchored (48c735d174d6863f/47d6f0434feee7c2). Relaunching r3b.

## 2026-12-03 Phase 2 VERIFIED
- Status: Homeostasis=VERIFIED. 32-suite 2/2 ./verify.sh ALL_PASS on image 29b77b2b02e828d506163c3464902efc6e55cd59dd3d8a4262a6c1920af650c4. Logs: /tmp/vovernight-r3b-1.log, /tmp/vovernight-r3b-2.log (EXIT1=0 EXIT2=0). Manifests: standalone 143 48c735d174d6863f, release 134 47d6f0434feee7c2.
- Next: Phase 3 controlled fault recovery gate (bad JIT input, sensory timeout, storage read failure; deterministic containment/recovery receipts).

## 2026-12-03 Phase 3 Fault recovery re-anchor
- Status: Fault recovery=IMPLEMENTED,TESTED (engine.test_fault_recovery ALL_PASS) on image fcf658c062f18071a978560efbbd94ade9d039d17c874f8712fd9d868e91d4f9. Added readfail/sensfail shell commands, test gate. verify.sh 33 suites; manifests re-anchored below. Clean 2/2 gate launching.
- Evidence: /tmp/vovernight-r4-1.log /tmp/vovernight-r4-2.log pending.
- Next: if 2/2 ALL_PASS, mark VERIFIED. Then Phase 4 PS/2 mouse + GetMsg (if time) or report.

## 2026-12-03 Phase 3 VERIFIED
- Status: Fault recovery=VERIFIED. 33-suite 2/2 ./verify.sh ALL_PASS on image fcf658c062f18071a978560efbbd94ade9d039d17c874f8712fd9d868e91d4f9. Logs: /tmp/vovernight-r4-1.log, /tmp/vovernight-r4-2.log (EXIT1=0 EXIT2=0).
- Manifests: STANDALONE 144 66dd3ecac0573e31, RELEASE 135 f8aa30b8b584d1af (pre-M7-edit hashes; re-anchored below).
- Next: Phase 4 PS/2 mouse + GetMsg queue + DolDoc LK clicks. Inspect src/keyboard.rs, src/idt.rs, src/shell.rs input path; add aux-port init, 3-byte packet decode, cursor render, MSG queue. Gate via QEMU monitor mouse_move/input-send-event receipts.

## 2026-12-03 Phase 4 Mouse (partial)
- Status: PS/2 mouse polling=IMPLEMENTED,TESTED (engine.test_mouse ALL_PASS, 9/9) on image 14c84a43968accd0cb5d3d12b34c60e714fc212d9e1e42f277100f2fb7fc983e. Aux init, 3-byte packet decode, [MOUSE] dx/dy/buttons/x/y receipts, mousepos command. GetMsg queue and DolDoc LK clicks still PLANNED. verify.sh 34 suites; manifests re-anchored below. Clean 2/2 gate launching.
- Evidence: /tmp/vovernight-r5-1.log /tmp/vovernight-r5-2.log pending.
- Next: if 2/2 ALL_PASS, mark mouse polling VERIFIED. Continue with GetMsg queue / 3D / HolyC as time allows.

## 2026-12-03 Phase 4 (partial) VERIFIED
- Status: PS/2 mouse polling=VERIFIED. 34-suite 2/2 ./verify.sh ALL_PASS on image 14c84a43968accd0cb5d3d12b34c60e714fc212d9e1e42f277100f2fb7fc983e. Logs: /tmp/vovernight-r5-1.log /tmp/vovernight-r5-2.log (EXIT1=0 EXIT2=0). Manifests pre-edit: standalone 146 ece6e1cd5bc3c90d, release 137 3ca15e1eb332d221; re-anchored below.
- Still PLANNED in Phase 4: GetMsg/ScanMsg queue, DolDoc LK click handling.
- Next: GetMsg message queue (MSG_KEY_DOWN, MSG_MS_MOVE, MSG_MS_L_DOWN) or Phase 5 3D projection, as time allows.

## 2026-12-03 Phase 4 Msg queue
- Status: Msg queue=IMPLEMENTED,TESTED (engine.test_msg ALL_PASS, 8/8) on image a5038dba5372b467e787aa640aed8d66cda7d53c0b491e073891fe3b03151bfd. MSG_KEY_DOWN/MS_MOVE/MS_L_DOWN/MS_L_UP, msgclear/msglen/msgscan commands. Added COM1 key path push fix. verify.sh 35 suites; manifests re-anchored below. Clean 2/2 gate launching.
- Evidence: /tmp/vovernight-r6-1.log /tmp/vovernight-r6-2.log pending.
- Next: if 2/2 ALL_PASS, mark msg queue VERIFIED (partial). Full blocking GetMsg/ScanMsg and DolDoc LK clicks remain PLANNED.
- r6: pass1 ALL_PASS, pass2 FAIL test_varoom_m5 only; standalone rerun ALL_PASS (known timing flake). Relaunching clean 2/2 as r6b.

## 2026-12-03 Phase 4 Msg queue VERIFIED (partial)
- Status: Msg queue=VERIFIED. 35-suite 2/2 ./verify.sh ALL_PASS on image a5038dba5372b467e787aa640aed8d66cda7d53c0b491e073891fe3b03151bfd. Logs: /tmp/vovernight-r6b-1.log /tmp/vovernight-r6b-2.log (EXIT1=0 EXIT2=0). r6 pass2 had known test_varoom_m5 timing flake; standalone rerun ALL_PASS; r6b clean 2/2.
- Manifests pre-edit: standalone 148 f663b50ddad88f74, release 139 3b5b34f33737ea20; re-anchored below.
- Still PLANNED: blocking GetMsg/ScanMsg semantics, DolDoc LK clicks, Phase 5+.

## 2026-12-03 msgget VERIFIED
- Status: msgget/msgpop=IMPLEMENTED,TESTED. Image ecb82bbb4ba108d0916d5cd5c182e0a2d6b8e8fc2ae5c64d591b6a304a907882. 35-suite ./verify.sh 2/2 ALL_PASS (/tmp/vovernight-r6c-1.log EXIT=0, /tmp/vovernight-r6c-2.log EXIT=0). Replaces a5038dba as current sealed image.
- Next: Phase 4 remainder (blocking GetMsg/ScanMsg semantics, DolDoc LK clicks) or Phase 5 3D projection.

## 2026-12-03 Phase 5 GR3D slice
- Status: GR3D wireframe=IMPLEMENTED,TESTED (engine.test_gr3d ALL_PASS, 8/8) on image 26f8ad3a142e40dd5c5b3ece2f2e2750588b89ad2710025452a7862b4efaa3a5. Deterministic cube projection, CRC 0xb0508124. verify.sh 36 suites; manifests re-anchored below. Clean 2/2 gate launching.
- Evidence: /tmp/vovernight-r7-1.log /tmp/vovernight-r7-2.log pending.
- Next: if 2/2 ALL_PASS, mark partial. Then more 3D (Mat4x4 pipeline/GrLine3/mesh/z-buffer) or HolyC/trig.

## 2026-12-03 Phase 5 GR3D VERIFIED (partial)
- Status: GR3D wireframe=VERIFIED (partial). 36-suite 2/2 ./verify.sh ALL_PASS on image 26f8ad3a142e40dd5c5b3ece2f2e2750588b89ad2710025452a7862b4efaa3a5. Logs: /tmp/vovernight-r7-1.log /tmp/vovernight-r7-2.log (EXIT1=0 EXIT2=0).
- Manifests pre-edit: standalone 149 d0c0482b71c07ab7, release 140 da561a8189527fc5; re-anchored below.
- Still PLANNED: full Mat4x4 pipeline, GrLine3, mesh fill, z-buffer, remaining CSprite elements, integer trig.

## 2026-12-03 Phase 5 Trig Q24 slice
- Status: Trig Q24=IMPLEMENTED,TESTED (engine.test_trig ALL_PASS, 11/11) on image 90289d522291b20a391a47c0c6b599cc995607ea75632bffd815922f5a92d7f7. Deterministic sin/cos receipts for 0,pi/6,pi/4,pi/3,pi/2, CRC 0xaceab7a9. verify.sh 37 suites; manifests re-anchored below. Clean 2/2 gate launching.
- Evidence: /tmp/vovernight-r8-1.log /tmp/vovernight-r8-2.log pending.

## 2026-12-03 Phase 5 Trig Q24 VERIFIED (partial 3D)
- Status: Trig Q24 slice=VERIFIED (within partial 3D). 37-suite 2/2 ./verify.sh ALL_PASS on image 90289d522291b20a391a47c0c6b599cc995607ea75632bffd815922f5a92d7f7. Logs: /tmp/vovernight-r8f-1.log /tmp/vovernight-r8f-2.log (EXIT1=0 EXIT2=0). r8d/r8e were inconclusive/aborted/infra-red; fixes: verify.sh ALL_PASS detection uses tail-n1+printf+grep -Fq (no pipefail/SIGPIPE misclassification), temple_bridge retries Unix connect 30s on ConnectionRefused/NotFound.
- Manifests pre-edit: standalone 150 4260c8e0be93a11e, release 141 73554863e9199a25; re-anchored below.
- Next: Phase 4 remainder (blocking GetMsg/ScanMsg semantics, DolDoc LK clicks) before broader Phase 5; then robot.rs bench UART slice after gate green.

## 2026-12-03 Phase 4 ScanMsg/GetMsg semantics (partial)
- Status: scanmsg/getmsg mask+blocking shell commands=IMPLEMENTED,TESTED. engine.test_msg ALL_PASS (12 checks, includes scanmsg_l_down/empty, getmsg_move/timeout) on image 377e9831bd4871f5031bbf2caa6151dbdf313465ba262b1d3ff5cd04b61015f7. verify.sh IMG_SHA/autonomous anchor updated; manifests re-anchored below. 2/2 gate NOT RUN - NOT VERIFIED. Prior VERIFIED seal: 90289d52...
- Next: run clean 2/2 gate for 377e9831. Then DolDoc LK click handling.

## 2026-12-03 Phase 4 ScanMsg/GetMsg REVERTED
- Status: scanmsg/getmsg kernel slice reverted. 377e9831bd4871f5031bbf2caa6151dbdf313465ba262b1d3ff5cd04b61015f7 failed 2/2 gate on test_dd_sprite_scrollback (scrolltest timeout through bridge; direct serial worked; 90289d52 passed). Bisection: shell.rs scanmsg/getmsg handlers caused regression; msg.rs pop_match alone ok. Reverted src/msg.rs, src/shell.rs, engine/test_msg.py extensions. New candidate 4c1f51aea904f31404683287850f85569b295026244db0bff0f93db82213746f.
- Bridge/verify fixes kept (drain_socket 3000ms first-read+holy> break, verify.sh pipefail-safe ALL_PASS). Manifests re-anchored below. Gate pending.
- Next: clean 2/2 on 4c1f51ae, then redo ScanMsg/GetMsg with regression investigation; then DolDoc LK clicks.

## 2026-12-03 r9b VERIFIED (rollback seal)
- Status: 37-suite 2/2 ./verify.sh ALL_PASS on image 4c1f51aea904f31404683287850f85569b295026244db0bff0f93db82213746f. Logs: /tmp/vovernight-r9b-1.log /tmp/vovernight-r9b-2.log (EXIT1=0 EXIT2=0).
- This seal includes bridge/verify fixes (Unix connect retry, drain_socket 3000ms first-read+holy> break, verify.sh pipefail-safe ALL_PASS) and excludes the regressed scanmsg/getmsg shell handlers. Scanmsg/GetMsg remains IMPLEMENTED/TESTED in prior attempt but REVERTED pending root-cause fix.
- Manifests pre-edit: standalone 150 ee588feb0f3f6e6e, release 141 86b1ceac85eb29c1; re-anchored below.

## 2026-12-03 Phase 4 ScanMsg/GetMsg re-land (outlined)
- Status: scanmsg/getmsg=IMPLEMENTED,TESTED. Root cause of 377e9831 dd scrollback regression: getmsg handler locals bloated exec() stack frame in no_std; fix: `#[inline(never)] do_getmsg_cmd()`. engine.test_msg ALL_PASS (12 checks). dd_sprite_scrollback standalone PASS. Image 73837df8c344c40c36d0bf194626eaf600f49b23ceeea1c9de3d7136a7f5c9ee. Manifests re-anchored below. 2/2 gate launching.

## 2026-12-03 Phase 4 ScanMsg/GetMsg VERIFIED
- Status: scanmsg/getmsg=VERIFIED. 37-suite 2/2 ./verify.sh ALL_PASS on image 73837df8c344c40c36d0bf194626eaf600f49b23ceeea1c9de3d7136a7f5c9ee. Logs: /tmp/vovernight-r10-1.log /tmp/vovernight-r10-2.log (EXIT1=0 EXIT2=0).
- Root cause of prior 377e9831 regression: getmsg handler bloated exec() stack frame; fixed with #[inline(never)] do_getmsg_cmd().
- Manifests pre-edit: standalone 150 93cf9320c604ca36, release 141 6e7a8a4c37cc2108; re-anchored below.
- Next: DolDoc LK click handling (Phase 4 remainder), then Phase 5.

## 2026-12-03 Phase 4 DolDoc LK clicks
- Status: DolDoc LK hitbox/click dispatch=IMPLEMENTED,TESTED. engine.test_doldoc_lk ALL_PASS (8 checks) on image 54f489f96006744cbda376fbdf27bb0b2bba9cbc37098652f9ce974b17ad9ab1. src/doldoc.rs LK hitboxes, shell doldoclk/lkclick commands. verify.sh 38 suites; manifests re-anchored below. 2/2 gate launching.

## 2026-12-03 Phase 4 DolDoc LK VERIFIED
- Status: DolDoc LK hitbox/click dispatch=VERIFIED. 38-suite 2/2 ./verify.sh ALL_PASS on image 54f489f96006744cbda376fbdf27bb0b2bba9cbc37098652f9ce974b17ad9ab1. Logs: /tmp/vovernight-r11-1.log /tmp/vovernight-r11-2.log (EXIT1=0 EXIT2=0). Manifests pre-edit: standalone 151 92aa90c884186f11, release 142 5ee7945f2a5100db; re-anchored below.
- Phase 4 complete for current scope (mouse polling, msg queue, scanmsg/getmsg, DolDoc LK clicks). Next: testing phase T1 LLM<->baremetal (MutationLog.wait_prompt race, COM1 contract).

## 2026-12-03 T1 MutationLog.wait_prompt race
- Status: wait_prompt race=IMPLEMENTED,TESTED. engine/replay_log.py now seeds from client.buf, waits through the LAST prompt after idle, preserves non-whitespace trailing bytes, drops trailing prompt whitespace. engine.test_replay_log ALL_PASS, engine.test_auto_loop ALL_PASS, engine.test_wait_prompt_race ALL_PASS (20 rapid cycles, chain verifies, no invalid frames). Image unchanged 54f489f9...
- verify.sh 39 suites; manifests re-anchored below. 2/2 gate launching.
