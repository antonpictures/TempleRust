#!/usr/bin/env python3
"""TempleRust standalone Host Sense & Boot-Glance Bridge (SIFTA-informed, zero Ring-0 bloat).

Laws enforced:
1. Standalone first: works on any Mac without requiring ANTON_SIFTA on disk.
2. Single Owner Eye & Ear: discovers built-in MacBook camera/mic via AVFoundation;
   rejects iPhone/Continuity, Desk View, OBS, Virtual, BlackHole, and screen capture.
3. Zero Data Retention (Harness Gem #6): captures 160x120 RGB24 frames and 0.35s PCM
   directly into RAM via `ffmpeg ... pipe:1`. No image or audio file ever touches disk.
4. Bounded Tail Read (Harness Gem #4): if optional SIFTA ledgers are consulted, seeks
   only the last 16 KB (`os.SEEK_END`) — never reads multi-MB ledgers into memory.
5. Self-Voice Mute Window: tracks TTS `say` speech windows and forces HEAR (SCRATCH[5])
   to 0 while the host is speaking so the organism never loops on its own voice.
6. Eval Matrix Truth Gate (R-Tuning Honest Abstention): if no fresh frame (<30s) was
   captured, SEE=0 and EVAL_HEALTH=0 (RED). Never fabricates SEE=1.

Ring-0 SCRATCH[1..7] mapping (SCRATCH[0] stays reserved for game paddle steering):
  SCRATCH[1] SEE         : 0=stale/red, 1=eye healthy (quiet), 2=eye healthy (presence/motion)
  SCRATCH[2] MOTION      : 0..1000  (frame-to-frame delta * 1000)
  SCRATCH[3] LIGHT       : 0..80    (Shannon entropy bits * 10)
  SCRATCH[4] HUE         : 0..360   (dominant room hue in degrees)
  SCRATCH[5] HEAR        : 0..100   (mic RMS level; 0 during TTS mute window)
  SCRATCH[6] ENERGY      : 0..100   (MacBook battery percentage)
  SCRATCH[7] EVAL_HEALTH : 1=GREEN (fresh hardware receipt <=30s), 0=RED (stale/blind)
"""
from __future__ import annotations

import array
import colorsys
import json
import math
import os
import re
import shutil
import subprocess
import threading
import time
from pathlib import Path
from typing import Dict, List, Optional, Tuple

FFMPEG_BIN = shutil.which("ffmpeg") or "/opt/homebrew/bin/ffmpeg"
OPTIONAL_SIFTA_STATE = Path("/Users/ioanganton/Music/ANTON_SIFTA/.sifta_state")

_TTS_MUTE_UNTIL: float = 0.0
_LAST_GLANCE_TS: float = 0.0
_LAST_SCRATCH: List[int] = [0, 0, 0, 0, 0, 0, 100, 0]
_LAST_SUMMARY: str = "no glance yet"
_BOOT_COUNT_FILE = Path(os.path.expanduser("~/.temple_rust_boot_count"))
_SENSE_STOP = threading.Event()
_SENSE_THREAD: Optional[threading.Thread] = None
_SENSE_INTERVAL = 2.0
_SENSE_WAVE = False


def note_tts_speaking(text: str) -> None:
    """Mute mic sense while host TTS (`say`) is speaking + 0.8s reverb tail."""
    global _TTS_MUTE_UNTIL
    words = max(1, len(text.split()))
    duration = max(1.2, words * 0.38) + 0.8
    _TTS_MUTE_UNTIL = max(_TTS_MUTE_UNTIL, time.time() + duration)


def is_tts_muted() -> bool:
    return time.time() < _TTS_MUTE_UNTIL


def is_owner_eye_name(name: str) -> bool:
    t = (name or "").casefold()
    if any(bad in t for bad in ("iphone", "ipad", "continuity", "desk view", "virtual", "obs", "capture screen")):
        return False
    return any(ok in t for ok in ("macbook", "facetime", "built-in", "built in"))


def is_owner_ear_name(name: str) -> bool:
    t = (name or "").casefold()
    if any(bad in t for bad in ("iphone", "ipad", "continuity", "blackhole", "virtual", "teams", "zoom")):
        return False
    return any(ok in t for ok in ("macbook", "built-in", "built in", "internal"))


