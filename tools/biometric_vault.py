#!/usr/bin/env python3
"""biometric_vault.py — persistent multi-sample face/voice VLookup for TempleRust.

Host-side only. Pixels/audio never stored — only quantized i16 vectors.

Usage:
  biometric_vault.py show
  biometric_vault.py add face <comma-separated ints>     # 32 dims
  biometric_vault.py add voice <comma-separated ints>    # 26 dims

Storage: ~/.sifta-logs/biometric_vault.json (mode 0600), overridable with
TEMPLE_BIOMETRIC_VAULT. Keeps the last 3 samples per modality; the mean vector
is what gets replayed into the Ring-0 vault at bridge startup.

Every command prints one JSON line so temple_bridge.rs can parse it with
stig_json_vec / stig_json_int / json_field.
"""
import hashlib
import json
import os
import sys

DEFAULT_PATH = os.path.expanduser("~/.sifta-logs/biometric_vault.json")
DIMS = {"face": 32, "voice": 26}
MAX_SAMPLES = 3


def path():
    return os.environ.get("TEMPLE_BIOMETRIC_VAULT", DEFAULT_PATH)


def load():
    try:
        with open(path(), "r", encoding="utf-8") as f:
            d = json.load(f)
    except (OSError, ValueError):
        d = {}
    d.setdefault("version", 1)
    for k in DIMS:
        d.setdefault(k, [])
    d.setdefault("slots", {})
    return d


def save(d):
    p = path()
    parent = os.path.dirname(p)
    if parent:
        os.makedirs(parent, exist_ok=True)
    d["version"] = 2
    with open(p, "w", encoding="utf-8") as f:
        json.dump(d, f, separators=(",", ":"))
    os.chmod(p, 0o600)


def mean_vec(samples, dim):
    if not samples:
        return [0] * dim
    out = []
    for i in range(dim):
        v = sum(int(s[i]) for s in samples if len(s) > i) / len(samples)
        out.append(max(-511, min(511, int(round(v)))))
    return out


def digest(d):
    canon = {
        "face": mean_vec(d["face"], DIMS["face"]),
        "voice": mean_vec(d["voice"], DIMS["voice"]),
        "slots": {
            k: {"name": s.get("name", ""),
                "face": mean_vec(s.get("face", []), DIMS["face"]),
                "voice": mean_vec(s.get("voice", []), DIMS["voice"])}
            for k, s in sorted(d["slots"].items())
        },
    }
    return hashlib.sha256(json.dumps(canon, sort_keys=True, separators=(",", ":")).encode()).hexdigest()


def show():
    d = load()
    face = mean_vec(d["face"], DIMS["face"])
    voice = mean_vec(d["voice"], DIMS["voice"])
    print(json.dumps({
        "face_samples": len(d["face"]), "face_vec": face,
        "voice_samples": len(d["voice"]), "voice_vec": voice,
        "sha256": digest(d),
    }, separators=(",", ":")))
    return 0


def add(kind, raw):
    if kind not in DIMS:
        print(json.dumps({"error": "kind must be face or voice"}))
        return 2
    try:
        vec = [int(x.strip()) for x in raw.split(",") if x.strip()]
    except ValueError:
        print(json.dumps({"error": "non-integer vector"}))
        return 2
    if len(vec) < DIMS[kind]:
        print(json.dumps({"error": "short vector", "got": len(vec), "need": DIMS[kind]}))
        return 2
    vec = [max(-511, min(511, v)) for v in vec[:DIMS[kind]]]
    d = load()
    d[kind] = (d[kind] + [vec])[-MAX_SAMPLES:]
    save(d)
    print(json.dumps({
        "kind": kind, "samples": len(d[kind]),
        "vec": mean_vec(d[kind], DIMS[kind]), "sha256": digest(d),
    }, separators=(",", ":")))
    return 0


