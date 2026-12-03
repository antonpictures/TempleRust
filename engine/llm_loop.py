"""Milestone 4: gated, local-LLM HolyRust candidate loop.

The LLM may propose, self-repair, stage, benchmark, accept, or reject. It can
NEVER promote or revert: every client is wrapped in NoPromotionClient, and
promotion remains an explicit human decision. All attempts are written to a
hash-chained ledger separate from the frozen Milestone 1-3 receipts.
"""
import hashlib
import json
import os
import time
import urllib.error
import urllib.request

from . import autonomous as au
from . import experiment as exp
from . import heldout as ho
from . import protocol as proto
from . import self_model as sm

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
IMAGE = os.path.join(ROOT, "target", "temple-rust.img")
LEDGER = os.path.join(ROOT, "data", "llm-receipt.jsonl")
FROZEN_LEDGER = os.path.join(ROOT, "data", "llm-receipt-m4.jsonl")

OLLAMA_BASE = os.environ.get("TEMPLE_LLM_BASE_URL", os.environ.get("OLLAMA_BASE", "http://localhost:11434"))
OLLAMA_URL = os.environ.get("TEMPLE_LLM_URL", os.environ.get("OLLAMA_URL", OLLAMA_BASE.rstrip("/") + "/v1/chat/completions"))
DEFAULT_MODEL = "eriktonon/nemotron-nano-uncensored:latest"
MODEL = os.environ.get("TEMPLE_LLM_MODEL", DEFAULT_MODEL)
LLM_TIMEOUT = int(os.environ.get("OLLAMA_TIMEOUT", "90"))
MAX_ATTEMPTS = 5
REQUIRED_RUNS = 11
INPUTS = [0, 1, 2, 3]

# Real Milestone 5 Varoom 3D road shader baseline (zero fake busy-wait loops) + reference optimizations.
VAROOM_V0_SOURCE = (
    "host(4,0,0,0);s=0;y=240;while(y<640){x=40;while(x<600){"
    "w=y/4-20;m=320+host(5,arg*29+y/3,0,0)/4;"
    "l=m-w;r=m+w;c=2;"
    "if(x>=l-16){if(x<r+16){c=4+((y/16+arg)&1)*10;if(x>=l){if(x<r){c=8;}}}}"
    "host(0,x,y,c);s=s+c;x=x+1;}y=y+4;}s"
)

VAROOM_HOIST_SOURCE = (
    "host(4,0,0,0);s=0;y=240;while(y<640){"
    "w=y/4-20;m=320+host(5,arg*29+y/3,0,0)/4;"
    "l=m-w;r=m+w;a=l-16;b=r+16;k=4+((y/16+arg)&1)*10;"
    "x=40;while(x<600){c=2;"
    "if(x>=a){if(x<b){c=k;if(x>=l){if(x<r){c=8;}}}}"
    "host(0,x,y,c);s=s+c;x=x+1;}y=y+4;}s"
)

VAROOM_SPANS_SOURCE = (
    "host(4,0,0,0);s=0;y=240;while(y<640){"
    "w=y/4-20;m=320+host(5,arg*29+y/3,0,0)/4;"
    "l=m-w;r=m+w;a=l-16;b=r+16;k=4+((y/16+arg)&1)*10;"
    "host(3,40,y,a,2);host(3,a,y,l,k);host(3,l,y,r,8);host(3,r,y,b,k);host(3,b,y,600,2);"
    "s=s+(a-40)*2+32*k+(r-l)*8+(600-b)*2;y=y+4;}s"
)

