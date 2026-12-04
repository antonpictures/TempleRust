#!/usr/bin/env python3
"""presence_metrics.py — turn a marked daemon log into a lab result.

Usage:
    python3 tools/presence_metrics.py ~/.sifta-logs/sessions/2026-12-03-live1.log

The live daemon writes one line per face receipt, with a `ts=<epoch_ms>` suffix,
and the operator types `mark T1-start` in `[mutate] >` to delimit a trial. This
tool splits on those marks and computes, per trial:

  frames      - face receipts carrying a distance
  fps         - frames / minute (a camera stuck on ffmpeg contention shows here)
  labels      - OWNER / STRANGER / UNKNOWN counts
  lock        - fraction of frames with lock=0x...1
  d1 min/med/p95 - raw integer L1 distance reported by Ring-0
  censored    - frames with 2200 < d1 <= 2600: the hysteresis hold band, which
                the organism deliberately refuses to label. Reported SEPARATELY;
                it is unmeasured, not "correct".
  acquire     - frames from trial start to first OWNER
  run         - longest unbroken run of locked frames
  absence     - lines announcing the owner left

Nothing here changes the machine. It reads a COPY of the log; raw data is immutable.
"""
from __future__ import annotations

import json
import re
import statistics
import sys
from collections import Counter
from pathlib import Path
from typing import Any, Dict, List

_FACE = re.compile(r"face label=([A-Z_]+).*?dist=0x([0-9a-fA-F]+)")
_NOFACE = re.compile(r"face label=([A-Z_]+)\s+no_face")
_LOCK = re.compile(r"lock=0x([0-9a-fA-F]+)")
_TS = re.compile(r"\bts=(\d+)")
_MARK = re.compile(r"#MARK\s+(\S+)")
_ABSENCE = re.compile(r"DON'T SEE YOU|NO_FACE_OWNER_LEFT|I DON.T SEE YOU", re.IGNORECASE)
HOLD_LOW, HOLD_HIGH = 2200, 2600


def _bind_ts(lines: List[str]) -> List[str]:
    """Old logs stamped the trailing `holy>` line of a multi-line reply instead
    of the face/voice record. Bind that timestamp to the nearest record above
    it so latency math still works on a legacy log. New logs stamp every line.
    """
    out: List[str] = []
    for i, line in enumerate(lines):
        if _TS.search(line):
            out.append(line)
            continue
        is_record = (bool(_FACE.search(line)) or bool(_NOFACE.search(line))
                     or "verdict=" in line or "voice slot=" in line)
        if is_record:
            for nxt in lines[i + 1:i + 4]:
                found = _TS.search(nxt)
                if found:
                    out.append(line.rstrip() + " ts=" + found.group(1))
                    break
            else:
                out.append(line)
            continue
        out.append(line)
    return out


def _num(value: str) -> int:
    try:
        return int(value, 16)
    except ValueError:
        return 0


def _stat(d: List[int], pct: float) -> int:
    if not d:
        return 0
    ordered = sorted(d)
    return ordered[min(len(ordered) - 1, int(pct * (len(ordered) - 1)))]


