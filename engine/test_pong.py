#!/usr/bin/env python3
"""Gate: PONG renders a real frame, keys change it, kernel state stays intact."""
import hashlib
import os
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, ROOT)

from engine import autonomous as au  # noqa: E402
from engine import protocol as proto  # noqa: E402
from engine import vlm_agent as va  # noqa: E402

SOCK = "/tmp/temple-pong.sock"
MON = "/tmp/temple-pong-mon.sock"


def main() -> int:
    results = []
    with tempfile.TemporaryDirectory() as tmp:
        session = va.QemuGameSession("pong", serial_path=SOCK, monitor_path=MON)
        try:
            png = session.frame_png()
            results.append(("real_png_frame", png[:8] == b"\x89PNG\r\n\x1a\n"))
            results.append(("frame_has_content", len(png) > 1000))
            hashes = [hashlib.sha256(png).hexdigest()]
            for key in ("w", "s", "i", "k"):
                session.send_key(key)
                hashes.append(hashlib.sha256(session.frame_png()).hexdigest())
            results.append(("keys_change_frames", len(set(hashes)) >= 2))
            session.send_key("q")
            time.sleep(0.4)
            st = None
            for _ in range(4):
                time.sleep(0.3)
                try:
                    st = proto.state_fields(session.client.send(session.client.seq_counter(), "state"))
                    break
                except Exception:
                    session._drain()
            results.append(("kernel_slot_untouched",
                            st is not None and st.get("active_name") == "cube"
                            and st.get("slot_generation") == "0"))
        finally:
            session.close()

    results.append(("kernel_image_new_anchor", au.sha256_file(va.IMAGE) == au.RELEASE_IMAGE_SHA256))
    for name, passed in results:
        print(f"{'PASS' if passed else 'FAIL'}  {name}")
    ok = all(passed for _, passed in results)
    print("PONG_MILESTONE7:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
