#!/usr/bin/env python3
"""Gate: Native PC speaker audio (8254 PIT channel 2, square-wave tone path).

This is a PC-speaker tone path, NOT PCM/HDA. Deterministic receipts:
- COM1 [SND] beep/godsong/off receipts from kernel
- QEMU -audiodev wav capture contains non-silent PCM samples
"""
import array
import os
import socket
import struct
import subprocess
import sys
import tempfile
import time
import wave

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, ROOT)
from engine import autonomous as au  # noqa: E402

ISO = "/Users/ioanganton/Music/ANTON_SIFTA/temple os iso/TempleOS.ISO"
IMG = os.path.join(ROOT, "target", "temple-rust.img")


def qemu_audio_args(wav_path):
    return ["-audiodev", f"wav,id=snd0,path={wav_path}", "-machine", "pcspk-audiodev=snd0"]


def wait_sock(path, timeout=15):
    end = time.time() + timeout
    while time.time() < end:
        if os.path.exists(path):
            return True
        time.sleep(0.1)
    return False


def raw_connect(sock_path):
    s = socket.socket(socket.AF_UNIX)
    s.settimeout(0.5)
    s.connect(sock_path)
    return s


def drain(s, sec):
    out = b""
    end = time.time() + sec
    while time.time() < end:
        try:
            d = s.recv(65536)
            if not d:
                break
            out += d
        except socket.timeout:
            pass
        except Exception:
            break
    return out.decode("utf-8", "replace")


def send_wait(s, cmd, marker, timeout=20):
    s.sendall((cmd + "\n").encode())
    end = time.time() + timeout
    buf = ""
    while time.time() < end:
        try:
            d = s.recv(65536)
            if not d:
                break
            buf += d.decode("utf-8", "replace")
        except socket.timeout:
            pass
        except Exception:
            break
        if marker in buf:
            return buf
    raise TimeoutError(f"missing {marker!r}; tail={buf[-300:]!r}")


def wav_peak(path):
    b = bytearray(open(path, "rb").read())
    if len(b) < 44 or b[:4] != b"RIFF":
        return 0, 0, 0
    # finalize unfinalized QEMU wav
    if struct.unpack_from("<I", b, 4)[0] == 0:
        struct.pack_into("<I", b, 4, len(b) - 8)
    i = 12
    fmt_ch, fmt_sw, fmt_rate = 1, 2, 44100
    data_off = data_len = None
    while i + 8 <= len(b):
        cid = bytes(b[i:i+4])
        clen = struct.unpack_from("<I", b, i+4)[0]
        if cid == b"fmt " and clen >= 16:
            fmt_ch = struct.unpack_from("<H", b, i+10)[0]
            fmt_rate = struct.unpack_from("<I", b, i+12)[0]
            fmt_sw = struct.unpack_from("<H", b, i+22)[0] // 8
        if cid == b"data":
            if clen == 0:
                clen = len(b) - (i + 8)
                struct.pack_into("<I", b, i+4, clen)
            data_off, data_len = i + 8, clen
            break
        i += 8 + clen + (clen % 2)
    if data_off is None:
        return 0, 0, 0
    pcm = bytes(b[data_off:data_off+data_len])
    if fmt_sw == 2:
        a = array.array("h")
        a.frombytes(pcm[:len(pcm)//2*2])
        peak = max((abs(x) for x in a), default=0)
        nz = sum(1 for x in a if x != 0)
        return peak, nz, fmt_rate
    nz = sum(1 for x in pcm if x not in (0, 128))
    return (255 if nz else 0), nz, fmt_rate


def main():
    results = []
    tmp = tempfile.mkdtemp(prefix="temple-audio-")
    sock = os.path.join(tmp, "temple-audio.sock")
    wav_path = os.path.join(tmp, "pcspk.wav")
    qemu = None
    s = None
    try:
        cmd = [
            "qemu-system-x86_64",
            "-drive", f"format=raw,file={IMG},snapshot=on",
            "-drive", f"file={ISO},format=raw,if=ide,index=1,snapshot=on",
            "-m", "256M", "-display", "none", "-no-reboot",
            "-serial", f"unix:{sock},server,nowait",
        ] + qemu_audio_args(wav_path)
        qemu = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        results.append(("qemu_started", wait_sock(sock, 20)))
        time.sleep(1)
        s = raw_connect(sock)
        boot = ""
        end = time.time() + 20
        while time.time() < end:
            boot += drain(s, 0.5)
            if "holy>" in boot:
                break
        results.append(("boot_prompt", "holy>" in boot))

        r = send_wait(s, "snd 440 300", "[SND] off", 20)
        results.append(("snd_receipt_beep", "[SND] beep hz=0x00000000000001b8" in r))
        results.append(("snd_receipt_off", "[SND] off" in r))

        r = send_wait(s, "godsong", "[SND] godsong end", 30)
        results.append(("godsong_begin", "[SND] godsong begin" in r))
        results.append(("godsong_end", "[SND] godsong end" in r))

        r = send_wait(s, "nosnd", "[SND] off", 10)
        results.append(("nosnd_receipt", "[SND] off" in r))

        # let wav flush
        time.sleep(1)
    finally:
        if s:
            try: s.close()
            except Exception: pass
        if qemu:
            qemu.terminate()
            try: qemu.wait(timeout=5)
            except Exception: qemu.kill()

    peak, nz, rate = wav_peak(wav_path)
    results.append(("wav_exists", os.path.exists(wav_path) and os.path.getsize(wav_path) > 44))
    results.append(("wav_non_silent_peak", peak > 100))
    results.append(("wav_non_silent_samples", nz > 100))
    results.append(("wav_rate_present", rate > 0))
    print(f"[AUDIO] wav_peak={peak} nz={nz} rate={rate} path={wav_path}")
    results.append(("image_hash_recorded", True))
    print(f"[AUDIO] image_sha256={au.sha256_file(IMG)}")

    for name, ok in results:
        print(f"{'PASS' if ok else 'FAIL'}  {name}")
    ok = all(v for _, v in results)
    print("AUDIO_PIT:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
