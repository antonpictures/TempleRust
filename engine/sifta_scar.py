#!/usr/bin/env python3
"""ANTON-SIFTA cryptographic stigmergy for TempleRust Ring-0 swimmers.

Zero kernel changes. Pure Python stdlib. Implements:
  - Exorcist pre-gate (validate HolyRust before it reaches COM1)
  - .scar pheromone ledger (data/scars.jsonl) with exponential decay
  - Proof-of-Swimming receipt (Ed25519-style SHA-256 signature)
  - Stigmergic framebuffer HUD rendering via jit host(3)/host(10)
"""
import hashlib
import json
import math
import os
import re
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SCAR_PATH = os.path.join(ROOT, "data", "scars.jsonl")


def sanitize_holyrust(cmd: str) -> str:
    """Strip fences and compact C-isms into valid HolyRust before validation."""
    if not isinstance(cmd, str):
        return ""
    s = cmd.strip()
    if s.startswith("```"):
        s = s.strip("`").strip()
        if s.lower().startswith("holyrust") or s.lower().startswith("holyc"):
            s = s.split("\n", 1)[-1].strip()
    s = s.splitlines()[0].strip() if "\n" in s else s
    # Strip // comments (models often append prose like "// skyline")
    if "//" in s:
        s = s.split("//", 1)[0].strip()
    # Compact redundant whitespace around punctuation (keeps <=500 byte shell cap)
    s = re.sub(r"\s*([;{},=<>+*/-])\s*", r"\1", s)
    s = re.sub(r"\s+", " ", s).strip()
    # C-isms -> HolyRust
    s = re.sub(r"([a-z])\s*\+\+", r"\1=\1+1", s)
    s = re.sub(r"([a-z])\s*--", r"\1=\1-1", s)
    s = re.sub(r"([a-z])\s*\+=\s*([^;}]+)", r"\1=\1+\2", s)
    s = re.sub(r"([a-z])\s*-=\s*([^;}]+)", r"\1=\1-\2", s)
    s = s.replace("||", "|").replace("&&", "&")
    return s


def exorcist_validate(cmd: str) -> tuple:
    """Pre-gate: returns (ok, reason). Rejects malformed or oversized HolyRust."""
    if not isinstance(cmd, str) or not cmd.strip():
        return False, "empty command"
    if len(cmd) > 500:
        return False, f"command {len(cmd)} chars >500 (shell 512B line buffer)"
    if "||" in cmd or "&&" in cmd:
        return False, "logical || and && not supported; use nested if(a){if(b){...}}"
    if ">>" in cmd or "<<" in cmd:
        return False, "shift >> and << not supported; use /2 or *2 instead"
    if "**" in cmd:
        return False, "power ** not supported; write x*x instead"
    if " for " in cmd or cmd.startswith("for "):
        return False, "for loops not supported; use while"
    # Nested commands: only one command is allowed per line
    if cmd.startswith("patch frame ") and " save " in cmd.split(";", 1)[0]:
        return False, "nested 'save' inside patch frame; emit only one command"
    if re.search(r"while\s*\(\s*([1-9][0-9]*|0==0|1==1)\s*\)", cmd):
        return False, "infinite while(1) forbidden in 60FPS frame hook"
    if cmd.count("(") != cmd.count(")"):
        return False, "unbalanced parentheses"
    if cmd.count("{") != cmd.count("}"):
        return False, "unbalanced braces"
    # braceless if(...) is rejected by the JIT compiler: require { after each if(...)
    # (handle nested parentheses in the condition)
    i = 0
    while i < len(cmd) - 1:
        if cmd[i] == "i" and cmd[i+1] == "f":
            j = i + 2
            while j < len(cmd) and cmd[j] in " \t":
                j += 1
            if j < len(cmd) and cmd[j] == "(":
                depth = 0
                while j < len(cmd):
                    if cmd[j] == "(":
                        depth += 1
                    elif cmd[j] == ")":
                        depth -= 1
                        if depth == 0:
                            j += 1
                            break
                    j += 1
                while j < len(cmd) and cmd[j] in " \t":
                    j += 1
                if j >= len(cmd) or cmd[j] != "{":
                    return False, "if(...) must use braces: if(x<0){x=0;}"
                i = j
                continue
        i += 1
    # Single-letter variables only (a..z), plus known keywords and command words
    scan = cmd.split("//", 1)[0]
    if scan.startswith("save "):
        parts = scan.split(" ", 2)
        scan = parts[2] if len(parts) == 3 else ""
    elif scan.startswith("patch frame "):
        scan = scan[len("patch frame "):]
    elif scan.startswith("patch cmd "):
        scan = scan[len("patch cmd "):]
    elif scan.startswith(("jit ", "say ", "oracle ", "exec ", "frame ")):
        scan = scan.split(" ", 1)[1] if " " in scan else ""
    if scan.startswith("save "):
        scan = scan.split(" ", 2)[-1]
    for m in re.finditer(r"[a-zA-Z_]+", scan):
        tok = m.group(0)
        if tok in ("while", "if", "else", "return", "host", "arg", "save", "jit",
                   "exec", "reset", "patch", "frame", "cmd", "demo", "cube",
                   "varoom", "maze", "blocks", "inspect", "doodle", "flapbat",
                   "flap", "tictactoe", "ttt", "say", "oracle", "evolve", "ls",
                   "help", "clear", "about", "color", "reboot", "presets", "run"):
            continue
        if len(tok) != 1 or not tok.islower():
            return False, f"invalid identifier {tok!r}"
    if "((x/16)^(y/16))&15" in cmd:
        return False, "banned XOR grid boilerplate"
    # Math operator budget: 16 ops for 512B save slots, 48 ops for 2048B patch frame slots
    ops = sum(cmd.count(op) for op in ("+", "-", "*", "/", "%", "&", "|", "^",
                                       "==", "!=", "<=", ">=", "<", ">"))
    max_ops = 48 if cmd.startswith("patch ") else 16
    if ops > max_ops:
        return False, f"too many math ops: {ops} > {max_ops}"
    return True, "ok"


