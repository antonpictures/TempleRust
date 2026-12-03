#!/usr/bin/env python3
"""Gate: ISO .DD/.HC binary sprite (CDocBin -> CSprite -> framebuffer CRC),
PgUp/PgDn static line-ring scrollback, ','-echo mute, and Layer 1 ear gate.

The sprite vector is a real TempleOS bin: Demo/Games/CastleFrankenstein.HC
bin 1 (109 elements, types COLOR/THICK/PT/LINE/RECT only). The host decoder
reproduces the exact element stream and Bresenham rasterization, so the
palette-index CRC must match the Ring-0 framebuffer byte-for-byte.
"""
import os
import queue
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import threading
import time
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, ROOT)

from engine import autonomous as au  # noqa: E402

ISO = "/Users/ioanganton/Music/ANTON_SIFTA/temple os iso/TempleOS.ISO"
IMG = os.path.join(ROOT, "target", "temple-rust.img")
BRIDGE = os.path.join(ROOT, "target", "debug", "temple_bridge")

# Sprite element base sizes (Spr.New.HC), packed.
BASE = [1,2,3,5,17,1,1,9,9,13,17,5,17,25,13,25,29,5,5,5,5,9,9,17,9,21,17,9,9,9]


def parse_bins(buf):
    z = buf.find(b"\x00")
    if z < 0:
        return {}
    out = {}
    o = z + 1
    while o + 16 <= len(buf):
        num, fl, sz, uc = struct.unpack_from("<4I", buf, o)
        if num > 100000 or sz > 5_000_000:
            break
        out[num] = buf[o + 16:o + 16 + sz]
        o += 16 + sz
    return out


def elem_size(d, o):
    t = d[o] & 0x7F
    if t >= 30:
        return None
    s = BASE[t]
    if t == 11:
        n = struct.unpack_from("<i", d, o + 1)[0]
        if not 0 <= n <= 4096:
            return None
        s += n * 8
    elif t in (27, 28, 29):
        i = o + 9
        while i < len(d) and d[i]:
            i += 1
        s += (i - o - 9) + 1
    elif t == 23:
        w, h = struct.unpack_from("<ii", d, o + 9)
        if not (0 <= w <= 4096 and 0 <= h <= 4096):
            return None
        s += ((w + 7) & ~7) * h
    elif t == 9:
        n = struct.unpack_from("<i", d, o + 1)[0]
        if not 0 <= n <= 65536:
            return None
        s += (n * 3 + 7) // 8
    elif t in (17, 18, 19, 20):
        n = struct.unpack_from("<i", d, o + 1)[0]
        if not 0 <= n <= 65536:
            return None
        s += n * 12
    elif t == 24:
        vc, tc = struct.unpack_from("<ii", d, o + 1)
        if not (0 <= vc <= 65536 and 0 <= tc <= 65536):
            return None
        s += vc * 12 + tc * 16
    elif t == 25:
        vc, tc = struct.unpack_from("<ii", d, o + 13)
        if not (0 <= vc <= 65536 and 0 <= tc <= 65536):
            return None
        s += vc * 12 + tc * 16
    return s


def sprite_bounds(d, ox=16, oy=16):
    minx = miny = 10**9
    maxx = maxy = -10**9
    any_ = False
    o = 0
    tx, ty = ox, oy
    while o < len(d):
        t = d[o] & 0x7F
        if t == 0:
            break
        s = elem_size(d, o)
        if not s or o + s > len(d):
            return None
        if t == 7:
            tx += struct.unpack_from("<i", d, o + 1)[0]
            ty += struct.unpack_from("<i", d, o + 5)[0]
        elif t == 8:
            x = struct.unpack_from("<i", d, o + 1)[0] + tx
            y = struct.unpack_from("<i", d, o + 5)[0] + ty
            minx = min(minx, x); maxx = max(maxx, x)
            miny = min(miny, y); maxy = max(maxy, y)
            any_ = True
        elif t in (10, 12, 26):
            x1 = struct.unpack_from("<i", d, o + 1)[0] + tx
            y1 = struct.unpack_from("<i", d, o + 5)[0] + ty
            x2 = struct.unpack_from("<i", d, o + 9)[0] + tx
            y2 = struct.unpack_from("<i", d, o + 13)[0] + ty
            minx = min(minx, x1, x2); maxx = max(maxx, x1, x2)
            miny = min(miny, y1, y2); maxy = max(maxy, y1, y2)
            any_ = True
        o += s
    return (minx, miny, maxx, maxy) if any_ else None


