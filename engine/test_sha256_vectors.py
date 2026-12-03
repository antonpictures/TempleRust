#!/usr/bin/env python3
"""Independent SHA-256 vector gate for src/crypto.rs against NIST + hashlib."""
import hashlib
import os
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
CRYPTO_RS = os.path.join(ROOT, "src", "crypto.rs")

NIST_VECTORS = [
    ("nist_empty", b"", "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"),
    ("nist_abc", b"abc", "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"),
    (
        "nist_448bit_two_block",
        b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq",
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1",
    ),
]

BOUNDARY_LENGTHS = [0, 1, 2, 3, 55, 56, 57, 63, 64, 65, 119, 120, 127, 128, 192, 256]


def main() -> int:
    with open(CRYPTO_RS, "r", encoding="utf-8") as f:
        crypto_src = f.read()

    cases = []
    for label, data, expected in NIST_VECTORS:
        assert hashlib.sha256(data).hexdigest() == expected
        cases.append((label, data, expected))
    for n in BOUNDARY_LENGTHS:
        data = bytes((i * 37 + 13) & 0xFF for i in range(n))
        cases.append((f"len_{n}", data, hashlib.sha256(data).hexdigest()))

    lines = ["#![allow(dead_code)]", crypto_src, "fn main() {"]
    for label, data, expected in cases:
        arr = ",".join(str(b) for b in data)
        lines.append(
            f'  {{ let d: &[u8] = &[{arr}]; let mut out = [0u8; 64]; '
            f'sha256_hex(d, &mut out); let got = core::str::from_utf8(&out).unwrap(); '
            f'assert_eq!(got, "{expected}", "{label}"); '
            f'println!("PASS  {label} ({{}}B)", d.len()); }}'
        )
    for label, data, expected in cases:
        arr = ",".join(str(b) for b in data)
        lines.append(
            f'  {{ let d: &[u8] = &[{arr}]; let full = sha256(d); '
            f'let pre = digest_prefix_hex16(&full); '
            f'let got = core::str::from_utf8(&pre).unwrap(); '
            f'assert_eq!(got, &"{expected}"[..16], "prefix {label}"); }}'
        )
    lines.append('  println!("SHA256_PREFIX_VECTORS: ALL_PASS");')
    lines.append('  println!("SHA256_VECTORS: ALL_PASS");')
    lines.append("}")

    with tempfile.TemporaryDirectory() as tmp:
        rs_path = os.path.join(tmp, "check_sha256.rs")
        bin_path = os.path.join(tmp, "check_sha256")
        with open(rs_path, "w", encoding="utf-8") as f:
            f.write("\n".join(lines))
        subprocess.run(["rustc", rs_path, "-o", bin_path], check=True)
        res = subprocess.run([bin_path], capture_output=True, text=True)
        sys.stdout.write(res.stdout)
        if res.returncode != 0:
            sys.stderr.write(res.stderr)
            return res.returncode
    return 0


if __name__ == "__main__":
    sys.exit(main())