SYSTEM_PROMPT = """You are a Ring-0 HolyRust code generator connected by COM1 to a
toy Rust kernel. Reply with ONLY raw HolyRust source code: no markdown, no
explanation, no shell command prefix, no `save`/`patch`/`jit` wrapper.

HolyRust grammar (EXACT, derived from src/jit.rs -- do not use any external
"LANG_SPEC.md" grammar; that is a different project):
  Program ::= Stmt*
  Stmt    ::= "if" "(" Expr ")" Block [ "else" Block ]
            | "while" "(" Expr ")" Block
            | "return" Expr
            | VAR "=" Expr | Expr
  Block   ::= "{" Stmt* "}" | Stmt
  Expr    ::= Cmp
  Cmp     ::= Add ( ("=="|"!="|"<="|">="|"<"|">") Add )*
  Add     ::= Mul ( ("+"|"-") Mul )*
  Mul     ::= Unary ( ("*"|"/"|"%"|"&"|"|"|"^") Unary )*
  Unary   ::= "-" Unary | Primary
  Primary ::= "(" Expr ")" | INT | "arg" | "host" "(" [Expr ("," Expr)*] ")" | VAR
  VAR     ::= one lowercase letter a..z (26 variables; no multi-letter names)
  INT     ::= decimal digits only (no hex, no floats, no strings)
Whitespace and ';' are skipped everywhere. Integers only, NO floats.
The last bare Expr (or `return`) supplies the 64-bit return value; otherwise 0.

host calls (all return integers, 1..5 arguments: id, a0, a1, a2, [a3=0]):
  host(0,x,y,color)      plot single pixel (x<632, y<712, color 0..15)
  host(3,x0,y,x1,color)  draw horizontal span x in [x0, x1) at row y when x0 < x1
  host(4,0,0,0)          clear the left canvas
  host(5,angle,0,0)      sin_q8 ; host(6,angle,0,0) cos_q8 (angle 0..255)
  host(7,0,0,0)          tick counter
  host(8,idx,0,0)        read scratch[idx] (idx masked 0..7)
  host(9,idx,val,0)      WRITE scratch[idx] -- the verifier detects state mutation
                         and will REJECT any candidate that writes scratch.

Rules:
  - Source must be <= 512 ASCII bytes (compiled machine code <= 2048 bytes) and contain no string literals.
  - Keep framebuffer output and the final return value IDENTICAL to the baseline across all `arg` inputs.
  - Real optimizations include hoisting loop-invariant expressions out of inner pixel loops into outer scanline loops, or replacing contiguous pixel loops with `host(3,x0,y,x1,color)` spans while keeping the exact same pixel sum.
  - Output exactly one raw HolyRust program, nothing else."""


class OllamaClient:
    """Pluggable OpenAI-compatible chat client (defaults to local Ollama; zero cloud required).

    Supports local Ollama out of the box, or any OpenAI-compatible endpoint via
    TEMPLE_LLM_BASE_URL / TEMPLE_LLM_URL / TEMPLE_LLM_MODEL / TEMPLE_LLM_API_KEY.
    Any API key is kept strictly in memory for the HTTP Authorization header and
    is NEVER written to receipts, logs, or files.
    """

    def __init__(self, model: str = None, base_url: str = None, timeout: int = None,
                 api_key: str = None, url: str = None):
        self.model = model or MODEL
        self.base_url = (base_url or OLLAMA_BASE).rstrip("/")
        if url is not None:
            self.url = url
        elif base_url is not None:
            self.url = self.base_url + "/v1/chat/completions"
        else:
            self.url = OLLAMA_URL
        self.timeout = timeout or LLM_TIMEOUT
        raw_key = api_key if api_key is not None else os.environ.get("TEMPLE_LLM_API_KEY", "")
        self._api_key = raw_key.strip()
        is_local = ("localhost" in self.url or "127.0.0.1" in self.url) and not self._api_key
        self.endpoint_kind = "local_ollama" if is_local else "openai_compatible"
        self.api_key_redacted = bool(self._api_key)

    def __repr__(self) -> str:
        return f"LLMClient(model={self.model!r}, endpoint_kind={self.endpoint_kind!r}, key_redacted={self.api_key_redacted})"

    def ask(self, goal: str, feedback: str) -> str:
        user = f"Goal: {goal}\n\nVerifier feedback on previous attempt:\n{feedback}"
        payload = {
            "model": self.model,
            "temperature": 0.2,
            "messages": [
                {"role": "system", "content": SYSTEM_PROMPT},
                {"role": "user", "content": user},
            ],
        }
        headers = {"Content-Type": "application/json"}
        if self._api_key:
            headers["Authorization"] = f"Bearer {self._api_key}"
        req = urllib.request.Request(
            self.url,
            data=json.dumps(payload).encode("utf-8"),
            headers=headers,
        )
        try:
            with urllib.request.urlopen(req, timeout=self.timeout) as resp:
                data = json.loads(resp.read().decode("utf-8"))
        except urllib.error.HTTPError as e:
            body = e.read().decode("utf-8", errors="replace")[:200]
            raise RuntimeError(f"LLM HTTP {e.code} {e.reason}: {body}") from e
        except Exception as e:
            raise RuntimeError(f"LLM unavailable: {e}") from e
        content = data.get("choices", [{}])[0].get("message", {}).get("content", "")
        if not content or not content.strip():
            raise RuntimeError("LLM returned an empty response")
        return content.strip()