def _analyse(name: str, lines: List[str]) -> Dict[str, Any]:
    dists: List[int] = []
    labels: Counter = Counter()
    noface = 0
    locked = 0
    censored = 0
    absence = 0
    frames = 0
    first_owner = None
    run = best = 0
    stamps: List[int] = []

    for lineno, line in enumerate(lines):
        m = _TS.search(line)
        if m:
            stamps.append(int(m.group(1)))
        if _ABSENCE.search(line):
            absence += 1
        nm = _NOFACE.search(line)
        if nm:
            labels[nm.group(1)] += 1
            noface += 1
        fm = _FACE.search(line)
        if not fm:
            continue
        frames += 1
        label, raw = fm.group(1), _num(fm.group(2))
        labels[label] += 1
        dists.append(raw)
        if HOLD_LOW < raw <= HOLD_HIGH:
            censored += 1
        lk = _LOCK.search(line)
        is_locked = bool(lk and _num(lk.group(1)) & 1)
        if is_locked:
            locked += 1
            run += 1
            best = max(best, run)
        else:
            run = 0
        if label == "OWNER" and first_owner is None:
            first_owner = frames

    span = (max(stamps) - min(stamps)) / 1000.0 if len(stamps) >= 2 else frames * 3.0
    return {
        "trial": name,
        "frames": frames,
        "span_s": round(span, 1),
        "frames_per_min": round(frames * 60.0 / span, 1) if span > 0 else 0.0,
        "labels": dict(labels),
        "no_face": noface,
        "lock_fraction": round(locked / frames, 3) if frames else 0.0,
        "d1_min": min(dists) if dists else 0,
        "d1_med": int(statistics.median(dists)) if dists else 0,
        "d1_p95": _stat(dists, 0.95),
        "d1_max": max(dists) if dists else 0,
        "censored_hold_band": censored,
        "acquire_frames": first_owner,
        "longest_locked_run": best,
        "absence_announcements": absence,
    }


def analyse(text: str) -> List[Dict[str, Any]]:
    blocks: List[tuple] = []
    current, name = [], "PRE"
    for line in text.splitlines():
        mark = _MARK.search(line)
        if mark:
            if current:
                blocks.append((name, current))
            current, name = [], mark.group(1)
        else:
            current.append(line)
    if current:
        blocks.append((name, current))
    return [_analyse(name, _bind_ts(lines)) for name, lines in blocks]


def main() -> int:
    if len(sys.argv) < 2:
        print("usage: presence_metrics.py <log>  (or: --selftest)", file=sys.stderr)
        return 2
    if sys.argv[1] == "--selftest":
        fixture = """
        [STIGMERGY] face label=OWNER slot=0x0 dist=0x00000000000001d2 cell=0x67 lock=0x1 ts=1000
        #MARK T1-start ts=2000
        [STIGMERGY] face label=OWNER slot=0x0 dist=0x0000000000000368 cell=0x67 lock=0x1 ts=3000
        [STIGMERGY] face label=OWNER slot=0x0 dist=0x00000000000009c4 cell=0x68 lock=0x1 ts=6000
        [STIGMERGY] face label=STRANGER slot=0x0 dist=0x0000000000000c37 cell=0x68 lock=0x0
        holy> ts=9000
        [NOVELTY] NO_FACE_OWNER_LEFT -> say I DON'T SEE YOU GEORGE ts=9500
        #MARK T1-end ts=10000
        [STIGMERGY] face label=UNKNOWN no_face ts=11000
        """
        rows = analyse(fixture)
        t1 = next(r for r in rows if r["trial"] == "T1-start")
        ok = (t1["frames"] == 3 and t1["labels"].get("OWNER") == 2
              and t1["labels"].get("STRANGER") == 1
              and t1["longest_locked_run"] == 2 and t1["acquire_frames"] == 1
              and t1["censored_hold_band"] == 1
              and t1["absence_announcements"] == 1)
        print(json.dumps({"ok": ok, "rows": rows}, indent=2))
        return 0 if ok else 1
    path = Path(sys.argv[1])
    if not path.exists():
        print(f"missing log: {path}", file=sys.stderr)
        return 2
    rows = analyse(path.read_text(encoding="utf-8", errors="replace"))
    cols = ("trial", "frames", "frames_per_min", "labels", "lock_fraction",
            "d1_min", "d1_med", "d1_p95", "censored_hold_band",
            "acquire_frames", "longest_locked_run", "absence_announcements")
    widths = {c: max(len(c), *(len(str(r.get(c, ""))) for r in rows)) for c in cols}
    print("  ".join(c.ljust(widths[c]) for c in cols))
    for r in rows:
        print("  ".join(str(r.get(c, "")).ljust(widths[c]) for c in cols))
    print(json.dumps({"log": str(path), "trials": rows}, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
