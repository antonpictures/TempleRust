"""Milestone 5 add-on: host-side VLM agent that plays TempleRust games.

No kernel changes. The agent reads REAL QEMU framebuffer captures through the
QEMU monitor (`screendump`) and sends single-byte keys over the existing COM1
socket. Every step writes a hash-chained receipt.
"""
import base64
import hashlib
import io
import json
import os
import re
import socket
import subprocess
import time

from PIL import Image

from . import protocol as proto
from . import self_model as sm

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
IMAGE = os.path.join(ROOT, "target", "temple-rust.img")
DEFAULT_LEDGER = os.path.join(ROOT, "data", "vlm-agent.jsonl")
SOCK = "/tmp/temple-vlm-ser.sock"
MON = "/tmp/temple-vlm-mon.sock"

ALLOWED_KEYS = {
    "blocks": ("a", "d", "w", "s", "q"),
    "varoom": ("a", "d", "w", "s", "q"),
    "flapbat": ("w", "q", " "),
    "doodle": (),
    "tictactoe": ("1", "2", "3", "4", "5", "6", "7", "8", "9", "n", "q"),
    "pong": ("w", "s", "i", "k", "q"),
}
PROMPTS = {
    "blocks": (
        "This is a falling-block puzzle on a black background. A brown frame surrounds a 10x16 grid; "
        "one cyan piece is falling. Reply with exactly ONE lowercase key: "
        "a=move left, d=move right, w=rotate, s=drop faster, q=quit. Nothing else."
    ),
    "varoom": (
        "This is a pseudo-3D road racer. A blue sky sits above a curving gray road with red/yellow curbs "
        "and a small car near the bottom. Reply with exactly ONE lowercase key: "
        "a=steer left, d=steer right, w=faster, s=slower, q=quit. Nothing else."
    ),
    "flapbat": (
        "This is a one-key obstacle game on a black background. A small horizontal bat is on the left "
        "and green vertical pillars with gaps scroll right-to-left. Reply with exactly ONE lowercase key: "
        "w=flap upward (avoid pillars), q=quit. Nothing else."
    ),
    "tictactoe": (
        "This is a 3x3 tic-tac-toe board. Yellow X is the human, cyan O is the kernel. "
        "Cells are numbered 1=top-left through 9=bottom-right. Reply with exactly ONE lowercase digit: "
        "1..9 to place your X in an empty cell, n for a new game, q=quit. Nothing else."
    ),
}