def render_crc(d, box, ox=16, oy=16):
    x0, y0, x1, y1 = box
    w = x1 - x0 + 1
    h = y1 - y0 + 1
    buf = bytearray(w * h)
    color = 15

    def plot(x, y, c):
        if x >= 8 and y >= 8 and x < 824 and y < 712 and x0 <= x <= x1 and y0 <= y <= y1:
            buf[(y - y0) * w + (x - x0)] = c

    def line(xa, ya, xb, yb, c):
        dx = abs(xb - xa); dy = -abs(yb - ya)
        sx = 1 if xa < xb else -1
        sy = 1 if ya < yb else -1
        err = dx + dy
        while True:
            plot(xa, ya, c)
            if xa == xb and ya == yb:
                break
            e2 = 2 * err
            if e2 >= dy:
                err += dy; xa += sx
            if e2 <= dx:
                err += dx; ya += sy

    o = 0
    tx, ty = ox, oy
    while o < len(d):
        t = d[o] & 0x7F
        if t == 0:
            break
        s = elem_size(d, o)
        if not s or o + s > len(d):
            return None
        if t == 1:
            color = d[o + 1] & 0x0F
        elif t == 2:
            color = d[o + 1] & 0x0F
        elif t == 7:
            tx += struct.unpack_from("<i", d, o + 1)[0]
            ty += struct.unpack_from("<i", d, o + 5)[0]
        elif t == 8:
            plot(struct.unpack_from("<i", d, o + 1)[0] + tx,
                 struct.unpack_from("<i", d, o + 5)[0] + ty, color)
        elif t in (10, 26):
            line(struct.unpack_from("<i", d, o + 1)[0] + tx,
                 struct.unpack_from("<i", d, o + 5)[0] + ty,
                 struct.unpack_from("<i", d, o + 9)[0] + tx,
                 struct.unpack_from("<i", d, o + 13)[0] + ty, color)
        elif t == 12:
            ax = struct.unpack_from("<i", d, o + 1)[0] + tx
            ay = struct.unpack_from("<i", d, o + 5)[0] + ty
            bx = struct.unpack_from("<i", d, o + 9)[0] + tx
            by = struct.unpack_from("<i", d, o + 13)[0] + ty
            line(ax, ay, bx, ay, color)
            line(bx, ay, bx, by, color)
            line(bx, by, ax, by, color)
            line(ax, by, ax, ay, color)
        o += s
    return zlib.crc32(bytes(buf))