def addslot(slot_s, name, kind, raw):
    try:
        slot = int(slot_s)
    except ValueError:
        print(json.dumps({"error": "bad slot"}))
        return 2
    if slot < 0 or slot >= 4:
        print(json.dumps({"error": "slot 0..3 only"}))
        return 2
    if kind not in DIMS:
        print(json.dumps({"error": "kind must be face or voice"}))
        return 2
    try:
        vec = [int(x.strip()) for x in raw.split(",") if x.strip()]
    except ValueError:
        print(json.dumps({"error": "non-integer vector"}))
        return 2
    if len(vec) < DIMS[kind]:
        print(json.dumps({"error": "short vector"}))
        return 2
    vec = [max(-511, min(511, v)) for v in vec[:DIMS[kind]]]
    d = load(); s = d["slots"].get(str(slot), {})
    s["name"] = name.upper()[:12]
    s[kind] = (s.get(kind, []) + [vec])[-MAX_SAMPLES:]
    s["consent"] = True if slot else s.get("consent", True)
    d["slots"][str(slot)] = s
    if slot == 0:
        d[kind] = (d[kind] + [vec])[-MAX_SAMPLES:]
    save(d)
    mean = mean_vec(s[kind], DIMS[kind])
    print(json.dumps({"slot": slot, "name": s["name"], "kind": kind,
                      "samples": len(s[kind]), "vec": mean,
                      "sha256": digest(d)}, separators=(",", ":")))
    return 0


def slots():
    d = load()
    out = []
    for k in sorted(d["slots"].keys()):
        s = d["slots"][k]
        f = mean_vec(s.get("face", []), DIMS["face"])
        v = mean_vec(s.get("voice", []), DIMS["voice"])
        out.append({"slot": int(k), "name": s.get("name", ""),
                    "face_samples": len(s.get("face", [])),
                    "voice_samples": len(s.get("voice", [])),
                    "face_vec": f, "voice_vec": v,
                    "consent": s.get("consent", False)})
    print(json.dumps({"slots": out, "sha256": digest(d)}, separators=(",", ":")))
    return 0


def forget(name):
    d = load()
    for k in list(d["slots"].keys()):
        if k == "0":
            continue
        if d["slots"][k].get("name", "").upper() == name.upper():
            del d["slots"][k]
            save(d)
            print(json.dumps({"forgot": name, "sha256": digest(d)},
                             separators=(",", ":")))
            return 0
    print(json.dumps({"error": "not found"}))
    return 1


def replay():
    d = load()
    for k in sorted(d["slots"].keys()):
        s = d["slots"][k]
        name = s.get("name", "UNKNOWN")
        for kind in ("face", "voice"):
            vec = mean_vec(s.get(kind, []), DIMS[kind])
            if s.get(kind):
                print("{} {} {} {}".format(k, name, kind, ",".join(str(x) for x in vec)))
    print("SHA {}".format(digest(d)))
    return 0


def nextslot():
    d = load()
    used = {int(k) for k in d["slots"].keys()}
    for i in range(1, 4):
        if i not in used:
            print(i)
            return 0
    print(json.dumps({"error": "no free slot"}))
    return 1


def main():
    if len(sys.argv) < 2:
        print(json.dumps({"error": "usage: biometric_vault.py show|add face|add voice"}))
        return 2
    if sys.argv[1] == "show":
        return show()
    if sys.argv[1] == "add" and len(sys.argv) >= 4:
        return add(sys.argv[2], sys.argv[3])
    if sys.argv[1] == "addslot" and len(sys.argv) >= 5:
        return addslot(sys.argv[2], sys.argv[3], sys.argv[4], sys.argv[5])
    if sys.argv[1] == "slots":
        return slots()
    if sys.argv[1] == "replay":
        return replay()
    if sys.argv[1] == "nextslot":
        return nextslot()
    if sys.argv[1] == "forget" and len(sys.argv) >= 3:
        return forget(sys.argv[2])
    print(json.dumps({"error": "unknown command"}))
    return 2


if __name__ == "__main__":
    sys.exit(main())
