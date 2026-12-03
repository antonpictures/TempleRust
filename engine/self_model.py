"""TempleRust SELF_MODEL ledger: JSONL event chain + snapshot (stdlib only)."""
import hashlib
import json
import os
import time


def _event_hash(ev: dict) -> str:
    e = {k: v for k, v in ev.items() if k != "event_hash"}
    canon = json.dumps(e, sort_keys=True, separators=(",", ":"))
    return hashlib.sha256(canon.encode("utf-8")).hexdigest()


def append_event(path: str, ev: dict) -> dict:
    """Append an event, linking it to the previous event hash in the ledger."""
    prev = None
    if os.path.exists(path):
        with open(path, "r") as f:
            for line in f:
                line = line.strip()
                if line:
                    prev = json.loads(line).get("event_hash")
    out = dict(ev)
    out.pop("event_hash", None)
    out["event_id"] = out.get("event_id") or f"{time.time_ns()}"
    out["previous_event_hash"] = out.get("previous_event_hash", prev)
    out["event_hash"] = _event_hash(out)
    line = json.dumps(out, sort_keys=True, separators=(",", ":"))
    with open(path, "a") as f:
        f.write(line + "\n")
    return out


def chain_ok(path: str) -> bool:
    prev = None
    with open(path, "r") as f:
        for i, line in enumerate(f):
            line = line.strip()
            if not line:
                continue
            ev = json.loads(line)
            if ev.get("event_hash") is None or ev.get("previous_event_hash") != prev:
                return False
            if ev["event_hash"] != _event_hash({k: v for k, v in ev.items() if k != "event_hash"}):
                return False
            prev = ev["event_hash"]
    return True


def build_snapshot(path: str, kernel_facts: dict, decisions: list) -> dict:
    return {
        "schema_version": "templerust.self_model/v1",
        "kernel": kernel_facts,
        "connection": {
            "transport": "serial",
            "port_label": "COM1",
            "baud_rate": 115200,
            "last_seen_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
            "last_valid_sequence": None,
            "invalid_frame_count": 0,
            "timeout_count": 0,
        },
        "capabilities": [],
        "skills": [],
        "experiments": decisions,
        "latest_event_hash": None,
        "updated_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
    }
