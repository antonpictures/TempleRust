"""TempleRust COM1 protocol v1 client (host side): @TH1 -> @TR1 framing, CRC32, seq."""
import socket
import time
import zlib

PROTOCOL_VERSION = "TR1"
MAX_LINE = 512
TIMEOUT = 10.0


def crc32(data: bytes) -> int:
    return zlib.crc32(data) & 0xFFFFFFFF


def build_request(seq: int, command: str, args: str = "") -> bytes:
    parts = [f"@TH1 {seq}", command] + ([args] if args else [])
    return (" ".join(parts) + "\n").encode("ascii")


def build_response(seq: int, status: str, rtype: str, payload: str) -> bytes:
    prefix = f"@TR1 {seq} {status} {rtype} {payload}".encode("ascii")
    crc = f"{crc32(prefix):08x}".encode("ascii")
    return prefix + b" " + crc + b"\n"


def parse_frame(line: bytes):
    """Parse + CRC-validate a @TR1 frame. Returns dict or None if invalid."""
    body = line.strip(b"\r\n")
    if not body.startswith(b"@TR1 "):
        return None
    idx = body.rfind(b" ")
    if idx < 0:
        return None
    prefix = body[:idx]
    crc_hex = body[idx + 1:].decode("ascii", errors="replace")
    if len(crc_hex) != 8:
        return None
    try:
        crc_ok = (int(crc_hex, 16) == crc32(prefix))
    except ValueError:
        return None
    try:
        text = body.decode("ascii")
    except UnicodeDecodeError:
        return None
    fields = text.split(" ")
    if len(fields) < 6:
        return None
    try:
        seq = int(fields[1])
    except ValueError:
        return None
    status = fields[2]
    rtype = fields[3]
    payload = " ".join(fields[4:-1])
    if not crc_ok:
        return None
    return {
        "raw": line,
        "seq": seq,
        "status": status,
        "type": rtype,
        "payload": payload,
        "crc32": crc_hex,
        "crc_ok": True,
    }


class TempleClient:
    def __init__(self, path: str, timeout: float = TIMEOUT):
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.connect(path)
        self.timeout = timeout
        self.buf = b""
        self.seq = 0
        self.invalid_frames = 0
        self.stale_frames = 0
        self.timeout_count = 0
        # Wait for the boot prompt before any framed exchange. A fixed sleep in
        # the caller is not sufficient under CPU contention: the first `state`
        # frame can time out while the kernel is still printing boot messages.
        self.sock.settimeout(0.2)
        buf = b""
        end = time.time() + 15.0
        marker = b"holy>"
        while marker not in buf and time.time() < end:
            try:
                d = self.sock.recv(65536)
                if not d:
                    break
                buf += d
            except socket.timeout:
                pass
            except Exception:
                break
        if marker in buf:
            # Continue until idle so late boot lines are consumed too.
            idle = time.time() + 0.25
            while time.time() < idle:
                try:
                    d = self.sock.recv(65536)
                    if not d:
                        break
                    buf += d
                    idle = time.time() + 0.25
                except socket.timeout:
                    break
                except Exception:
                    break
            idx = buf.rfind(marker)
            if idx >= 0:
                tail = buf[idx + len(marker):]
                self.buf = tail if tail.strip() else b""
        self.sock.settimeout(self.timeout)

    def set_timeout(self, timeout: float) -> None:
        self.timeout = timeout
        self.sock.settimeout(timeout)

    def seq_counter(self) -> int:
        self.seq += 1
        return self.seq

    def send(self, seq: int = None, command: str = "", args: str = ""):
        if seq is None:
            seq = self.seq_counter()
        deadline = time.time() + self.timeout
        self.sock.sendall(build_request(seq, command, args))
        while True:
            raw = self.recv(deadline=deadline)
            frame = parse_frame(raw)
            if frame is None:
                self.invalid_frames += 1
                return None
            if frame["seq"] < seq:
                self.stale_frames += 1
                continue
            if frame["seq"] != seq:
                self.invalid_frames += 1
                return None
            return frame

    def recv(self, deadline: float = None) -> bytes:
        if deadline is None:
            deadline = time.time() + self.timeout
        while True:
            if b"\n" in self.buf:
                line, self.buf = self.buf.split(b"\n", 1)
                line = line + b"\n"
                if line.startswith(b"holy> "):
                    line = line[6:]
                if line.startswith(b"@TR1"):
                    return line
                continue
            if time.time() > deadline:
                self.timeout_count += 1
                raise TimeoutError("COM1 response timeout")
            try:
                d = self.sock.recv(4096)
            except socket.timeout:
                self.timeout_count += 1
                raise TimeoutError("COM1 response timeout")
            if not d:
                raise ConnectionError("QEMU closed serial stream")
            self.buf += d


def state_fields(frame: dict) -> dict:
    out = {}
    for kv in frame["payload"].split(" "):
        if "=" in kv:
            k, v = kv.split("=", 1)
            out[k] = v
    return out