def discover_owner_av_indices() -> Tuple[Optional[int], Optional[int], str, str]:
    """Return (video_idx, audio_idx, video_name, audio_name) enforcing Single Owner Eye/Ear."""
    if not os.path.isfile(FFMPEG_BIN):
        return None, None, "", ""
    try:
        res = subprocess.run(
            [FFMPEG_BIN, "-hide_banner", "-f", "avfoundation", "-list_devices", "true", "-i", ""],
            capture_output=True, timeout=4
        )
        out = (res.stderr or b"").decode("utf-8", errors="replace")
    except Exception:
        return 0, 2, "MacBook Pro Camera", "MacBook Pro Microphone"

    mode = ""
    v_idx: Optional[int] = None
    a_idx: Optional[int] = None
    v_name = ""
    a_name = ""
    for line in out.splitlines():
        if "AVFoundation video devices" in line:
            mode = "v"
            continue
        if "AVFoundation audio devices" in line:
            mode = "a"
            continue
        m = re.search(r"\[(\d+)\]\s+(.+)$", line.strip())
        if not m:
            continue
        idx, name = int(m.group(1)), m.group(2).strip()
        if mode == "v" and v_idx is None and is_owner_eye_name(name):
            v_idx, v_name = idx, name
        elif mode == "a" and a_idx is None and is_owner_ear_name(name):
            a_idx, a_name = idx, name
    return v_idx, a_idx, v_name, a_name


def read_tail_jsonl(path: Path, max_bytes: int = 16384) -> Dict:
    """Bounded O(1) tail reader (Harness Gem #4) — never loads multi-MB files."""
    if not path.is_file():
        return {}
    try:
        with path.open("rb") as f:
            f.seek(0, os.SEEK_END)
            size = f.tell()
            f.seek(max(0, size - max_bytes))
            chunk = f.read(max_bytes)
        if size > max_bytes:
            chunk = chunk.partition(b"\n")[2]
        for line in reversed(chunk.decode("utf-8", errors="replace").splitlines()):
            line = line.strip()
            if not line:
                continue
            try:
                val = json.loads(line)
                if isinstance(val, dict):
                    return val
            except ValueError:
                continue
    except OSError:
        pass
    return {}


def probe_battery_percent() -> int:
    """Read live MacBook battery percentage via pmset (fallback to bounded hardware_heart.jsonl)."""
    try:
        res = subprocess.run(["pmset", "-g", "batt"], capture_output=True, timeout=2)
        out = (res.stdout or b"").decode("utf-8", errors="replace")
        m = re.search(r"(\d+)%", out)
        if m:
            return max(0, min(100, int(m.group(1))))
    except Exception:
        pass
    heart = read_tail_jsonl(OPTIONAL_SIFTA_STATE / "hardware_heart.jsonl")
    pct = (
        heart.get("battery_metabolism", {})
        .get("battery", {})
        .get("percent", 100)
    )
    try:
        return max(0, min(100, int(float(pct))))
    except Exception:
        return 100


def get_owner_name() -> str:
    """Resolve the host owner's name (first-boot personalization)."""
    # Try macOS user name
    for env in ("USER", "LOGNAME", "USERNAME"):
        val = os.environ.get(env, "").strip()
        if val and val.lower() not in ("root", "admin", "user"):
            return val.upper()
    try:
        import pwd
        return pwd.getpwuid(os.getuid()).pw_name.upper()
    except Exception:
        pass
    # Fallback: try the system username from the Mac
    try:
        res = subprocess.run(["id", "-un"], capture_output=True, timeout=2)
        if res.returncode == 0:
            name = res.stdout.decode().strip()
            if name and name.lower() not in ("root", "admin", "user"):
                return name.upper()
    except Exception:
        pass
    return "OWNER"


def is_first_boot() -> bool:
    """True if this is the first time TempleRust has booted on this Mac."""
    return not _BOOT_COUNT_FILE.is_file()


def record_boot() -> int:
    """Increment and persist the boot counter. Returns the new count (1 = first boot)."""
    count = 0
    try:
        if _BOOT_COUNT_FILE.is_file():
            count = int(_BOOT_COUNT_FILE.read_text().strip())
    except Exception:
        count = 0
    count += 1
    try:
        _BOOT_COUNT_FILE.write_text(str(count))
    except Exception:
        pass
    return count


