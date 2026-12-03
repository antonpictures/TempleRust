#!/usr/bin/env python3
"""Bounded autonomous mutation loop with tamper-evident receipts.

Host-side only: no kernel changes. `propose(state, history)` is injected so
tests can use a deterministic offline stub instead of a live LLM.

Every COM1 write (observation or mutation) is receipted, so the chain stays
contiguous: even read-only shell commands advance the console cursor, which is
part of the kernel state fingerprint.
"""
import json
import os
import re

from engine import replay_log as rl
from engine import sifta_scar as ss

ALLOWED_START = ("save ", "exec ")
MAX_CYCLES = 20
DEFAULT_LOG = "data/auto-swarm-receipt.jsonl"


def valid_command(cmd) -> bool:
    return (isinstance(cmd, str) and cmd.startswith(ALLOWED_START)
            and "\n" not in cmd and len(cmd) <= 512)


class AutoLoop:
    def __init__(self, client, propose, log_path=DEFAULT_LOG, ecology=None):
        self.client = client
        self.propose = propose
        self.log_path = log_path
        self.chain = rl.MutationLog(client)
        self.records = []
        self.ecology = ecology

    def _drain(self) -> str:
        self.client.sock.settimeout(0.15)
        out = b""
        try:
            while True:
                chunk = self.client.sock.recv(65536)
                if not chunk:
                    break
                out += chunk
        except Exception:
            pass
        self.client.sock.settimeout(self.client.timeout)
        return out.decode("utf-8", errors="replace")

    def _write(self, command: str) -> tuple:
        """Receipt every COM1 write; return (output, receipt)."""
        pre = self.chain.state_crc()
        self.client.sock.sendall((command + "\n").encode("ascii"))
        out = self.chain.wait_prompt() + self._drain()
        post = self.chain.state_crc()
        rec = {
            "seq": len(self.chain.receipts) + 1,
            "command": command,
            "pre": pre,
            "post": post,
            "prev": (self.chain.receipts[-1]["hash"] if self.chain.receipts else self.chain.genesis),
            "hash": "",
        }
        rec["hash"] = rl.receipt_hash(rec)
        self.chain.receipts.append(rec)
        return out, rec

    def read_state(self) -> dict:
        # `inspect` reports skill_slots_used without changing skill slots.
        out, _ = self._write("inspect")
        m = re.search(r"skill_slots_used=(\d+)", out)
        return {
            "state_crc": self.chain.receipts[-1]["post"],
            "skill_slots_used": int(m.group(1)) if m else 0,
        }

    def run(self, cycles: int) -> dict:
        n = max(1, min(MAX_CYCLES, int(cycles)))
        self.chain.anchor()
        accepted = rejected = 0
        seen_cmds = set()
        seen_skills = set()
        for _ in range(n):
            state = self.read_state()
            state["skills"] = list(seen_skills)
            cmd = self.propose(state, self.records)
            if not valid_command(cmd) or cmd in seen_cmds:
                rejected += 1
                continue
            seen_cmds.add(cmd)
            m_save = re.match(r"save\s+([a-zA-Z0-9_-]+)", cmd)
            if m_save:
                seen_skills.add(m_save.group(1))

            out, rec = self._write(cmd)
            slot_name = cmd.split()[1] if cmd.startswith("save ") else "_"
            if "[JIT_ERR]" in out:
                err = next((l.strip() for l in out.splitlines() if "[JIT_ERR]" in l), "slot overflow")
                if self.ecology is not None:
                    self.ecology.drop_scar(slot_name, cmd, err, rec["pre"])
                repair_state = dict(state)
                repair_state["error"] = err
                repair = self.propose(repair_state, self.records)
                if not valid_command(repair) or repair in seen_cmds:
                    rejected += 1
                    continue
                seen_cmds.add(repair)
                out, rec = self._write(repair)
                if "[JIT_ERR]" in out:
                    if self.ecology is not None:
                        self.ecology.drop_scar(slot_name, repair, "JIT_ERR after repair", rec["pre"])
                    rejected += 1
                    continue
                if self.ecology is not None:
                    for sc in self.ecology.active_bleeding_scars():
                        if sc["slot_name"] == slot_name:
                            proof = self.ecology.heal_scar(
                                sc["scar_id"], repair, rec["pre"], rec["post"], rec["seq"]
                            )
                            rec["proof_of_swimming"] = proof
                cmd = repair
            else:
                if self.ecology is not None:
                    for sc in self.ecology.active_bleeding_scars():
                        if sc["slot_name"] == slot_name:
                            proof = self.ecology.heal_scar(
                                sc["scar_id"], cmd, rec["pre"], rec["post"], rec["seq"]
                            )
                            rec["proof_of_swimming"] = proof
            self.records.append(rec)
            accepted += 1

        chain_ok = self.chain.verify() if self.chain.receipts else True
        summary = {
            "cycles": n,
            "accepted": accepted,
            "rejected": rejected,
            "final_state_crc": (self.chain.receipts[-1]["post"]
                                if self.chain.receipts else self.chain.genesis),
            "chain_ok": chain_ok,
        }
        if self.log_path:
            os.makedirs(os.path.dirname(self.log_path) or ".", exist_ok=True)
            with open(self.log_path, "w", encoding="utf-8") as f:
                for rec in self.records:
                    f.write(json.dumps(rec, sort_keys=True) + "\n")
        return summary
