# r21 / r22 — The Thalamic Sorter and the Ring-0 Micro-Thalamus

Status: **SPEC ONLY. No code, no gate change, no image rebuild.** Written while `r19d-full` runs.
Sequence: r19d → r19e → 9-trial presence test → r20 voice → **r21** → **r22**.

## Why a thalamus

Ring-0 (`src/reflex.rs`, `src/stigmergy.rs`, `src/rtc.rs`) is the spinal cord and circadian clock.
`Bonsai` is silent inner thought, `LFM3-Omni` is the sole voice. Between them there is no gate:
generative models are asked `IGNORE / SAY / THINK` and emit strings, which is why
`temple_bridge.rs` has a wall of regex rejections (`unknown_tag`, `too_many_tags`,
`unsupported_text`). Biologically and in 2025–26 robotics (CT-VAM, hierarchical active inference),
a **thalamic reticular gate** filters and sorts sensory streams before waking cortex.

Laya is a non-autoregressive decision encoder: no decoder, no generated text, nothing to parse,
typed answers with calibrated probabilities in one forward pass. Verified locally:
`ollama 0.40.19` is installed, so `/v1/systemone` is available today (Laya needs ≥ 0.40.0).

## The hard boundary: what fits where

| | Host (Mac, Metal/CPU) | Ring-0 (guest, no floats, no heap) |
|---|---|---|
| Model | Laya 322M multilingual (678 MB MLX) or 421M typed-decisions (846 MB MLX) | **No Laya weights.** 844 MB is 130× the 6.5 MB image and > the 256 MB gate RAM. |
| Output | calibrated `p ∈ [0,1]` | integer `p_permille ∈ 0..1000` only |
| Time | 10–40 ms per batched call | < 1 ms for the r22 distilled micro-thalamus |
| Comms | JSON to `/v1/systemone` | COM1: `sort <cell> <chem> <p_permille> ...` |

Ring-0 never sees strings or floats. Formula in `src/stigmergy.rs`:
`FIELD[ci][chem] = clamp_field(FIELD[ci][chem] + DEPOSIT * p_permille / 1000);`
Certainty becomes literal chemical concentration on the 16×12 grid.

## Checkpoints (do not use plain `laya:latest`)

- `laya:322m-multilingual-mlx-fp16` — 678 MB, 1K ctx (extendable to 8K), 2.2× faster;
  reads **English + Romanian**, which matters because Alexandru is `ro`, Carlton/George are `en`.
- `laya:421m-typed-decisions-mlx-fp16` — 846 MB, best on structured workflows (0.766 vs
  base 0.362 on typed-decisions, above the 0.735 teacher ceiling).
- Base `laya` is near chance on structured tasks. Use `typed-decisions` for structure and
  `multilingual` when Romanian is in the state.

## Question schema — four hard rules

1. **Never `noul`.** Issue #156: `false:`/`true:` labels dominate on the English checkpoint.
   Use a 2-option `choice` with neutral keys and the wording in `criteria`:
   `{"type":"choice","instructions":"Is this addressed to Temple?","criteria":{
   "A":"Yes, George is speaking to Temple","B":"No, TV, phone call or side conversation"}}`
2. **Never read `act_probability`.** Issue #185: AUROC ≈ 0.30. Gate on `confidence` (AUROC ≈ 0.77).
3. **Read the whole distribution, not just the argmax.** `abstain`/conformal set with >1 option
   means genuinely ambiguous → hold the current Ring-0 OWNER lock one more cycle, do not speak.
   `unbound` (settled far from every valley) → spike `STAT_CURIOSITY` and wake Bonsai.
4. **Keep ≤8 questions/call, ≤20 options/question**, state short. Options share a fixed token
   budget; 77 options collapse to 3–4 tokens each and accuracy dies.

## r21 — the 25 ms subconscious sorter

State assembled from Ring-0 truth (no inventions):
```json
{
  "rtc_local": "<rtc.rs hour:minute:second>",
  "phase": "MORNING|DAY|EVENING|NIGHT",
  "owner_lock": 0, "absent_sec": 0,
  "chem": {"owner": 840, "stranger": 0, "voice": 310, "spoof": 0, "friend": 0},
  "vitals": {"luma": 42, "motion": 18, "scars": 0},
  "heard": "<short transcript or empty>"
}
```
Questions in one pass: `addressed_to_temple` (A/B), `memory_sort`
(`DROP_NOISE|ETCH_EPISODE|CANDIDATE_SKILL|OWNER_FACT`), `brain_route`
(`STAY_REFLEX|SPEAK_OMNI|THINK_BONSAI|DEFER_TO_BATH`), `spoof_contradiction` (A/B),
`valence` (score), `curiosity` (score).

- `B` / `DROP_NOISE` / `STAY_REFLEX` → LFM3-Omni and Bonsai stay asleep. **This is the missing
  filter for Priority #2** (voice vs TV/other devices).
- `SPEAK_OMNI` → LFM3-Omni remains the **sole voice**. Bonsai never speaks.
- `THINK_BONSAI` → silent inner thought only; its output returns as `state` or a sorted memory,
  never directly to the mouth.
- Latency budget: p50 ≤ 40 ms, p95 ≤ 80 ms. On breach, skip the cycle and stay in reflex.
- Calibration: ≥100 labelled desk events; fit one temperature per (question type, option count);
  accept only with held-out ECE ≤ 0.10 and auto-route precision ≥ 0.95. Raw confidence is
  overconfident (ECE 0.31–0.46 before fitting).

### Gate discipline
- The 40-suite gate must stay hermetic: `TEMPLE_TEST_MODE=1` uses an offline fixture, never Ollama.
- New suite `test_laya_sort` is static + fixture-only: asserts no floats in the guest path,
  integer permille bounds, 2-option choice shape, no `noul`, no `act_probability`, and that
  `B`/`DROP_NOISE` suppresses both voices.
- One commit per verified feature, `40/40 ALL_PASS` before push. No image rebuild needed for r21
  unless a new Ring-0 `sort` command is added; if added, re-anchor ALL of: `verify.sh` `IMG_SHA`,
  `engine/autonomous.py` `RELEASE_IMAGE_SHA256`, both manifests, `REPRODUCE.md`, `RUST-MAP.md`.

## r22 — TLAY1, the myelinized micro-thalamus

Only after r21 has produced ≥ 1,000 labelled decisions from this desk:
- Clone `src/llama.rs` (`TLMA4`: `no_std`, i64 Q15, i16 weights, `rdtsc()`). Remove the causal
  mask (bidirectional, ModernBERT-like); replace next-token head with 8 `[MASK]` option markers.
- Quantize to 1.58-bit ternary `{-1,0,+1}`, 4 weights/byte → **< 512 KB**, no `imul`, pure
  add/sub. Target < 1 ms in Ring-0.
- Train during `SLEEP` (`absent_sec ≥ 600`) to match Laya's probability vectors on George's
  actual rhythms. Routine sorting moves into bare metal; host Laya is consulted only when
  Ring-0 entropy is high or agreement drops.
- Acceptance: agreement ≥ 95% on held-out desk traces; abstain on disagreement; must never
  promote a skill without Exorcist verification. Image rebuild + full re-anchor applies here.

## Non-negotiables

- `LFM3-Omni` stays the sole voice. Bonsai is silent inner thought only.
- No floats, no heap, no strings in the guest decision path.
- Do not let a probabilistic score bypass deterministic Exorcist verification.
- Do not start r21/r22 before the r19d/r19e pushes and the 9-trial presence numbers exist.
