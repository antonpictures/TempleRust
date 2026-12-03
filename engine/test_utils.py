#!/usr/bin/env python3
"""Event-driven COM1 readiness helpers for test harnesses.

Replaces fixed `time.sleep(3.0)` boot waits. These are host-side utilities:
no kernel image change, no test loosening. A clean timeout is raised when the
kernel never becomes ready.
"""
import socket
import time

PROMPT = b"holy>"


def wait_for_com1_prompt(sock: socket.socket, timeout: float = 10.0,
                         settle: float = 0.1) -> str:
    """Flush boot text, solicit a fresh prompt, and wait for it.

    Partial reads are accumulated across chunk boundaries. A tiny settle after
    detection avoids the next race (framebuffer/msg queue setup after prompt).
    """
    sock.settimeout(0.2)
    buf = b""
    # Discard already-buffered boot text so a stale cached prompt is not used.
    try:
        while True:
            chunk = sock.recv(65536)
            if not chunk:
                break
            buf += chunk
    except socket.timeout:
        pass
    except Exception:
        pass
    buf = b""
    # A newline solicits a fresh prompt from the shell.
    sock.sendall(b"\n")
    end = time.time() + timeout
    while time.time() < end:
        try:
            chunk = sock.recv(65536)
            if not chunk:
                break
            buf += chunk
        except socket.timeout:
            continue
        except Exception:
            break
        if PROMPT in buf:
            if settle > 0:
                time.sleep(settle)
            return buf.decode("utf-8", errors="replace")
    raise TimeoutError(f"COM1 prompt not seen within {timeout:.1f}s; tail={buf[-200:]!r}")


def wait_for_com1_prompt_path(path: str, timeout: float = 10.0,
                              settle: float = 0.1) -> socket.socket:
    """Connect to a Unix COM1 socket and return it only after a fresh prompt."""
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    s.connect(path)
    wait_for_com1_prompt(s, timeout=timeout, settle=settle)
    return s
