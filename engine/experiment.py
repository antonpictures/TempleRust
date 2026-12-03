"""TempleRust host experiment engine: stage -> bench -> decide orchestration."""
from . import protocol as proto
from . import policy as pol


class BenchReceipt:
    def __init__(self, frame):
        self.frame = frame
        self.name = frame.get("payload", "") if frame else ""
        self.fields = {}
        payload = frame.get("payload", "") if frame else ""
        for kv in payload.split(" "):
            if "=" in kv:
                k, v = kv.split("=", 1)
                self.fields[k] = v
        self.type = frame.get("type") if frame else None
        self.status = frame.get("status") if frame else None
        self.seq = frame.get("seq") if frame else None
        self.valid = frame is not None and frame.get("crc_ok") is True
        cycles = []
        for k, v in self.fields.items():
            if k.startswith("cycles"):
                try:
                    cycles.append(int(v))
                except ValueError:
                    pass
        self.cycles = cycles
        self.runs_requested = int(self.fields.get("runs_requested") or 0)
        self.runs_completed = int(self.fields.get("runs_completed") or 0)
        self.framebuffer_crc = self.fields.get("framebuffer_crc") or "-"
        self.failures = int(self.fields.get("failures") or 0)
        self.boot_id = self.fields.get("boot_id") or "-"
        self.slot_generation = int(self.fields.get("slot_generation") or 0)
        self.arg = int(self.fields.get("a") or 0)
        self.ret = int(self.fields.get("r") or 0)
        self.crc_mismatches = int(self.fields.get("cm") or 0)
        self.ret_mismatches = int(self.fields.get("rm") or 0)
        self.state_ok = self.fields.get("sok") == "1"
        self.state_before = self.fields.get("s0") or "-"
        self.state_after = self.fields.get("s1") or "-"

    def median_cycles(self) -> float:
        if not self.cycles:
            return 0.0
        return pol.median(self.cycles)


def stage(client, name: str, source: str, size: int, sha: str, chunk_hex: str = None) -> bool:
    if chunk_hex is None:
        chunk_hex = source.encode("ascii").hex()
    seq = client.seq_counter()
    f = client.send(seq, "stage_begin", f"{name} {size} {sha}")
    if f is None or f.get("status") != "OK":
        return False
    # Protocol rule: <= 192 decoded bytes (384 hex chars) per stage_data chunk.
    off = 0
    pos = 0
    while pos < len(chunk_hex):
        part = chunk_hex[pos:pos + 384]
        seq = client.seq_counter()
        f = client.send(seq, "stage_data", f"{name} {off} {part}")
        if f is None or f.get("status") != "OK":
            return False
        off += len(part) // 2
        pos += len(part)
    seq = client.seq_counter()
    f = client.send(seq, "stage_commit", name)
    return f is not None and f.get("status") == "OK"


def bench(client, name: str, n: int = 11, arg: int = None) -> BenchReceipt:
    seq = client.seq_counter()
    args = f"{name} {n}" if arg is None else f"{name} {n} {arg}"
    f = client.send(seq, "bench", args)
    return BenchReceipt(f)


def reset_scratch(client) -> dict:
    seq = client.seq_counter()
    f = client.send(seq, "reset_scratch")
    if f is None or f.get("status") != "OK" or f.get("type") != "ACK":
        raise RuntimeError(f"reset_scratch failed: {f}")
    fields = proto.state_fields(f)
    if fields.get("scratch_zero") != "1" or fields.get("state_selfcheck") != "1":
        raise RuntimeError(f"reset_scratch integrity check failed: {fields}")
    return fields