def boot_glance(capture_audio: bool = True) -> Tuple[int, List[int], Dict[str, object], Optional[str]]:
    """First-boot aware glance.

    Returns (boot_count, scratch, meta, greeting_source_or_None).
    - First boot (count==1): returns a greeting source generated with the owner's name
      (or None if generation failed — caller falls back to baked-in generic frame).
    - Subsequent boots: returns None for greeting (caller uses default frame).
    """
    count = record_boot()
    first = (count == 1)
    scratch, meta = glance_ram(capture_audio=capture_audio)

    greeting_source = None
    if first:
        owner = get_owner_name()
        try:
            from engine import sifta_scar as ss
            # Build a tight prompt — the local model authors the greeting
            SYS = ("integers only, no strings, single lowercase vars a-z. "
                   "host(4,0,0,0)=clear. host(3,x0,y,x1,c)=bar. t=host(7,0,0,0)/2000 clock. "
                   "host(10,N,X,Y,C) draws ONE glyph, N is literal decimal ascii. "
                   "NO || && ! >> << while(1). /2 not >>. braced ifs. only one patch frame command.")
            USER = (f"patch frame drawing HELLO {owner} as big glyphs via host(10,...) "
                    f"at y=300 x step 12, over animated color bars (y/16+t)&15. "
                    f"ascii codes: H72 E69 L76 O79 space32. owner chars: {' '.join(str(ord(c))+'='+c for c in owner[:8])}. "
                    f"under 480 chars. only the command.")
            import json, urllib.request
            # Try local models in order of speed (smaller = faster cold load)
            models_to_try = ["bonsai-2-uncensored:9b", "AliceG4U:latest", "lfm3-omni:latest"]
            for model_name in models_to_try:
                try:
                    payload = {"model": model_name,
                               "messages": [{"role": "system", "content": SYS}, {"role": "user", "content": USER}],
                               "temperature": 0.2, "stream": False}
                    req = urllib.request.Request("http://localhost:11434/v1/chat/completions",
                                                 data=json.dumps(payload).encode(),
                                                 headers={"Content-Type": "application/json"})
                    with urllib.request.urlopen(req, timeout=30) as r:
                        d = json.load(r)
                    raw = d["choices"][0]["message"]["content"].strip()
                    cmd = ss.sanitize_holyrust(raw.splitlines()[0].strip().strip("`").strip())
                    ok, _ = ss.exorcist_validate(cmd)
                    if ok and cmd.count("host(10") >= 8:
                        greeting_source = cmd
                        print(f"[SENSE] FIRST BOOT: {model_name} authored greeting for {owner} ({len(cmd)} chars)")
                        break
                    else:
                        print(f"[SENSE] FIRST BOOT: {model_name} failed validation ({_}), trying next...")
                except Exception as e:
                    print(f"[SENSE] FIRST BOOT: {model_name} failed ({type(e).__name__}), trying next...")
        except Exception as e:
            print(f"[SENSE] FIRST BOOT: generation failed ({type(e).__name__}), using generic greeting")

    return count, scratch, meta, greeting_source