class Rig:
    def __init__(self, tmp):
        self.tmp = tmp
        self.ser = os.path.join(tmp, "temple-dd.sock")
        self.mem = os.path.join(tmp, "awareness-dd.jsonl")
        self.alice = os.path.join(tmp, "alice-dd.log")
        self.q = queue.Queue()
        self.out = []
        self.qemu = None
        self.bridge = None

    def boot_qemu(self):
        try:
            os.unlink(self.ser)
        except FileNotFoundError:
            pass
        self.qemu = subprocess.Popen([
            "qemu-system-x86_64",
            "-drive", f"format=raw,file={IMG},snapshot=on",
            "-drive", f"file={ISO},format=raw,if=ide,index=1,snapshot=on",
            "-m", "256M", "-display", "none", "-no-reboot",
            "-serial", f"unix:{self.ser},server,nowait",
        ], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        for _ in range(150):
            if os.path.exists(self.ser):
                break
            time.sleep(0.1)
        time.sleep(2.5)

    def start_bridge(self):
        env = dict(os.environ)
        env["TEMPLE_SOCK"] = self.ser
        env["TEMPLE_MEMORY_PATH"] = self.mem
        env["TEMPLE_ALICE_LOG"] = self.alice
        env["TEMPLE_TEST_MODE"] = "1"
        env.pop("TEMPLE_HIPPOCAMPUS", None)
        env.pop("TEMPLE_HIPPOCAMPUS_STUB", None)
        env["TEMPLE_EAR_GATE"] = "1"
        self.bridge = subprocess.Popen(
            [BRIDGE], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT, env=env, text=True, bufsize=1,
        )
        threading.Thread(target=self._pump, daemon=True).start()
        self.wait("COM1 handshake", 30)

    def _pump(self):
        for line in self.bridge.stdout:
            line = line.rstrip("\n")
            self.q.put(line)
            self.out.append(line)

    def wait(self, marker, timeout=25):
        end = time.time() + timeout
        seen = []
        while time.time() < end:
            try:
                line = self.q.get(timeout=0.2)
            except queue.Empty:
                continue
            seen.append(line)
            if marker in line:
                return seen
        raise TimeoutError(f"missing {marker!r}; last={seen[-8:]}")

    def send(self, cmd, marker=None, timeout=25):
        self.bridge.stdin.write(cmd + "\n")
        self.bridge.stdin.flush()
        if marker is None:
            return []
        return self.wait(marker, timeout)

    def drain(self, seconds=0.5):
        end = time.time() + seconds
        out = []
        while time.time() < end:
            try:
                out.append(self.q.get(timeout=0.1))
            except queue.Empty:
                pass
        return out

    def stop(self):
        if self.bridge:
            try:
                self.bridge.stdin.write("quit\n")
                self.bridge.stdin.flush()
            except Exception:
                pass
            self.bridge.terminate()
            try:
                self.bridge.wait(timeout=5)
            except Exception:
                self.bridge.kill()
            self.bridge = None
        if self.qemu:
            self.qemu.terminate()
            try:
                self.qemu.wait(timeout=5)
            except Exception:
                self.qemu.kill()
            self.qemu = None


def main():
    results = []
    host_path = os.path.join(ROOT, "extracted_templeos", "Demo", "Games", "CastleFrankenstein.HC")
    host_bins = parse_bins(open(host_path, "rb").read())
    host_sprite = host_bins.get(1)
    host_box = sprite_bounds(host_sprite)
    host_crc = render_crc(host_sprite, host_box)
    host_elems = 0
    o = 0
    while o < len(host_sprite) and (host_sprite[o] & 0x7F) != 0:
        o += elem_size(host_sprite, o)
        host_elems += 1

    tmp = tempfile.mkdtemp(prefix="temple-dd-")
    rig = Rig(tmp)
    try:
        rig.boot_qemu()
        rig.start_bridge()

        r = rig.send("sprite iso /Demo/Games/CastleFrankenstein.HC.Z 1", "[SPRITE] iso path=", 40)
        line = [l for l in r if "[SPRITE] iso path=" in l][-1]
        elems = int(re.search(r"elements=0x([0-9a-fA-F]+)", line).group(1), 16)
        unsup = int(re.search(r"unsupported=0x([0-9a-fA-F]+)", line).group(1), 16)
        box_tok = re.search(r"box=([^\s]+)", line).group(1)
        box = tuple(int(v, 16) for v in box_tok.split(","))
        crc = int(re.search(r"crc32=0x(?:0x)?([0-9a-fA-F]+)", line).group(1), 16)
        results.append(("iso_sprite_found", True))
        results.append(("iso_sprite_elements_match", elems == host_elems == 109))
        results.append(("iso_sprite_no_unsupported", unsup == 0))
        results.append(("iso_sprite_box_match", box == host_box))
        results.append(("iso_sprite_fb_crc_match", crc == host_crc))

        # --- scrollback ring ---
        r = rig.send("scrolltest 60", "[SCROLL] cmd=test")
        t = [l for l in r if "[SCROLL] cmd=test" in l][-1]
        stored = int(re.search(r"stored=0x([0-9a-fA-F]+)", t).group(1), 16)
        results.append(("scroll_ring_stores_lines", stored >= 60))
        r = rig.send("scroll up 5", "[SCROLL] cmd=up")
        off = int(re.search(r"offset=0x([0-9a-fA-F]+)", r[-1]).group(1), 16)
        results.append(("scroll_up_sets_offset", off == 5))
        r = rig.send("scroll top", "[SCROLL] cmd=top")
        off = int(re.search(r"offset=0x([0-9a-fA-F]+)", r[-1]).group(1), 16)
        results.append(("scroll_top_reaches_oldest", off == stored))
        r = rig.send("scroll down 999", "[SCROLL] cmd=down")
        off = int(re.search(r"offset=0x([0-9a-fA-F]+)", r[-1]).group(1), 16)
        results.append(("scroll_down_returns_live", off == 0))

        # --- ','-prefixed echo mute (handler still active) ---
        r = rig.send("kern ,scratch 0 5", "[KERNELOUT]")
        kout = [l for l in r if "[KERNELOUT]" in l][-1]
        inner = kout.split("[KERNELOUT]", 1)[1].split("[/KERNELOUT]", 1)[0]
        results.append(("comma_echo_muted", ",scratch 0 5" not in inner))
        r = rig.send("scratchshow", "[SCRATCH]")
        scratch_line = [l for l in r if "[SCRATCH]" in l][-1]
        results.append(("comma_handler_still_active", scratch_line.split()[1] == "5"))

        # --- Layer 1 ear gate ---
        r = rig.send("ear gate hello there", "[EAR] gate block")
        results.append(("ear_gate_blocks_background", any("reason=no_wake_word" in l for l in r)))
        r = rig.send("ear gate TEMPLE are you there", "[EAR] gate pass")
        results.append(("ear_gate_wake_word_passes", any("wake=TEMPLE" in l for l in r)))
        r = rig.send("talk", "[EAR] PTT armed")
        r = rig.send("ear gate hello there", "[EAR] gate pass")
        results.append(("ear_gate_ptt_passes", any("wake=PTT" in l for l in r)))

        results.append(("no_kernel_panic", "*** KERNEL PANIC ***" not in "".join(rig.out)))
        results.append(("image_unsealed", au.sha256_file(IMG) == au.RELEASE_IMAGE_SHA256))
    finally:
        rig.stop()
        shutil.rmtree(tmp, ignore_errors=True)

    for name, ok in results:
        print(f"{'PASS' if ok else 'FAIL'}  {name}")
    ok = all(v for _, v in results)
    print("DD_SPRITE_SCROLLBACK:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