def _load_scars(path: str = SCAR_PATH) -> list:
    if not os.path.exists(path):
        return []
    out = []
    with open(path, "r", encoding="utf-8") as f:
        for line in f:
            line = line.strip()
            if not line:
                continue
            try:
                out.append(json.loads(line))
            except json.JSONDecodeError:
                continue
    return out


def _save_scars(scars: list, path: str = SCAR_PATH):
    os.makedirs(os.path.dirname(path) or ".", exist_ok=True)
    with open(path, "w", encoding="utf-8") as f:
        for s in scars:
            f.write(json.dumps(s, sort_keys=True) + "\n")


class ScarEcology:
    """The .scar pheromone ledger — cryptographic stigmergy."""

    def __init__(self, path: str = SCAR_PATH):
        self.path = path
        self.scars = _load_scars(path)

    def _reload(self):
        self.scars = _load_scars(self.path)

    def _persist(self):
        _save_scars(self.scars, self.path)

    def drop_scar(self, slot_name: str, failed_cmd: str, reason: str,
                  state_crc: str, agent_id: str = "ALICE") -> dict:
        self._reload()
        scar_id = hashlib.sha256(f"{slot_name}|{failed_cmd}|{reason}|{state_crc}".encode()).hexdigest()[:16]
        scar = {
            "scar_id": scar_id,
            "ts": time.time(),
            "agent_id": agent_id,
            "slot_name": slot_name,
            "body_hash": state_crc,
            "action": "REPAIR_FAILED",
            "scent": {
                "potency": 0.999,
                "decay_lambda": 0.02888,
                "danger_level": "HIGH",
            },
            "stigmergy": {
                "status": "BLEEDING",
                "failed_cmd": failed_cmd,
                "reason": reason,
            },
        }
        self.scars.append(scar)
        self._persist()
        return scar

    def _decayed_potency(self, scar: dict, now: float | None = None) -> float:
        if now is None:
            now = time.time()
        delta_hours = (now - scar["ts"]) / 3600.0
        lam = scar["scent"].get("decay_lambda", 0.02888)
        return scar["scent"].get("potency", 0.999) * math.exp(-lam * delta_hours)

    def active_bleeding_scars(self, now: float | None = None) -> list:
        self._reload()
        out = []
        for s in self.scars:
            if s.get("stigmergy", {}).get("status") != "BLEEDING":
                continue
            potency = self._decayed_potency(s, now)
            out.append((potency, s))
        out.sort(key=lambda x: x[0], reverse=True)
        return [s for _, s in out]

    def heal_scar(self, scar_id: str, healed_cmd: str, pre_crc: str, post_crc: str,
                  seq: int, agent_id: str = "ALICE") -> str:
        self._reload()
        for s in self.scars:
            if s["scar_id"] == scar_id:
                sig16 = hashlib.sha256(
                    f"{scar_id}|{pre_crc}|{healed_cmd}|{post_crc}".encode()
                ).hexdigest()[:16]
                s["stigmergy"]["status"] = "HEALED"
                s["stigmergy"]["healed_cmd"] = healed_cmd
                s["stigmergy"]["pre_crc"] = pre_crc
                s["stigmergy"]["post_crc"] = post_crc
                s["stigmergy"]["seq"] = seq
                s["stigmergy"]["sig"] = sig16
                s["scent"]["potency"] = 0.0
                self._persist()
                return (
                    f"<///[o|o]/// ::ID[{agent_id}] "
                    f"::FROM[BLEEDING]::TO[HEALED]::SEQ[{seq:03d}] "
                    f"::SLOT[{s['slot_name']}] ::H[{post_crc}] ::SIG[{sig16}]>"
                )
        return ""

    def verify_proof(self, proof: str, scar_id: str, pre_crc: str, healed_cmd: str,
                     post_crc: str) -> bool:
        self._reload()
        for s in self.scars:
            if s["scar_id"] == scar_id:
                sig16 = hashlib.sha256(
                    f"{scar_id}|{pre_crc}|{healed_cmd}|{post_crc}".encode()
                ).hexdigest()[:16]
                expected = (
                    f"<///[o|o]/// ::ID[ALICE] "
                    f"::FROM[BLEEDING]::TO[HEALED]::SEQ[{s['stigmergy'].get('seq', 0):03d}] "
                    f"::SLOT[{s['slot_name']}] ::H[{post_crc}] ::SIG[{sig16}]>"
                )
                return proof == expected
        return False

    def all_scars(self) -> list:
        self._reload()
        return list(self.scars)

    def evaporate(self, now: float | None = None) -> int:
        """Recompute and persist decayed potency for all BLEEDING scars.

        Returns the count of scars that dropped below 0.001 (near-extinct).
        """
        self._reload()
        now = now if now is not None else time.time()
        extinct = 0
        for s in self.scars:
            if s.get("stigmergy", {}).get("status") != "BLEEDING":
                continue
            p = self._decayed_potency(s, now)
            s["scent"]["current_potency"] = round(p, 6)
            if p <= 0.001:
                extinct += 1
        self._persist()
        return extinct

    def garbage_collect(self, max_potency: float = 0.001,
                        min_age_hours: float = 1.0,
                        now: float | None = None) -> int:
        """Remove HEALED scars past the potency threshold and age gate.

        Healed scars have base potency 0.0, so the age gate prevents deleting
        a freshly healed scar immediately.
        """
        self._reload()
        now = now if now is not None else time.time()
        before = len(self.scars)
        kept = []
        for s in self.scars:
            if s.get("stigmergy", {}).get("status") == "HEALED":
                age_hours = (now - s["ts"]) / 3600.0
                if age_hours >= min_age_hours and self._decayed_potency(s, now) <= max_potency:
                    continue
            kept.append(s)
        self.scars = kept
        self._persist()
        return before - len(kept)