class QemuGameSession:
    """Headless QEMU with COM1 + monitor sockets; captures real framebuffer pixels."""

    def __init__(self, game: str, serial_path: str = SOCK, monitor_path: str = MON):
        if game not in ALLOWED_KEYS:
            raise ValueError(f"unsupported game: {game}")
        self.game = game
        self.serial_path = serial_path
        self.monitor_path = monitor_path
        self._tmp_ppm = f"/tmp/temple-vlm-frame-{os.getpid()}.ppm"
        for path in (serial_path, monitor_path):
            if os.path.exists(path):
                os.unlink(path)
        self.qemu = subprocess.Popen([
            "qemu-system-x86_64", "-drive", f"format=raw,file={IMAGE},snapshot=on",
            "-m", "256M", "-display", "none", "-no-reboot",
            "-serial", f"unix:{serial_path},server,nowait",
            "-monitor", f"unix:{monitor_path},server,nowait",
        ], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        for path in (serial_path, monitor_path):
            for _ in range(120):
                if os.path.exists(path):
                    break
                time.sleep(0.1)
        time.sleep(3.0)
        self.client = proto.TempleClient(serial_path, timeout=5.0)
        self.monitor = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.monitor.connect(monitor_path)
        self.monitor.settimeout(3.0)
        self.client.sock.sendall((game + "\n").encode("ascii"))
        time.sleep(1.0)
        self._drain()

    def _drain(self):
        self.client.sock.settimeout(0.15)
        try:
            while self.client.sock.recv(65536):
                pass
        except Exception:
            pass
        self.client.sock.settimeout(5.0)

    def frame_png(self) -> bytes:
        """Real QEMU framebuffer -> PNG bytes (converted on the host, not fabricated)."""
        if os.path.exists(self._tmp_ppm):
            os.unlink(self._tmp_ppm)
        self.monitor.sendall(f"screendump {self._tmp_ppm}\n".encode("ascii"))
        for _ in range(40):
            if os.path.exists(self._tmp_ppm) and os.path.getsize(self._tmp_ppm) > 1000:
                break
            time.sleep(0.05)
        # Wait for the PPM size to stabilise before PIL opens it.
        for _ in range(20):
            if not os.path.exists(self._tmp_ppm):
                break
            size = os.path.getsize(self._tmp_ppm)
            time.sleep(0.03)
            if os.path.exists(self._tmp_ppm) and os.path.getsize(self._tmp_ppm) == size and size > 1000:
                break
        try:
            self.monitor.recv(2048)
        except Exception:
            pass
        im = Image.open(self._tmp_ppm).convert("RGB")
        out = io.BytesIO()
        im.save(out, format="PNG")
        return out.getvalue()

    def stats(self) -> dict:
        """Quit the game and read kernel counters from `inspect` over raw COM1."""
        self.client.sock.sendall(b"q\n")
        time.sleep(0.4)
        self.client.sock.settimeout(1.0)
        self.client.sock.sendall(b"inspect\n")
        raw = b""
        deadline = time.time() + 6.0
        while b"inspect complete" not in raw and time.time() < deadline:
            try:
                chunk = self.client.sock.recv(65536)
            except Exception:
                break
            if not chunk:
                break
            raw += chunk
        text = raw.decode("utf-8", errors="replace")
        out = {}
        for key in ("flap_frames", "flap_collisions", "ttt_wins", "ttt_losses", "ttt_draws", "host_table_entries"):
            m = re.search(rf"\b{key}=(\d+)", text)
            out[key] = int(m.group(1)) if m else None
        return out

    def send_key(self, key: str):
        self.client.sock.sendall(key.encode("ascii"))
        time.sleep(0.12)
        self._drain()

    def close(self):
        try:
            self.client.sock.close()
        except Exception:
            pass
        try:
            self.monitor.close()
        except Exception:
            pass
        self.qemu.terminate()
        try:
            self.qemu.wait(timeout=10)
        except Exception:
            self.qemu.kill()


class VLMClient:
    """OpenAI-compatible vision client (defaults to local Ollama lfm3-omni)."""

    def __init__(self, model: str = None, base_url: str = None, api_key: str = None,
                 timeout: int = None):
        self.model = model or os.environ.get("TEMPLE_VLM_MODEL", "lfm3-omni:latest")
        self.base_url = (base_url or os.environ.get("TEMPLE_LLM_BASE_URL", "http://localhost:11434")).rstrip("/")
        self.url = self.base_url + "/v1/chat/completions"
        self.timeout = timeout or int(os.environ.get("OLLAMA_TIMEOUT", "90"))
        raw_key = api_key if api_key is not None else os.environ.get("TEMPLE_LLM_API_KEY", "")
        self._api_key = raw_key.strip()
        self.endpoint_kind = "local_ollama" if ("localhost" in self.url or "127.0.0.1" in self.url) and not self._api_key else "openai_compatible"

    def __repr__(self) -> str:
        return f"VLMClient(model={self.model!r}, endpoint_kind={self.endpoint_kind!r}, key_redacted={bool(self._api_key)})"

    def choose_key(self, game: str, png: bytes) -> str:
        data_url = "data:image/png;base64," + base64.b64encode(png).decode("ascii")
        payload = {
            "model": self.model,
            "temperature": 0.1,
            "max_tokens": 8,
            "messages": [{"role": "user", "content": [
                {"type": "text", "text": PROMPTS[game]},
                {"type": "image_url", "image_url": {"url": data_url}},
            ]}],
        }
        headers = {"Content-Type": "application/json"}
        if self._api_key:
            headers["Authorization"] = f"Bearer {self._api_key}"
        import urllib.request
        req = urllib.request.Request(self.url, data=json.dumps(payload).encode("utf-8"), headers=headers)
        with urllib.request.urlopen(req, timeout=self.timeout) as resp:
            data = json.loads(resp.read().decode("utf-8"))
        return data.get("choices", [{}])[0].get("message", {}).get("content", "").strip().lower()


def normalize_key(raw: str, game: str) -> tuple:
    """Return (key, valid). Falls back to a harmless key for invalid model output."""
    allowed = ALLOWED_KEYS[game]
    for ch in raw:
        if ch in allowed:
            return ch, True
    return "d", False


def play(session: QemuGameSession, chooser, steps: int = 8,
         ledger_path: str = None, model: str = "scripted-fake") -> dict:
    """Run bounded steps; chooser(game, png_bytes) -> raw key string."""
    ledger_path = ledger_path or DEFAULT_LEDGER
    if steps < 1:
        raise ValueError("steps must be >= 1")
    run_id = f"vlm-{time.time_ns()}"
    results = []
    for step in range(1, steps + 1):
        png = session.frame_png()
        before = hashlib.sha256(png).hexdigest()
        t0 = time.time()
        raw = chooser(session.game, png)
        key, valid = normalize_key(str(raw), session.game)
        session.send_key(key)
        time.sleep(0.25)
        after_png = session.frame_png()
        after = hashlib.sha256(after_png).hexdigest()
        ev = {
            "kind": "vlm_step",
            "schema_version": "templerust.vlm_step/v1",
            "run_id": run_id,
            "step": step,
            "game": session.game,
            "model": model,
            "raw_response": str(raw)[:128],
            "key_sent": key,
            "key_valid": valid,
            "frame_sha256_before": before,
            "frame_sha256_after": after,
            "frame_changed": before != after,
            "latency_ms": int((time.time() - t0) * 1000),
        }
        sm.append_event(ledger_path, ev)
        results.append(ev)
        if key == "q":
            break
    summary = {
        "kind": "vlm_run",
        "run_id": run_id,
        "game": session.game,
        "model": model,
        "steps": len(results),
        "valid_keys": sum(1 for r in results if r["key_valid"]),
        "frames_changed": sum(1 for r in results if r["frame_changed"]),
        "total_latency_ms": sum(r["latency_ms"] for r in results),
        "avg_latency_ms": int(sum(r["latency_ms"] for r in results) / max(1, len(results))),
        "kernel_stats": session.stats() if session.game == "flapbat" else {},
        "chain_ok": sm.chain_ok(ledger_path),
    }
    sm.append_event(ledger_path, summary)
    return {"summary": summary, "steps": results}
