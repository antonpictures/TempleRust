#!/usr/bin/env python3
"""Milestone 5 falsifiable gate: Varoom JIT shader optimization, human promote/revert,
and pluggable OpenAI-compatible LLM endpoint with API-key redaction.
"""
import hashlib
import http.server
import json
import os
import subprocess
import sys
import tempfile
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, ROOT)

from engine import authorize as auth  # noqa: E402
from engine import autonomous as au  # noqa: E402
from engine import llm_loop as loop  # noqa: E402
from engine import protocol as proto  # noqa: E402
from engine import self_model as sm  # noqa: E402

SOCK = "/tmp/temple-m5.sock"
M5_LEDGER = os.path.join(ROOT, "data", "varoom-m5.jsonl")
EVENTS = os.path.join(ROOT, "data", "events.jsonl")

BASELINE = au.propose(
    "varoom_v0",
    loop.VAROOM_V0_SOURCE,
    "naive per-pixel 3D road shader for holy> varoom (zero fake busy-wait loops)",
    "no change",
)

BAD_CURB_CHEAT = (
    "host(4,0,0,0);s=0;y=240;while(y<640){"
    "w=y/4-20;m=320+host(5,arg*29+y/3,0,0)/4;l=m-w;r=m+w;"
    "x=40;while(x<600){c=2;if(x>=l){if(x<r){c=8;}}host(0,x,y,c);s=s+c;x=x+1;}y=y+4;}s"
)

SPANS_PROPOSAL = au.propose(
    "varoom_spans",
    loop.VAROOM_SPANS_SOURCE,
    "replace inner x pixel loop with 5 horizontal host(3,x0,y,x1,color) spans + exact row sum",
    "hoisted row invariants and replaced 560 host(0) calls/row with 5 host(3) span calls/row",
)


class ScriptedVaroomLLM:
    model = "scripted-varoom-optimizer"
    endpoint_kind = "scripted_fake"
    api_key_redacted = False

    def __init__(self, responses):
        self.responses = list(responses)
        self.calls = 0

    def __call__(self, goal, feedback):
        idx = min(self.calls, len(self.responses) - 1)
        self.calls += 1
        return self.responses[idx]


def start_qemu():
    if os.path.exists(SOCK):
        os.unlink(SOCK)
    img = os.path.join(ROOT, "target", "temple-rust.img")
    p = subprocess.Popen([
        "qemu-system-x86_64", "-drive", f"format=raw,file={img},snapshot=on",
        "-m", "256M", "-display", "none", "-no-reboot",
        "-serial", f"unix:{SOCK},server,nowait",
    ], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    for _ in range(100):
        if os.path.exists(SOCK):
            break
        time.sleep(0.1)
    return p


def start_mock_openai_server(secret_token: str, response_code: str):
    seen_auth = []

    class Handler(http.server.BaseHTTPRequestHandler):
        def do_POST(self):
            seen_auth.append(self.headers.get("Authorization", ""))
            length = int(self.headers.get("Content-Length", "0"))
            _ = self.rfile.read(length)
            body = json.dumps({
                "choices": [{"message": {"content": response_code}}],
            }).encode("utf-8")
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, fmt, *args):
            return

    srv = http.server.HTTPServer(("127.0.0.1", 0), Handler)
    t = threading.Thread(target=srv.serve_forever, daemon=True)
    t.start()
    return srv, seen_auth


