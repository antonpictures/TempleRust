#!/usr/bin/env python3
"""Host-side observational mutation ledger over the kernel's state fingerprint.

Records (seq, command, pre_hash, post_hash) for each raw COM1 shell mutation.
Strictly observational: it never issues promote/revert and never changes kernel code.
"""
import hashlib
import socket
import time

from engine.protocol import state_fields


def receipt_hash(receipt: dict) -> str:
    """Bind seq, command and both state fingerprints into one 64-bit chain link."""
    payload = "{pre}|{seq}|{command}|{post}".format(**receipt).encode("utf-8")
    return hashlib.sha256(payload).hexdigest()[:16]


class ReceiptError(Exception):
    pass


class MutationLog:
    def __init__(self, client):
        self.client = client
        self.receipts = []
        self.genesis = None

    def state_crc(self) -> str:
        frame = self.client.send(self.client.seq_counter(), "state")
        if frame is None or frame.get("status") != "OK" or frame.get("type") != "STATE":
            raise ReceiptError("state query failed")
        crc = state_fields(frame).get("state_crc", "")
        if len(crc) != 16:
            raise ReceiptError(f"malformed state_crc: {crc!r}")
        return crc

    def wait_prompt(self, deadline_s: float = 6.0):
        """Wait for the shell's `holy>` prompt without discarding buffered frames.

        Reads socket bytes into a local buffer seeded from the protocol client's
        own pending bytes, so a prompt already buffered by `TempleClient.recv`
        is not lost. Any bytes after `holy>` are returned to `client.buf` for
        the next framed request instead of being dropped by a blind drain.
        """
        self.client.sock.settimeout(0.2)
        buf = b""
        # Recover pending bytes, but discard a stale prompt left by the previous
        # framed exchange: we must wait for the prompt of *this* command.
        pending = getattr(self.client, "buf", b"")
        self.client.buf = b""
        if pending.strip() not in (b"", b"holy>"):
            buf += pending
        end = time.time() + deadline_s
        marker = b"holy>"
        while marker not in buf and time.time() < end:
            try:
                chunk = self.client.sock.recv(65536)
                if not chunk:
                    break
                buf += chunk
            except socket.timeout:
                pass
            except Exception:
                break
        # A boot prompt may arrive before the command echo. Keep reading until
        # the stream is idle, then return through the LAST prompt seen. This
        # avoids sending the next framed request while the shell is still busy.
        if marker in buf:
            idle_deadline = time.time() + 0.25
            while time.time() < idle_deadline:
                try:
                    chunk = self.client.sock.recv(65536)
                    if not chunk:
                        break
                    buf += chunk
                    idle_deadline = time.time() + 0.25
                except socket.timeout:
                    break
                except Exception:
                    break
        idx = buf.rfind(marker)
        if idx >= 0:
            after = idx + len(marker)
            tail = buf[after:]
            # Preserve real bytes after the prompt, but drop its trailing
            # whitespace so the next framed line starts with @TR1.
            self.client.buf = tail if tail.strip() else b""
            buf = buf[:after]
        self.client.sock.settimeout(self.client.timeout)
        return buf.decode("utf-8", errors="replace")

    def anchor(self):
        """seq 0 is anchored to a freshly reset kernel state."""
        self.client.sock.sendall(b"reset\n")
        self.wait_prompt()
        self.genesis = self.state_crc()
        return self.genesis

    def record(self, command: str) -> dict:
        if self.genesis is None:
            raise ReceiptError("call anchor() first")
        pre = self.state_crc()
        seq = len(self.receipts) + 1
        self.client.sock.sendall((command + "\n").encode("ascii"))
        self.wait_prompt()
        post = self.state_crc()
        receipt = {
            "seq": seq,
            "command": command,
            "pre": pre,
            "post": post,
            "prev": self.receipts[-1]["hash"] if self.receipts else self.genesis,
            "hash": "",
        }
        receipt["hash"] = receipt_hash(receipt)
        self.receipts.append(receipt)
        return receipt

    def verify(self, receipts=None) -> bool:
        """Contiguous pre/post chain from the genesis anchor."""
        chain = self.receipts if receipts is None else receipts
        if not chain or self.genesis is None:
            raise ReceiptError("empty chain or missing anchor")
        if chain[0]["pre"] != self.genesis:
            return False
        expected_prev = self.genesis
        for cur in chain:
            if cur.get("prev") != expected_prev:
                return False
            if cur.get("hash") != receipt_hash(cur):
                return False
            expected_prev = cur["hash"]
        for prev, cur in zip(chain, chain[1:]):
            if prev["post"] != cur["pre"]:
                return False
            if cur["seq"] != prev["seq"] + 1:
                return False
        return True

    def final_hash(self) -> str:
        return self.receipts[-1]["post"] if self.receipts else self.genesis