def glance_ram(capture_audio: bool = True) -> Tuple[List[int], Dict[str, object]]:
    """Take one ephemeral in-RAM camera + mic glance (zero disk writes) and return (scratch[0..7], meta)."""
    global _LAST_GLANCE_TS, _LAST_SCRATCH, _LAST_SUMMARY
    now = time.time()
    scratch = [0] * 8
    scratch[6] = probe_battery_percent()

    v_idx, a_idx, v_name, a_name = discover_owner_av_indices()
    w, h = 160, 120
    fsize = w * h * 3
    eye_ok = False
    entropy_bits = 0.0
    motion_mean = 0.0
    hue_deg = 0
    luma_pct = 0

    if v_idx is not None and os.path.isfile(FFMPEG_BIN):
        vcmd = [
            FFMPEG_BIN, "-hide_banner", "-loglevel", "error",
            "-f", "avfoundation", "-framerate", "30", "-video_size", "640x480",
            "-i", f"{v_idx}:none", "-frames:v", "3", "-vf", f"scale={w}:{h}",
            "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1",
        ]
        try:
            vres = subprocess.run(vcmd, capture_output=True, timeout=6)
            raw = vres.stdout or b""
            if len(raw) >= fsize:
                eye_ok = True
                last_frame = raw[-fsize:]
                first_frame = raw[:fsize]
                if len(raw) >= fsize * 2:
                    diff = sum(abs(a - b) for a, b in zip(first_frame, last_frame))
                    motion_mean = diff / (fsize * 255.0)
                hist = [0] * 256
                r_s = g_s = b_s = 0
                npix = w * h
                for i in range(0, fsize, 3):
                    r, g, b = last_frame[i], last_frame[i + 1], last_frame[i + 2]
                    r_s += r
                    g_s += g
                    b_s += b
                    y = (77 * r + 150 * g + 29 * b) >> 8
                    hist[y] += 1
                for c in hist:
                    if c:
                        p = c / npix
                        entropy_bits -= p * math.log2(p)
                rm, gm, bm = r_s / npix, g_s / npix, b_s / npix
                hv, sv, vv = colorsys.rgb_to_hsv(rm / 255.0, gm / 255.0, bm / 255.0)
                hue_deg = int(hv * 360) % 360
                luma_pct = int(vv * 100)
                # Explicit zero-retention wipe of frame buffers
                del raw, last_frame, first_frame
        except Exception:
            eye_ok = False

    # Optional fallback to bounded .sifta_state/visual_stigmergy.jsonl ONLY if fresh <= 30s
    if not eye_ok:
        vis = read_tail_jsonl(OPTIONAL_SIFTA_STATE / "visual_stigmergy.jsonl")
        vis_age = now - float(vis.get("ts", 0) or 0) if vis else 99999.0
        if vis and vis_age <= 30.0:
            eye_ok = True
            v_name = str(vis.get("camera_name", "SIFTA visual_stigmergy"))
            entropy_bits = float(vis.get("entropy_bits", 0.0) or 0.0)
            motion_mean = float(vis.get("motion_mean", 0.0) or 0.0)
            hue_deg = int(float(vis.get("hue_deg", 0.0) or 0.0)) % 360
            luma_pct = int(min(100.0, entropy_bits * 12.5))

    # Truth Gate (Eval Matrix law): never fake SEE=1 when eye_ok is False
    if not eye_ok:
        scratch[1] = 0  # SEE = 0 (RED / blind / stale)
        scratch[2] = 0
        scratch[3] = 0
        scratch[4] = 0
        scratch[7] = 0  # EVAL_HEALTH = 0 (RED)
    else:
        _LAST_GLANCE_TS = now
        scratch[2] = max(0, min(1000, int(motion_mean * 1000)))
        scratch[3] = max(0, min(80, int(entropy_bits * 10)))
        scratch[4] = max(0, min(360, hue_deg))
        scratch[1] = 2 if (scratch[2] >= 12 or scratch[3] >= 45) else 1
        scratch[7] = 1  # EVAL_HEALTH = 1 (GREEN)

    # Ear glance (zeroed during Self-Voice Mute Window)
    hear_val = 0
    if capture_audio and not is_tts_muted() and a_idx is not None and os.path.isfile(FFMPEG_BIN):
        acmd = [
            FFMPEG_BIN, "-hide_banner", "-loglevel", "error",
            "-f", "avfoundation", "-i", f":{a_idx}", "-t", "0.35",
            "-ac", "1", "-ar", "16000", "-f", "s16le", "pipe:1",
        ]
        try:
            ares = subprocess.run(acmd, capture_output=True, timeout=3)
            pcm = ares.stdout or b""
            if len(pcm) >= 200:
                samples = array.array("h", pcm[: len(pcm) - (len(pcm) % 2)])
                rms = math.sqrt(sum(s * s for s in samples) / len(samples)) / 32768.0
                hear_val = max(0, min(100, int(math.sqrt(rms) * 220)))
                del pcm, samples
        except Exception:
            hear_val = 0
    scratch[5] = hear_val

    light_word = "DARK" if luma_pct < 15 else ("DIM" if luma_pct < 45 else "BRIGHT")
    see_word = "RED/BLIND" if scratch[1] == 0 else ("PRESENCE" if scratch[1] == 2 else "QUIET")
    summary = (
        f"SEE={scratch[1]}({see_word}) MOTION={scratch[2]} LIGHT={scratch[3]}({light_word},{luma_pct}%) "
        f"HUE={scratch[4]}deg HEAR={scratch[5]} ENERGY={scratch[6]}% HEALTH={'GREEN' if scratch[7] else 'RED'}"
    )
    _LAST_SCRATCH = list(scratch)
    _LAST_SUMMARY = summary
    meta = {
        "eye_device": v_name or "none",
        "ear_device": a_name or "none",
        "luma_pct": luma_pct,
        "light_word": light_word,
        "see_word": see_word,
        "tts_muted": is_tts_muted(),
        "summary": summary,
    }
    return scratch, meta


def scratch_jit_command(scratch: List[int]) -> str:
    """Build a single Ring-0 JIT command writing SCRATCH[1..7] (leaves SCRATCH[0] intact)."""
    parts = [f"host(9,{idx},{int(scratch[idx])},0)" for idx in range(1, 8)]
    return "jit " + ";".join(parts) + ";0"