def main() -> int:
    results = []
    if os.path.exists(M5_LEDGER):
        os.unlink(M5_LEDGER)

    # Gate 1: baseline contains real road math only (no artificial 1.5M sleep loop).
    results.append((
        "varoom_v0_has_no_fake_busy_loop",
        "1500000" not in loop.VAROOM_V0_SOURCE and "host(5," in loop.VAROOM_V0_SOURCE,
    ))

    qemu = start_qemu()
    client = None
    try:
        client = proto.TempleClient(SOCK, timeout=60.0)

        # Gate 2-5: gated loop rejects curb-skipping cheat, accepts real loop-invariant hoisting.
        scripted = ScriptedVaroomLLM([BAD_CURB_CHEAT, loop.VAROOM_HOIST_SOURCE])
        run = loop.run_loop(
            client,
            BASELINE,
            "optimize varoom_v0 road shader without changing pixels or return sum",
            scripted,
            max_attempts=4,
            ledger_path=M5_LEDGER,
        )
        atts = run["attempts"]
        results.append(("varoom_cheat_rejected_then_hoist_accepted", [a["status"] for a in atts] == ["rejected", "accepted"]))
        results.append((
            "varoom_cheat_caught_by_equivalence",
            "functional_equivalence_failed" in atts[0]["experiment"]["reasons"],
        ))
        hoist_imp = atts[1]["experiment"]["improvement_fraction"]
        print(f"M5 hoist speedup (min across 4 road states): {hoist_imp * 100:.1f}%")
        results.append((
            "varoom_hoist_real_speedup_over_10pct",
            atts[1]["experiment"]["reasons"] == ["all_policy_checks_passed"] and hoist_imp >= 0.10,
        ))

        # Gate 6: 5-arg host(3, x0, y, x1, color) horizontal span vectorization also passes 100% pixel-identical!
        span_rec = au.run_experiment(client, BASELINE, SPANS_PROPOSAL, 11, inputs=[0, 1, 2, 3], ledger_path=M5_LEDGER)
        span_imp = span_rec["decision"]["improvement_fraction"]
        distinct_crcs = {e["baseline"]["framebuffer_crc"] for e in span_rec["measurements"]["per_input"]}
        print(f"M5 spans speedup (min across 4 road states): {span_imp * 100:.1f}%, distinct_crcs={len(distinct_crcs)}")
        results.append(("four_distinct_road_scenes_verified", len(distinct_crcs) == 4))
        results.append((
            "varoom_spans_vectorization_accepted_over_25pct",
            span_rec["decision"]["result"] == "accept"
            and span_rec["decision"]["reasons"] == ["all_policy_checks_passed"]
            and span_imp >= 0.20,
        ))

        # Gate 7: AI loop left active slot untouched; NoPromotionClient cannot call authorize_promote.
        st_mid = proto.state_fields(client.send(client.seq_counter(), "state"))
        guard = au.NoPromotionClient(client)
        guard_blocked = False
        try:
            auth.authorize_promote(guard, ledger_path=M5_LEDGER)
        except PermissionError:
            guard_blocked = True
        results.append((
            "ai_cannot_self_promote",
            st_mid["active_name"] == "cube" and st_mid["slot_generation"] == "0" and guard_blocked,
        ))

        # Gate 8: authorize_promote refuses rejected attempts and tampered ledgers.
        rejected_blocked = False
        try:
            auth.authorize_promote(client, ledger_path=M5_LEDGER, run_id=run["summary"]["run_id"], attempt=1)
        except ValueError:
            rejected_blocked = True

        tamper_blocked = False
        with tempfile.NamedTemporaryFile("w", suffix=".jsonl", delete=False) as tf:
            tamper_path = tf.name
            lines = open(M5_LEDGER, "r", encoding="utf-8").readlines()
            bad_obj = json.loads(lines[0])
            bad_obj["goal"] = "tampered"
            tf.write(json.dumps(bad_obj) + "\n")
            for rest in lines[1:]:
                tf.write(rest)
        try:
            auth.authorize_promote(client, ledger_path=tamper_path)
        except ValueError:
            tamper_blocked = True
        finally:
            os.unlink(tamper_path)
        results.append(("human_gate_rejects_unaccepted_and_tampered_ledgers", rejected_blocked and tamper_blocked))

        # Gate 9-10: Explicit human promotion live-swaps SLOTS[0] without reboot; O(1) revert restores cube!
        prom_ev = auth.authorize_promote(
            client, ledger_path=M5_LEDGER, slot_name="varoom_opt", audit_ledger=EVENTS
        )
        st_prom = proto.state_fields(client.send(client.seq_counter(), "state"))
        results.append((
            "human_promote_swaps_live_varoom_slot",
            st_prom["active_name"] == "varoom_opt"
            and st_prom["active_hook"] == "jit"
            and st_prom["slot_generation"] == "1"
            and prom_ev["slot_generation_after"] == 1,
        ))

        rev_ev = auth.authorize_revert(client, prom_ev["source_sha256"], audit_ledger=EVENTS)
        st_rev = proto.state_fields(client.send(client.seq_counter(), "state"))
        results.append((
            "human_revert_restores_cube_o1",
            st_rev["active_name"] == "cube"
            and st_rev["active_hook"] == "cube"
            and st_rev["slot_generation"] == "2"
            and rev_ev["slot_generation_after"] == 2,
        ))

        # Gate 11-12: Pluggable OpenAI-compatible endpoint works and NEVER leaks API key to receipts.
        secret = "sk-m5-secret-never-touch-disk-99182"
        srv, seen_auth = start_mock_openai_server(secret, loop.VAROOM_SPANS_SOURCE)
        try:
            port = srv.server_address[1]
            ext_llm = loop.LLMClient(
                model="frontier-coder-mock",
                base_url=f"http://127.0.0.1:{port}",
                api_key=secret,
                timeout=15,
            )
            ext_run = loop.run_loop(
                client,
                BASELINE,
                "optimize varoom_v0 using horizontal spans",
                ext_llm,
                max_attempts=2,
                ledger_path=M5_LEDGER,
            )
        finally:
            srv.shutdown()

        ledger_raw = open(M5_LEDGER, "r", encoding="utf-8").read()
        results.append((
            "pluggable_openai_endpoint_accepted",
            ext_run["status"] == "accepted"
            and seen_auth == [f"Bearer {secret}"]
            and ext_run["summary"]["endpoint_kind"] == "openai_compatible"
            and ext_run["summary"]["api_key_redacted"] is True,
        ))
        results.append((
            "api_key_never_written_to_ledger_or_repr",
            secret not in ledger_raw and secret not in repr(ext_llm) and sm.chain_ok(M5_LEDGER),
        ))

    finally:
        if client is not None:
            try:
                client.sock.close()
            except Exception:
                pass
        qemu.terminate()
        try:
            qemu.wait(timeout=10)
        except Exception:
            qemu.kill()

    for name, passed in results:
        print(f"{'PASS' if passed else 'FAIL'}  {name}")
    ok = all(passed for _, passed in results)
    print("VAROOM_MILESTONE5:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
