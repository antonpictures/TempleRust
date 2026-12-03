#!/usr/bin/env python3
"""Capture REAL QEMU framebuffer frames from a TempleRust scene as PNGs.

Uses QEMU monitor `screendump` on the running kernel — no macOS screen-recording
permission, no reconstructed pixels. Designed for film/editing workflows.

Examples:
  python3 tools/capture_game.py --scene varoom --frames 12 --interval 0.3 --out /tmp/varoom-shots
  python3 tools/capture_game.py --scene cube --frames 6 --interval 0.5 --out /tmp/cube-shots
  python3 tools/capture_game.py --scene blocks --frames 8 --keys d,w,s --out /tmp/blocks-shots
"""
import argparse
import io
import os
import socket
import subprocess
import sys
import tempfile
import time

from PIL import Image

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, ROOT)

from engine import protocol as proto  # noqa: E402

SCENES = ("varoom", "flapbat", "maze", "blocks", "cube", "inspect", "doodle", "tictactoe", "pong")


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--scene", choices=SCENES, required=True)
    ap.add_argument("--frames", type=int, default=6)
    ap.add_argument("--interval", type=float, default=0.35, help="seconds between captures")
    ap.add_argument("--keys", default="", help="comma-separated keys sent after each frame (a,d,w,s,q)")
    ap.add_argument("--out", default=None, help="output directory (default: Desktop/<scene>-frames)")
    args = ap.parse_args()

    outdir = args.out or os.path.join("/Users/ioanganton/Desktop", f"TempleRust-{args.scene}-frames")
    os.makedirs(outdir, exist_ok=True)
    keys = [k.strip() for k in args.keys.split(",") if k.strip()]

    tmpdir = tempfile.mkdtemp(prefix="temple-capture-")
    ser = os.path.join(tmpdir, "ser.sock")
    mon = os.path.join(tmpdir, "mon.sock")
    img = os.path.join(ROOT, "target", "temple-rust.img")

    qemu = subprocess.Popen([
        "qemu-system-x86_64", "-drive", f"format=raw,file={img},snapshot=on",
        "-m", "256M", "-display", "none", "-no-reboot",
        "-serial", f"unix:{ser},server,nowait",
        "-monitor", f"unix:{mon},server,nowait",
    ], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    client = None
    monsock = None
    try:
        for path in (ser, mon):
            for _ in range(120):
                if os.path.exists(path):
                    break
                time.sleep(0.1)
        time.sleep(1.5)
        client = proto.TempleClient(ser, timeout=5.0)
        # Wait for the kernel shell prompt before injecting the command.
        # Sending during boot drops the command and the first keys land at holy>.
        client.sock.settimeout(0.3)
        prompt_buf = b""
        deadline = time.time() + 15.0
        while b"holy>" not in prompt_buf and time.time() < deadline:
            try:
                chunk = client.sock.recv(65536)
                if not chunk:
                    break
                prompt_buf += chunk
            except socket.timeout:
                pass
        client.sock.settimeout(5.0)
        client.sock.sendall((args.scene + "\n").encode("ascii"))
        time.sleep(1.0)
        monsock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        monsock.connect(mon)
        monsock.settimeout(3.0)

        for i in range(args.frames):
            ppm = os.path.join(tmpdir, f"f{i}.ppm")
            if os.path.exists(ppm):
                os.unlink(ppm)
            monsock.sendall(f"screendump {ppm}\n".encode("ascii"))
            for _ in range(60):
                if os.path.exists(ppm) and os.path.getsize(ppm) > 1000:
                    break
                time.sleep(0.05)
            try:
                monsock.recv(2048)
            except Exception:
                pass
            im = Image.open(ppm).convert("RGB")
            png_path = os.path.join(outdir, f"{args.scene}_{i:03d}.png")
            im.save(png_path)
            print(f"[CAPTURE] {png_path} {im.size[0]}x{im.size[1]}")
            if keys:
                key = keys[i % len(keys)]
                client.sock.sendall(key.encode("ascii"))
                time.sleep(0.1)
            time.sleep(args.interval)
        print(f"[CAPTURE] frames={args.frames} outdir={outdir}")
        return 0
    finally:
        if monsock is not None:
            try:
                monsock.close()
            except Exception:
                pass
        if client is not None:
            client.sock.settimeout(0.15)
            try:
                while client.sock.recv(65536):
                    pass
            except Exception:
                pass
            try:
                client.sock.close()
            except Exception:
                pass
        qemu.terminate()
        try:
            qemu.wait(timeout=10)
        except Exception:
            qemu.kill()


if __name__ == "__main__":
    sys.exit(main())