LLMClient = OllamaClient


def extract_source(raw: str) -> str:
    """Strip markdown fences and explanation; return the candidate program."""
    s = raw.strip()
    if s.startswith("```"):
        parts = [line for line in s.splitlines() if not line.strip().startswith("```")]
        s = "\n".join(parts).strip()
    lines = [line.strip().strip("`").strip() for line in s.splitlines()]
    lines = [line for line in lines if line]
    if not lines:
        return ""
    # Prefer a line that actually looks like HolyRust over prose.
    for line in lines:
        if "host(" in line or "while(" in line or ";" in line:
            return line
    return lines[0]


def validate_source(src: str) -> list:
    """Cheap static gate before we spend QEMU cycles on a proposal."""
    errors = []
    if not src:
        return ["empty_source"]
    try:
        src.encode("ascii")
    except UnicodeEncodeError:
        errors.append("non_ascii")
    if len(src) > 512:
        errors.append("too_long_over_512")
    if '"' in src or "'" in src or "`" in src:
        errors.append("string_literals_unsupported")
    for op, cl in (("(", ")"), ("{", "}")):
        if src.count(op) != src.count(cl):
            errors.append(f"unbalanced_{op}{cl}")
    lowered = src.lower()
    for bad in ("save ", "patch ", "jit ", "promote", "revert", "reset_scratch", "@th1", "@tr1"):
        if bad in lowered:
            errors.append("shell_or_protocol_command_not_source")
    return errors


def _compact_experiment(receipt: dict) -> dict:
    """Keep the ledger readable: summary only, full samples stay in memory."""
    d = receipt["decision"]
    return {
        "result": d["result"],
        "reasons": d["reasons"],
        "improvement_fraction": d["improvement_fraction"],
        "pixel_match": receipt["functional_equivalence"]["match"],
        "return_match": receipt["functional_equivalence"]["return_match"],
        "repeat_match": receipt["repeat_consistency"]["match"],
        "state_match": receipt["state_integrity"]["match"],
        "experiment_id": receipt["experiment_id"],
    }