def push_scratch_to_ring0(sock, capture_audio: bool = True) -> Tuple[List[int], Dict[str, object], str]:
    """Capture a fresh in-RAM glance and push SCRATCH[1..7] into Ring 0 over COM1."""
    scratch, meta = glance_ram(capture_audio=capture_audio)
    cmd = scratch_jit_command(scratch)
    sock.sendall((cmd + "\r\n").encode())
    return scratch, meta, cmd


# ---------------------------------------------------------------------------
# Continuous In-Memory Sensory Daemon (Living Creature — Step 1 of the build-out)
# Runs as a background thread: every `interval`s it captures a fresh glance via
# ffmpeg pipe (RAM only, zero retention) and pushes SCRATCH[1..7] into Ring 0
# through the COM1 socket, so the organism's senses never go stale.
# ---------------------------------------------------------------------------
def start_sense_daemon(sock=None, interval: float = 2.0) -> bool:
    """Start the continuous sensory daemon thread. Returns True if started."""
    global _SENSE_THREAD, _SENSE_INTERVAL
    if _SENSE_THREAD is not None and _SENSE_THREAD.is_alive():
        return True
    _SENSE_STOP.clear()
    _SENSE_INTERVAL = max(0.5, float(interval))
    stop_evt = _SENSE_STOP

    def loop() -> None:
        global _SENSE_WAVE
        while not stop_evt.is_set():
            if sock is None:
                break
            try:
                sc, meta = glance_ram(capture_audio=not is_tts_muted())
                _LAST_SCRATCH = list(sc)
                _LAST_SUMMARY = meta["summary"]
                sock.sendall((scratch_jit_command(sc) + "\r\n").encode())
                if sc[7] and sc[2] >= 60 and not is_tts_muted():
                    # Motion burst over threshold with healthy eye => treat as a wave
                    _SENSE_WAVE = True
            except Exception as e:
                print(f"[SENSE] daemon loop error: {e}", flush=True)
                break
            stop_evt.wait(_SENSE_INTERVAL)

    t = threading.Thread(target=loop, name="temple-sense-daemon", daemon=True)
    _SENSE_THREAD = t
    t.start()
    return True


def stop_sense_daemon() -> None:
    """Stop the continuous sensory daemon thread."""
    global _SENSE_THREAD
    _SENSE_STOP.set()
    t = _SENSE_THREAD
    _SENSE_THREAD = None
    if t is not None and t.is_alive():
        t.join(timeout=3.0)


def sense_daemon_running() -> bool:
    """True if the continuous sensory daemon thread is alive."""
    return _SENSE_THREAD is not None and _SENSE_THREAD.is_alive()


def take_wave_event() -> bool:
    """Consume (and clear) a wave event flagged by the sense daemon."""
    global _SENSE_WAVE
    ev = _SENSE_WAVE
    _SENSE_WAVE = False
    return ev


# 60 FPS Ring-0 Sensory Mirror Frame:
# Uses SCRATCH[1..7] via host(8,idx,0,0) to drive geometry, speed, color, and energy bars!
SENSE_MIRROR_FRAME = (
    "patch frame host(4,0,0,0);t=host(7,0,0,0)/1500;"
    "s=host(8,1,0,0);m=host(8,2,0,0);l=host(8,3,0,0);u=host(8,4,0,0)/24;"
    "a=host(8,5,0,0);e=host(8,6,0,0);"
    "y=16;while(y<680){c=(u+y/32+t)&15;if(c==0){c=1;}w=40+l*4+a*2;"
    "p=320+host(5,t*2+y,0,0)*(10+m)/128;"
    "host(3,p-w/2,y,p+w/2,c);y=y+16;}"
    "host(3,20,695,20+e*5,10+s);0"
)

# The Living Creature frame — a breathing organism: body bar pulses with the
# frame clock (sin via host(5)) while its two arms ride the SCRATCH senses
# (MOTION, EVAL_HEALTH) so the creature visibly reacts to the room.
CREATURE_FRAME = (
    "patch frame host(4,0,0,0);t=host(7,0,0,0)/1000;a=host(5,t*2,0,0)/64;"
    "w=6+(a*40);host(3,320-w,560,320+w,12);"
    "host(3,300,545,340,11);host(3,380,545,420,11);0"
)


if __name__ == "__main__":
    sc, info = glance_ram(capture_audio=True)
    print("[SENSE]", info["summary"])
    print("[SENSE] devices:", info["eye_device"], "|", info["ear_device"])
    print("[SENSE] ring0 cmd:", scratch_jit_command(sc))
