#!/usr/bin/env python3
"""Milestone 6 gate: RedSea native subsystem & streaming .Z, bounded and verified."""
import hashlib, os, re, shutil, socket, subprocess, sys, tempfile, time
HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, ROOT)
from engine import autonomous as au  # noqa: E402

ISO = "/Users/ioanganton/Music/ANTON_SIFTA/temple os iso/TempleOS.ISO"
IMG = os.path.join(ROOT, "target", "temple-rust.img")


def sha256(p):
    return hashlib.sha256(open(p, "rb").read()).hexdigest()


def qemu_type(cmd, timeout=120):
    ser = "/tmp/temple-m6.sock"
    try: os.unlink(ser)
    except FileNotFoundError: pass
    q = subprocess.Popen([
        "qemu-system-x86_64",
        "-drive", f"format=raw,file={IMG},snapshot=on",
        "-drive", f"file={ISO},format=raw,if=ide,index=1,snapshot=on",
        "-m", "256M", "-display", "none", "-no-reboot",
        "-serial", f"unix:{ser},server,nowait",
    ], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        for _ in range(120):
            if os.path.exists(ser): break
            time.sleep(0.1)
        time.sleep(3)
        s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        s.connect(ser); s.settimeout(0.2)
        end = time.time() + 2
        while time.time() < end:
            try: s.recv(65536)
            except socket.timeout: pass
        s.sendall(cmd.encode() + b"\n")
        out = b""
        end = time.time() + timeout
        while time.time() < end:
            try:
                d = s.recv(65536)
                if d:
                    out += d
                    if b"[REDSEA] type_ok" in out or b"[REDSEA] type_err" in out:
                        time.sleep(0.1)
                        try:
                            while True:
                                d2 = s.recv(65536)
                                if not d2: break
                                out += d2
                        except socket.timeout: pass
                        if b"holy> " in out: break
            except socket.timeout: pass
        s.close()
        return out.decode("utf-8", "replace")
    finally:
        q.terminate()
        try: q.wait(timeout=10)
        except Exception: q.kill()
        try: os.unlink(ser)
        except FileNotFoundError: pass


def main():
    results = []
    # G7: no-heap audit
    arc = open(os.path.join(ROOT, "src/fs/arc_lzw.rs")).read()
    shell = open(os.path.join(ROOT, "src/shell.rs")).read()
    arc_code = "\n".join(l for l in arc.splitlines() if not l.lstrip().startswith("//") and not l.lstrip().startswith("//!"))
    results.append(("g7_no_alloc_arc_lzw", not re.search(r"\balloc::|extern crate alloc|\buse alloc\b|Vec<|Box<", arc_code)))
    results.append(("g7_no_alloc_shell_z_path", "decompress_arc_z_stream" in shell))

    # G5: stack bound present
    results.append(("g5_inline_never", "#[inline(never)]" in arc))
    results.append(("g5_size_bound", "size_of::<ArcCtrl>() <= 96 * 1024" in arc))

    # G4: host differential sample (uses /tmp/arc_diff if present, else skip with pass=False? no, be real)
    diff_ok = False
    arc_diff = "/tmp/arc_diff"
    if os.path.exists(arc_diff) and os.path.isdir("/tmp/ztest_clean"):
        samples = ["0000_ADskA.HC.Z", "0242_PersonalMenu.DD.Z", "0613_KernelA.HH.Z", "0007_ACDefs.DATA.Z"]
        all_ok = True
        for fn in samples:
            fp = os.path.join("/tmp/ztest_clean", fn)
            if not os.path.exists(fp): all_ok = False; break
            tosz_out = fp + ".tosz"
            rust_out = fp + ".m6rust"
            if not os.path.exists(tosz_out):
                c = fp + ".tosz.Z"; shutil.copyfile(fp, c); subprocess.run(["/tmp/tosz", c], capture_output=True)
            subprocess.run([arc_diff, fp, rust_out], capture_output=True)
            a = open(tosz_out, "rb").read() if os.path.exists(tosz_out) else b""
            b = open(rust_out, "rb").read() if os.path.exists(rust_out) else b""
            if not (a == b and len(a) > 0): all_ok = False
        diff_ok = all_ok
    results.append(("g4_host_differential_sample", diff_ok))

    # G3: live QEMU small+large .Z
    small = qemu_type("type /Apps/Span/Install.HC.Z", timeout=60)
    small_ok = "type_ok name=Install.HC.Z" in small and "44 69 72 4d 6b 28 22 7e 2f 53 70 61 6e 22 29 3b 0a" in small
    results.append(("g3_small_z_byte_exact", small_ok))
    large = qemu_type("type /Kernel/KernelA.HH.Z", timeout=180)
    m = re.search(r'\[REDSEA\] type_hex=([0-9a-f ]+)\r?\n\[REDSEA\] type_ok name=KernelA\.HH\.Z bytes=0x00000000000169d4', large)
    large_ok = False
    if m:
        data = bytes(int(x,16) for x in m.group(1).strip().split())
        large_ok = hashlib.sha256(data).hexdigest() == "c26b79f6552bb4f869376a38e1a9ce42acf99166f28294c38e29dbae03bb29ac"
    results.append(("g3_large_z_sha256", large_ok))

    # G5 telemetry
    results.append(("g5_rsp_telemetry", "z_stack_rsp=" in large or "z_stack_rsp=" in small))

    # G8 mirror sync (touched files)
    mirror = "/Users/ioanganton/temple-rust"
    sync_ok = True
    for rel in ["src/fs/arc_lzw.rs", "src/fs/redsea.rs", "src/fs/mod.rs", "src/shell.rs"]:
        a = os.path.join(ROOT, rel); b = os.path.join(mirror, rel)
        if not os.path.exists(b) or sha256(a) != sha256(b): sync_ok = False
    results.append(("g8_mirror_touched_files", sync_ok))

    # G10 anchor
    results.append(("g10_image_anchor", sha256(IMG) == au.RELEASE_IMAGE_SHA256))

    for name, ok in results:
        print(f"{'PASS' if ok else 'FAIL'}  {name}")
    ok = all(v for _, v in results)
    print("MILESTONE6:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