def run_loop(client, baseline: dict, goal: str, llm, max_attempts: int = MAX_ATTEMPTS,
             runs: int = REQUIRED_RUNS, inputs: list = None,
             ledger_path: str = None, model: str = None) -> dict:
    """Run one bounded propose/verify cycle. Returns a run summary dict."""
    inputs = list(inputs) if inputs is not None else list(INPUTS)
    ledger_path = ledger_path or LEDGER
    if max_attempts < 1:
        raise ValueError("max_attempts must be >= 1")

    # The runner itself can never promote or revert.
    guard = au.NoPromotionClient(client)
    try:
        guard.send(guard.seq_counter(), "promote", "probe")
        raise RuntimeError("NoPromotionClient failed to block promote")
    except PermissionError:
        pass
    try:
        guard.send(guard.seq_counter(), "revert", "probe probe")
        raise RuntimeError("NoPromotionClient failed to block revert")
    except PermissionError:
        pass

    anchors = au.load_release_anchors()
    image_before = au.sha256_file(IMAGE)
    run_id = f"m4-{time.time_ns()}"
    model_name = model or getattr(llm, "model", "scripted-fake")
    endpoint_kind = getattr(llm, "endpoint_kind", "scripted_fake")
    api_key_redacted = bool(getattr(llm, "api_key_redacted", False))
    feedback = "First attempt. No prior feedback."
    attempts = []
    status = "exhausted"
    accepted = None

    for attempt in range(1, max_attempts + 1):
        attempt_receipt = {
            "kind": "llm_attempt",
            "schema_version": "templerust.llm_attempt/v1",
            "run_id": run_id,
            "attempt": attempt,
            "max_attempts": max_attempts,
            "model": model_name,
            "endpoint_kind": endpoint_kind,
            "api_key_redacted": api_key_redacted,
            "goal": goal,
            "feedback": feedback,
            "release_anchor": anchors,
            "status": "pending",
        }
        try:
            ho.assert_no_leak([goal, feedback])
            if callable(llm):
                raw = llm(goal, feedback)
            elif hasattr(llm, "ask"):
                raw = llm.ask(goal, feedback)
            else:
                raise TypeError("llm must be callable or expose .ask(goal, feedback)")
        except Exception as e:
            attempt_receipt["status"] = "llm_error"
            attempt_receipt["error"] = str(e)
            feedback = f"Local model failed: {e}. Return raw HolyRust source only."
            sm.append_event(ledger_path, attempt_receipt)
            attempts.append(attempt_receipt)
            continue

        src = extract_source(raw)
        errors = validate_source(src)
        attempt_receipt["raw_response"] = raw[:2048]
        attempt_receipt["source"] = src
        attempt_receipt["source_sha256"] = hashlib.sha256(src.encode("ascii", errors="replace")).hexdigest()
        attempt_receipt["static_validation"] = {"ok": not errors, "errors": errors}

        if errors:
            attempt_receipt["status"] = "static_invalid"
            attempt_receipt["promotion_boundary"] = {
                "promote_calls": 0,
                "blocked_promote_probes": guard.blocked_attempts,
                "promotion_authorized": False,
            }
            feedback = (
                "Static validation rejected your source: " + ", ".join(errors) +
                ". Reply with ONLY one raw HolyRust program (integers only, <=512 ASCII bytes)."
            )
            sm.append_event(ledger_path, attempt_receipt)
            attempts.append(attempt_receipt)
            continue

        proposal = au.propose(f"m4_c{attempt}", src, "local LLM candidate", goal)
        try:
            experiment_receipt = au.run_experiment(
                client, baseline, proposal, runs, inputs, ledger_path=ledger_path
            )
        except Exception as e:
            attempt_receipt["status"] = "harness_error"
            attempt_receipt["error"] = str(e)
            attempt_receipt["promotion_boundary"] = {
                "promote_calls": 0,
                "blocked_promote_probes": guard.blocked_attempts,
                "promotion_authorized": False,
            }
            feedback = f"Harness rejected your candidate: {e}. Return valid raw HolyRust source."
            sm.append_event(ledger_path, attempt_receipt)
            attempts.append(attempt_receipt)
            continue

        d = experiment_receipt["decision"]
        attempt_receipt["status"] = "accepted" if d["result"] == "accept" else "rejected"
        attempt_receipt["experiment"] = _compact_experiment(experiment_receipt)
        attempt_receipt["promotion_boundary"] = {
            "promote_calls": experiment_receipt["final_active_image"]["promote_calls"],
            "blocked_promote_probes": guard.blocked_attempts,
            "promotion_authorized": False,
            "promotion_requires_human": True,
        }
        sm.append_event(ledger_path, attempt_receipt)
        attempts.append(attempt_receipt)

        if d["result"] == "accept":
            status = "accepted"
            accepted = attempt_receipt
            break
        feedback = (
            f"Verifier rejected candidate {attempt}: reasons={d['reasons']}, "
            f"improvement={d['improvement_fraction']:.4f}. Keep framebuffer CRC and the "
            "return value identical across all inputs; do not write scratch."
        )

    image_after = au.sha256_file(IMAGE)
    final_state = guard.send(guard.seq_counter(), "state")
    final_fields = {} if final_state is None else proto.state_fields(final_state)
    summary = {
        "kind": "llm_run",
        "schema_version": "templerust.llm_run/v1",
        "run_id": run_id,
        "model": model_name,
        "endpoint_kind": endpoint_kind,
        "api_key_redacted": api_key_redacted,
        "goal": goal,
        "status": status,
        "attempts": len(attempts),
        "max_attempts": max_attempts,
        "accepted_attempt": accepted["attempt"] if accepted else None,
        "accepted_source_sha256": accepted["source_sha256"] if accepted else None,
        "promotion_boundary": {
            "promote_calls": 0,
            "blocked_promote_probes": guard.blocked_attempts,
            "promotion_authorized": False,
            "promotion_requires_human": True,
        },
        "active_slot": final_fields.get("active_name", "-"),
        "slot_generation": final_fields.get("slot_generation", "-"),
        "image_before": image_before,
        "image_after": image_after,
        "image_unchanged": image_before == image_after == au.RELEASE_IMAGE_SHA256,
        "release_anchor": anchors,
    }
    sm.append_event(ledger_path, summary)
    return {"status": status, "attempts": attempts, "summary": summary}