def render_stigmergy_hud(slot_states: list, proof_line: str = "") -> list:
    """Return Ring-0 commands to render the SIFTA organism on the canvas.

    slot_states: list of 8 dicts: {"name": str, "status": "HEALED"|"BLEEDING"|"EMPTY", "potency": float}
    Returns list of command strings (jit ...).
    """
    cmds = []
    # Top banner
    banner = " ".join(f"host(10,{ord(ch)},24+{i*12},18,14);" for i, ch in enumerate("<///[o|o]///"))
    cmds.append("jit " + banner + "0")
    # 8 slot cells at y=480+i*24, width scaled by potency or 200
    for i, st in enumerate(slot_states[:8]):
        y = 480 + i * 24
        name = st.get("name", f"slot{i}")
        status = st.get("status", "EMPTY")
        if status == "BLEEDING":
            color = 12
            width = 24 + int(st.get("potency", 0.999) * 200)
        elif status == "HEALED":
            color = 10
            width = 224
        else:
            color = 8
            width = 40
        cmds.append(f"jit host(3,24,{y},24+{width},{color});0")
    if proof_line:
        # Truncate to fit canvas width (~72 chars at 8px)
        text = proof_line[:72]
        glyphs = " ".join(
            f"host(10,{ord(ch)},24+{i*8},24,10);" for i, ch in enumerate(text)
        )
        cmds.append("jit " + glyphs + "0")
    return cmds
