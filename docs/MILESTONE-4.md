# Milestone 4 — Gated Local-LLM Candidate Loop

## Scope

Milestone 4 connects a **local Ollama** model to the Milestone 3 adversarial
harness. The model may propose, self-repair, stage, benchmark, accept, or reject
HolyRust candidates. It can **never** promote or revert: every runner client is
wrapped in `NoPromotionClient`, and both `promote` and `revert` probes are
verified to raise `PermissionError` before each run. Promotion remains an
explicit human decision.

No cloud API, no API key, no new kernel code. The kernel image is unchanged from
Milestone 3 (`a5f083dbf2dd809884d9367827b59517b105fc99510914a7beb73ef2697e4dab`).

## Guardrails (as mandated)

1. **Strict iteration cap:** `max_attempts = 5` by default (`loop.MAX_ATTEMPTS`).
   An always-invalid model stops after exactly 5 attempts with status
   `exhausted`; it never loops indefinitely.
2. **Separate receipt file:** mutable ledger `data/llm-receipt.jsonl` is
   gitignored; the frozen copy is `data/llm-receipt-m4.jsonl`. All Milestone 1–3
   receipts, tags, images, and manifests remain untouched — the gate asserts
   their SHA-256 hashes before and after.
3. **Release anchors:** every attempt calls `autonomous.load_release_anchors()`,
   which re-verifies all 42 anchored files and the M3 image hash.

## Actual TempleRust HolyRust EBNF (derived from `src/jit.rs`)

This is the **only** grammar accepted by the kernel. Do not substitute an
external `docs/LANG_SPEC.md` / `src/hr_parser` grammar from another project that
also uses the name "HolyRust" — it has types, classes, `switch`, `#exe`, and
ownership pragmas that this compiler does not implement.

```ebnf
Program ::= Stmt*
Stmt    ::= "if" "(" Expr ")" Block [ "else" Block ]
          | "while" "(" Expr ")" Block
          | "return" Expr
          | VAR "=" Expr
          | Expr
Block   ::= "{" Stmt* "}" | Stmt
Expr    ::= Cmp
Cmp     ::= Add ( ("==" | "!=" | "<=" | ">=" | "<" | ">") Add )*
Add     ::= Mul ( ("+" | "-") Mul )*
Mul     ::= Unary ( ("*" | "/" | "%" | "&" | "|" | "^") Unary )*
Unary   ::= "-" Unary | Primary
Primary ::= "(" Expr ")" | INT | "arg" | "host" "(" [ Expr ("," Expr)* ] ")" | VAR
VAR     ::= [a-z]        (* 26 single-letter variables; no multi-letter names *)
INT     ::= [0-9]+       (* decimal only; saturating i64; no hex, floats, strings *)
```

Whitespace and `;` are skipped by `skip_ws()`. `host()` takes 1–4 arguments and
an id in `0..=9` (out-of-range or negative ids return `0` without dereferencing).
The last bare expression, or `return`, supplies the 64-bit return value; if the
last statement was not an expression, the compiler emits `xor rax,rax` → `0`.
The source is capped at 512 ASCII bytes by staging, and compiled code at 1,024
bytes per JIT slot.

## Pipeline

```
goal + verifier feedback
        -> OllamaClient.ask()  (local HTTP, model eriktonon/nemotron-nano-uncensored:latest)
        -> extract_source()    (strip markdown fences / prose)
        -> validate_source()   (ASCII, <=512B, balanced (){}, no strings, no shell commands)
        -> autonomous.run_experiment()  (4 inputs x 11 reps, pixels + ret + repeat + SHA-256 state)
        -> hash-chained llm_attempt receipt
        -> accept (stop) or feedback into next bounded attempt
```

`src/bin/llm_bridge.rs`'s system prompt was updated with `host(8,...)`/`host(9,...)`
scratch semantics and an explicit "promotion is never automatic" note, so the
existing interactive bridge and the new loop give the model consistent rules.

## Falsifiable gate (`python3 -m engine.test_llm_loop`)

The model is replaced by a deterministic scripted fake so the gate is
reproducible:

| Attempt | Response | Expected outcome |
|---:|---|---|
| 1 | Markdown-wrapped `save wave ...` shell command | `static_invalid` — no QEMU cycles spent |
| 2 | Constant-color cheat, returns `0` | `rejected` with `functional_equivalence_failed` |
| 3 | Removes only the 1.5M no-op loop, preserves pixels and `s` | `accepted`, `all_policy_checks_passed` |

A second run with an always-invalid fake proves the 5-attempt cap. The gate also
checks the ledger hash chain, zero promotion calls, unchanged active slot and
image, and that all frozen Milestone 1–3 receipts are byte-identical.

```
LLM_LOOP_MILESTONE4: ALL_PASS   (14/14 gates)
```

## Live smoke test (real local model, not a gate)

`tools/run_llm_loop.py` runs the same loop against headless QEMU and the real
Ollama model. Verified live with
`eriktonon/nemotron-nano-uncensored:latest`:

- The model emitted raw HolyRust, removed only the redundant no-op loop, kept
  `s=0` / `s=s+c` / `return s`, and was **accepted on attempt 1** with
  `all_policy_checks_passed` (~52% measured cycle reduction).
- Every attempt left `active_name=cube`, `slot_generation=0`, and the M3 image
  hash unchanged; the live ledger validated with `chain_ok=True`.

Live model output is nondeterministic, so it is a demonstration, not a gate.

## Limitations

- Local model quality varies; the harness rejects bad candidates but cannot
  make the model generate good ones. The deterministic fake, not the live model,
  is the reproducible evidence.
- `RDTSC` under QEMU remains an execution receipt, not a portable benchmark.
- The prompt/parser is HolyRust-specific; creative but valid programs outside
  the documented grammar are statically rejected.
- The loop is scoped to a single baseline/goal per run. Multi-goal campaigns and
  multi-frame `BENCH` streaming remain separate future tasks.
