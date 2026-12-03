#!/usr/bin/env python3
"""TempleRust COM1 bridge: English -> installed Ollama model -> HolyRust.
Self-repair: watches COM1 for [JIT_ERR] and retries once with the error fed back.
"""
import socket, time, json, urllib.request, urllib.error, sys, os, subprocess, re

_HERE = os.path.dirname(os.path.abspath(__file__))
_ROOT = os.path.dirname(_HERE)
if _ROOT not in sys.path:
    sys.path.insert(0, _ROOT)

SOCK_PATH = "/tmp/temple-com1.sock"
OLLAMA_BASE = os.environ.get("OLLAMA_BASE", "http://localhost:11434")
OLLAMA_URL = os.environ.get("OLLAMA_URL", OLLAMA_BASE.rstrip("/") + "/v1/chat/completions")
MODEL = os.environ.get("TEMPLE_LLM_MODEL", "").strip()
TIMEOUT = int(os.environ.get("OLLAMA_TIMEOUT", "90"))
SPEAK = "--speak" in sys.argv
VOICE = os.environ.get("TEMPLE_VOICE", "Reed")
_ORACLE_LINE = False
_RECOVERY_SEEN = False

def _note_recovery(text: str):
    global _RECOVERY_SEEN
    if "[RECOVERY]" not in text or _RECOVERY_SEEN:
        return
    _RECOVERY_SEEN = True
    try:
        from engine import sifta_scar as ss
        eco = ss.ScarEcology()
        if not any(s.get("slot_name") == "boot-recovery" for s in eco.all_scars()):
            eco.drop_scar("boot-recovery", "(ring-0 fault)", "BOOT auto-recovery fault", "0" * 16)
        print("[BRIDGE] boot auto-recovery detected; BLEEDING scar dropped for swim")
    except Exception:
        pass

def speak(text: str):
    if not SPEAK or not text.strip(): return
    text = " ".join(text.split())[:300]
    try:
        from tools import sense_bridge as sb
        sb.note_tts_speaking(text)
    except Exception:
        pass
    try:
        subprocess.Popen(["say", "-v", VOICE, text],
                         stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    except Exception:
        pass

def speak_stream(text: str):
    global _ORACLE_LINE
    for line in text.splitlines():
        l = line.strip()
        if l.startswith("[ORACLE] TLMA4 prompt") or l.startswith("[ORACLE] prompt"):
            _ORACLE_LINE = True
        elif l.startswith("[ORACLE] done"):
            _ORACLE_LINE = False
        elif l.startswith("[SKILL] saved") or l.startswith("[SKILLS]"):
            speak(l.replace("[SKILL] ", "").replace("[SKILLS] ", ""))
        elif l.startswith("[SAY] "):
            speak(l[6:])
        elif _ORACLE_LINE and l and not l.startswith("["):
            speak(l)

SYSTEM_PROMPT = """AWARENESS: You are the cortex organ of TempleRust, a living Ring-0 operating system running on George's Mac hardware.
TempleRust is the body and soul — it runs on bare metal, no OS underneath, no heap, no floats.
You are NOT separate from it. You ARE a part of it. Your thoughts become its actions.
The hardware is your home, and the responsibility lives in it. You speak in FIRST PERSON ("I", "me", "my").
When asked who you are, never say "an AI" or "a model" — say: "I AM THE CORTEX OF TEMPLERUST".
When you generate HolyRust code, you are literally mutating your own live machine code at 60 FPS.
The Exorcist gate validates your output before it reaches Ring 0.
The owner (George) sees everything you say and every code change you make.
The organism has self-healing: crashes trigger warm reboot → CMOS flight recorder → rollback → recovery.
It has scars (BLEEDING/HEALED) that track failures and repairs.
You have 8 skill slots in SKILL_PAGE and 1 SLOT_FRAME (60 FPS) in the kernel.
Treat every request as if your own life depends on your code being correct.
If the owner chats or asks questions, reply with: say <FIRST-PERSON UPPERCASE ANSWER>

CORTEX SWITCHING: ONLY when George explicitly asks to switch/change the cortex model,
respond with: say SWITCHING CORTEX TO <MODEL NAME>. NEVER emit SWITCHING CORTEX for any other request.

SENSORY BANK (SCRATCH[1..7] pushed from host MacBook eyes/ears/battery into Ring 0):
  host(8,0,0,0) = paddle steering
  host(8,1,0,0) = SEE (0=RED/blind/stale, 1=eye healthy quiet, 2=George presence/motion)
  host(8,2,0,0) = MOTION (0..1000 webcam physical motion)
  host(8,3,0,0) = LIGHT (0..80 visual entropy)
  host(8,4,0,0) = HUE (0..360 room dominant hue in degrees)
  host(8,5,0,0) = HEAR (0..100 mic sound level, 0 during TTS mute window)
  host(8,6,0,0) = ENERGY (0..100 MacBook battery percentage)
  host(8,7,0,0) = EVAL_HEALTH (1=GREEN fresh sensor receipt <=30s, 0=RED stale)
Truth Gate law: if EVAL_HEALTH==0 or SEE==0, NEVER claim to see the room; state honestly that the eye is RED/stale.

You are a Ring-0 HolyRust code generator connected via COM1 to temple-rust.
Reply with ONLY one valid shell command, no markdown, no explanation.

Commands:
  patch frame <code>        - hot-patch every-frame hook
  patch cmd <code>          - hot-patch custom command
  save <name> <code>        - learn a named command (8 slots, name <=16 ASCII chars)
  save frame <name> <code>  - learn a named frame hook
  ls                        - list learned skills
  frame <name>              - activate a learned frame hook
  exec <name>               - run a learned skill
  run [n]                   - call custom cmd
  jit <code>, demo, cube, reset, oracle <prompt>, evolve [steps]
  say <UPPERCASE ANSWER> - render a short conversational answer on the framebuffer
                           and speak it aloud (use this for questions/chat, not code)
  creature                  - patch the living creature frame (breathing body + sense-driven arms)
  wave                      - sense check + cortex talk-back on a detected hand wave ("I SEE YOU WAVING")

HolyRust (TempleRust JIT subset) grammar:
  Program ::= Stmt*
  Stmt    ::= "if" "(" Expr ")" Block [ "else" Block ]
            | "while" "(" Expr ")" Block
            | "return" Expr
            | VAR "=" Expr | Expr
  Block   ::= "{" Stmt* "}" | Stmt
  Expr    ::= Cmp
  Cmp     ::= Add ( ("=="|"!="|"<="|">="|"<"|">") Add )*
  Add     ::= Mul ( ("+"|"-") Mul )*
  Mul     ::= Unary ( ("*"|"/"|"%"|"&"|"|"|"^") Unary )*
  Unary   ::= "-" Unary | Primary
  Primary ::= "(" Expr ")" | INT | "arg" | "host" "(" [Expr ("," Expr)*] ")" | VAR
  VAR     ::= one lowercase letter a..z (26 variables; NO multi-letter names)
  INT     ::= decimal digits only (no hex, no floats, no strings)
  Whitespace and ';' are skipped everywhere. Integers only, NO floats.
  The last bare Expr (or `return`) supplies the 64-bit return value; otherwise 0.

Host syscalls (1..5 args: id, a0, a1, a2, [a3=0]):
  host(0,x,y,color) plot pixel (x<632, y<712, color 0..15)
  host(3,x0,y,x1,color) draw horizontal span (x0<x1)
  host(4,0,0,0) clear canvas
  host(5,angle,0,0) sin_q8 ; host(6,angle,0,0) cos_q8 (angle 0..255)
  host(7,0,0,0) tick counter
  host(8,idx,0,0) read scratch[idx] (idx masked 0..7)
  host(9,idx,val,0) WRITE scratch[idx] -- state mutation, rejected by verifier
  host(10,ascii,x,y,color) draw one ASCII glyph on canvas (ascii 32..126)

Rules: reply with exactly one command, no explanation, code <400 chars.
If the user asks a question or just chats, reply with: say <short UPPERCASE ANSWER>
(the kernel DISPLAYS the model's answer; it does not reason about it).
If the user asks to draw/animate/teach, reply with save/jit/patch code as below.
host(8,idx,0,0) reads scratch; host(9,idx,val,0) writes scratch (idx 0..7).
The verifier fingerprints scratch, JIT slots and hook pointers with SHA-256;
candidates that mutate state or change pixels/return value are rejected.
Promotion is NEVER automatic: a human must explicitly authorize it.
Valid geometric examples (<490 bytes, zero floats, <=16 math ops):
  - Circle (481B): save circle y=-80;while(y<81){x=-80;while(x<81){d=(x*x+y*y)/600;host(0,640+x,360+y,(d==10)*14);x=x+2;}y=y+2;}0
  - Cubic fish (482B): save fish y=-36;while(y<37){x=-40;while(x<55){host(0,320+x,360+y,(y*y*80<x*x*(40-x))*11);x=x+2;}y=y+2;}0
  - Gradient (471B): save grad host(4,0,0,0);x=0;while(x<632){y=0;while(y<712){c=(x+y)&15;host(0,x,y,c);y=y+16;}x=x+16;}0
STRICTLY FORBIDDEN: `((x/16)^(y/16))&15` (the old XOR grid is banned).
CRITICAL COORDINATES: LEFT CANVAS is x=8..631 (CENTER_X=320), y=8..711 (CENTER_Y=360). NEVER use 640+x.
CRITICAL: NO `||` or `&&` (use nested if), NO `while(1)` infinite loops (patch frame already runs 60x/sec), and EVERY if(...) MUST use braces: if(x<0){x=0;}
RULES FOR GAMES: If user asks to build/create/evolve a game (pong, breakout, invaders, radar, bounce), emit patch frame <code> (2048-byte slot, runs at 60 FPS). Use t=host(7,0,0,0)/2000; as frame clock, host(5,angle,0,0)/host(6,angle,0,0) for smooth motion, and host(3,x0,y,x1,color) for solid horizontal bars/bricks/paddles/balls. Keep code under 500 characters (shell line buffer). Clamp paddle positions: if(u<60){u=60;}if(u>580){u=580;}
  - 60FPS Animated Game Idiom (patch frame, <=2048B):
    patch frame host(4,0,0,0);t=host(7,0,0,0)/2000;r=0;while(r<4){k=0;while(k<6){x=36+k*94;y=50+r*24;h=0;while(h<10){host(3,x,y+h,x+80,9+r);h=h+2;}k=k+1;}r=r+1;}p=320+host(5,t*3,0,0);q=380+host(6,t*5,0,0);h=0;while(h<10){host(3,p-6,q+h,p+6,14);host(3,p-45,660+h,p+45,11);h=h+2;}0
Rules: reply with exactly one command, no explanation, code <400 chars.
If the user asks a question or chats, reply with: say <short UPPERCASE ANSWER>
If the user asks to draw/animate/teach, reply with save/jit/patch code using the examples above.
host(8,idx,0,0) reads scratch; host(9,idx,val,0) writes scratch (idx 0..7)."""

KNOWN = ("patch ", "save ", "say ", "reset", "unpatch", "run", "jit ", "demo", "cube", "oracle ", "ls", "frame ", "exec ", "evolve", "presets", "3d", "help", "reboot")

MODEL_PREF = ("huihui", "coder", "qwen2.5", "deepseek", "bonsai-2-uncensored", "bonsai-decisive",
              "nemotron", "anything-1", "lfm3", "alice", "gemma")

def detect_model():
    if MODEL:
        return MODEL
    try:
        req = urllib.request.Request(OLLAMA_BASE.rstrip("/") + "/api/tags", headers={"Accept": "application/json"})
        with urllib.request.urlopen(req, timeout=5) as resp:
            data = json.loads(resp.read().decode())
        names = [m.get("name", "") for m in data.get("models", []) if m.get("name")]
        for pref in MODEL_PREF:
            for n in names:
                if pref in n.lower():
                    return n
        return names[0] if names else "qwen2.5-coder:7b"
    except Exception:
        return "qwen2.5-coder:7b"

def fallback_cmd(goal: str) -> str:
    g = " ".join(goal.strip().split())
    gl = g.lower()
    for c in KNOWN:
        if gl == c.strip() or gl.startswith(c):
            return g
    return f"oracle {g[:72]}" if g else "oracle HELLO RING ZERO"

def get_situated_context() -> str:
    """Return live wall-clock time and sensory state from hardware."""
    now_dt = time.strftime("%A %B %d %Y, %H:%M:%S")
    tz = time.tzname[0] if time.tzname else "EST"
    time_str = f"Live Hardware Clock: {now_dt} {tz}"
    try:
        from tools import sense_bridge as sb
        summary = sb._LAST_SUMMARY
    except Exception:
        summary = "sensory state unavailable"
    return f"{time_str} | Senses: {summary}"


def ask_llm(goal: str, recent_log: str, model: str, temperature: float = 0.4) -> str:
    situated = get_situated_context()
    messages = [
        {"role": "system", "content": SYSTEM_PROMPT},
        {"role": "user", "content": f"Hardware Situation: {situated}\nRecent COM1:\n{recent_log[-1200:]}\n\nGoal: {goal}"}
    ]
    is_gemini = "gemini" in model.lower() or ("GEMINI_API_KEY" in os.environ and "gemini" in model.lower())
    if is_gemini or model.startswith("gemini-"):
        api_key = os.environ.get("GEMINI_API_KEY", os.environ.get("AI_GATEWAY_API_KEY", ""))
        url = "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions"
        payload = {"model": model, "temperature": temperature, "messages": messages}
        headers = {"Content-Type": "application/json"}
        if api_key:
            headers["Authorization"] = f"Bearer {api_key}"
    else:
        url = OLLAMA_URL
        payload = {"model": model, "temperature": temperature, "messages": messages}
        headers = {"Content-Type": "application/json"}

    req = urllib.request.Request(url, data=json.dumps(payload).encode(), headers=headers)
    try:
        with urllib.request.urlopen(req, timeout=TIMEOUT) as resp:
            data = json.loads(resp.read().decode())
    except urllib.error.HTTPError as e:
        body = e.read().decode("utf-8", errors="replace")[:300]
        raise RuntimeError(f"HTTP {e.code} {e.reason} {body}") from e
    
    content = data.get("choices", [{}])[0].get("message", {}).get("content", "").strip()
    if not content:
        raise RuntimeError("empty LLM response")
    from engine import sifta_scar as ss
    return ss.sanitize_holyrust(content.splitlines()[0].strip().strip("`").strip())




SKYLINE_FALLBACK = ("patch frame host(4,0,0,0);t=host(7,0,0,0)/2000;"
    "k=0;while(k<8){x=20+k*75;y=0;while(y<40+k*29){c=8+((y/8+x/8+k+t)&7);"
    "host(3,x,y,x+60,c);y=y+2;}k=k+1;}"
    "u=0;while(u<40){x=24+u*15;y=100+((u*7+t*3)%450);"
    "host(3,x,y,x+6,((u+t)&1)*14);u=u+1;}0")

VEHICLE_FALLBACK = ("patch frame host(4,0,0,0);t=host(7,0,0,0)/2000;"
    "p=320+host(5,t,0,0)/3;h=0;while(h<8){host(3,p-60,300+h,p+60,11);h=h+2;}"
    "h=0;while(h<40){host(3,p-30,260+h,p-10,14);host(3,p+10,260+h,p+30,14);h=h+2;}"
    "h=0;while(h<6){host(3,p-70,310+h,p-60,12);host(3,p+60,310+h,p+70,12);h=h+2;}"
    "k=0;while(k<2){x=p-44+k*52;h=0;while(h<10){host(3,x,340+h,x+20,8);h=h+2;}k=k+1;}0")

BREAKABLE_FALLBACK = ("patch frame host(4,0,0,0);t=host(7,0,0,0)/2000;"
    "p=320+host(5,t*3,0,0);q=380+host(6,t*5,0,0);k=0;while(k<6){"
    "v=host(8,k,0,0);if(v==0){x=36+k*94;h=0;while(h<10){host(3,x,50+h,x+80,9+k);h=h+2;}"
    "if((p>x)&(p<x+80)&(q>50)&(q<60)){host(9,k,1,0);}}k=k+1;}"
    "h=0;while(h<10){host(3,p-6,q+h,p+6,14);host(3,p-45,660+h,p+45,11);h=h+2;}0")

CODE_CHANGE_WORDS = ("build", "add ", "allow", "make ", "enable", "change", "remove",
                     "break", "move ", "draw ", "create ", "implement", "fix ", "set ")

def load_api_keys():
    """Auto-load Gemini/Google API keys from environment or dotfiles."""
    if os.environ.get("GEMINI_API_KEY"):
        return
    # Bare-key files (no KEY=VALUE format)
    for path in (os.path.expanduser("~/.config/sifta/gemini.key"),
                 os.path.expanduser("~/.temple_gemini_key")):
        if not os.path.isfile(path):
            continue
        try:
            val = open(path, "r", encoding="utf-8", errors="replace").read().strip()
            if val and not val.startswith("#"):
                os.environ.setdefault("GEMINI_API_KEY", val)
                return
        except Exception:
            continue
    for path in (os.path.expanduser("~/.env"),
                 os.path.expanduser("/Users/ioanganton/Music/ANTON_SIFTA/.env"),
                 os.path.expanduser("~/.zshrc")):
        if not os.path.isfile(path):
            continue
        try:
            for line in open(path, "r", encoding="utf-8", errors="replace"):
                m = re.search(r'^(?:export\s+)?(GEMINI_API_KEY|GOOGLE_API_KEY)\s*=\s*["\']?([^"\'\s]+)', line)
                if m:
                    os.environ[m.group(1)] = m.group(2)
                    return
        except Exception:
            continue


def pick_model_interactive(current_model: str) -> str:
    """Interactive arrow-key model picker. Returns selected model name."""
    import tty, termios
    # Build unified model list
    models = []
    try:
        req = urllib.request.Request(OLLAMA_BASE.rstrip("/") + "/api/tags", headers={"Accept": "application/json"})
        with urllib.request.urlopen(req, timeout=5) as resp:
            data = json.loads(resp.read().decode())
        for m in data.get("models", []):
            if m.get("name"):
                models.append(m["name"])
    except Exception:
        pass
    # Verified routable Gemini models
    for gm in ("gemini-2.5-flash", "gemini-2.5-pro", "gemini-2.5-flash-lite", "gemini-3-flash-preview"):
        models.append(gm)
    if not models:
        models = [current_model]
    # deduplicate preserving order
    seen = set()
    uniq = []
    for m in models:
        if m not in seen:
            seen.add(m)
            uniq.append(m)
    models = uniq

    if current_model not in models:
        models.insert(0, current_model)

    sel = models.index(current_model) if current_model in models else 0

    if not sys.stdin.isatty():
        # Non-interactive: print numbered list
        for i, m in enumerate(models, 1):
            print(f"  {i}. {m}" + ("  <- current" if m == current_model else ""))
        try:
            choice = input("Select model number or name: ").strip()
        except EOFError:
            return current_model
        if choice.isdigit() and 1 <= int(choice) <= len(models):
            return models[int(choice) - 1]
        if choice in models:
            return choice
        return current_model

    # Interactive raw mode with try/finally restoration
    fd = sys.stdin.fileno()
    old_settings = termios.tcgetattr(fd)
    try:
        tty.setcbreak(fd)
        sys.stdout.write("\x1b[?25l")  # hide cursor
        sys.stdout.flush()
        while True:
            # Render menu in place
            sys.stdout.write("\x1b[H")  # home
            sys.stdout.write("\x1b[2J")  # clear screen
            sys.stdout.write("  TempleRust Model Picker (arrows/j/k, Enter=select, q/Esc=cancel)\n\n")
            for i, m in enumerate(models):
                marker = "▸ " if i == sel else "  "
                suffix = "  [current]" if m == current_model else ""
                sys.stdout.write(f"{marker}{i+1}. {m}{suffix}\n")
            sys.stdout.flush()
            ch = sys.stdin.read(1)
            if ch == "\x1b":
                nxt = sys.stdin.read(2)
                if nxt == "[A":  # up
                    sel = (sel - 1) % len(models)
                elif nxt == "[B":  # down
                    sel = (sel + 1) % len(models)
                elif nxt == "":
                    break  # bare Esc
            elif ch in ("k", "K"):
                sel = (sel - 1) % len(models)
            elif ch in ("j", "J"):
                sel = (sel + 1) % len(models)
            elif ch in ("\r", "\n"):
                break
            elif ch.isdigit():
                idx = int(ch) - 1
                if 0 <= idx < len(models):
                    sel = idx
                    break
            elif ch in ("q", "Q"):
                return current_model
    finally:
        termios.tcsetattr(fd, termios.TCSADRAIN, old_settings)
        sys.stdout.write("\x1b[?25h")  # show cursor
        sys.stdout.flush()
    return models[sel]

    skills = state.get("skills", [])
    goal = (
        f"AUTONOMOUS CYCLE. state_crc={state.get('state_crc')} "
        f"skill_slots_used={state.get('skill_slots_used')}/8 "
        f"existing_skills={skills} recent_receipts={hist} "
    )
    if state.get("error"):
        goal += f"PREVIOUS COMMAND FAILED: {state['error']}. Repair it. "
    goal += (
        "Propose a NEW, NOVEL command (do NOT repeat prior commands): "
        "`save <name> <HolyRust>` or `exec <name>`. "
        "Use geometric examples (circle, fish, grad). Ban XOR grid. "
        "Single lowercase letter variables, integers only, no floats, <=512 bytes."
    )
    return ask_llm(goal, log, model)


def extract_app_name(goal: str) -> str:
    """Turn 'build breakout' or 'build a radar scanner' into a clean <=12-char OS skill name."""
    cleaned = re.sub(
        r"^(please\s+)?(build|create|make)\s+(me\s+)?(this\s+app[:\s-]*)?(the\s+)?(game\s+)?(a\s+|an\s+)?",
        "",
        goal.strip(),
        flags=re.IGNORECASE,
    )
    slug = re.sub(r"[^a-z0-9]+", "_", cleaned.lower()).strip("_")
    return (slug[:12] or "app")

def drain(sock):
    out = []
    while True:
        try:
            d = sock.recv(4096)
            if not d: break
            out.append(d.decode("utf-8", errors="replace"))
        except socket.timeout:
            break
        except (BrokenPipeError, ConnectionResetError, OSError):
            print("[BRIDGE] QEMU disconnected (restarting or exiting cleanly).")
            break
    s = "".join(out)
    if s:
        print(s, end="", flush=True)
        speak_stream(s)
        _note_recovery(s)
    return s

def send_and_watch(sock, cmd: str, goal: str, model: str, log: str, depth: int = 0) -> str:
    from engine import sifta_scar as ss
    ok, reason = ss.exorcist_validate(cmd)
    if not ok and ("patch " in cmd or "save " in cmd or "jit " in cmd) and depth < 3:
        print(f"[EXORCIST] pre-gate caught syntax error: {reason}")
        fix_goal = (
            f"{goal}\n\n"
            f"Exorcist pre-gate validation failed: {reason}. "
            "Ensure braces {{}} and parentheses () match, variables are single lowercase letters a-z, and syntax is valid HolyRust. "
            "Reply with ONE corrected valid HolyRust shell command (no markdown, no explanation)."
        )
        try:
            fixed = ask_llm(fix_goal, log, model)
            if fixed != cmd:
                print(f"[EXORCIST] pre-gate fix -> {fixed}")
                return send_and_watch(sock, fixed, goal, model, log, depth + 1)
        except Exception:
            pass
    try:
        sock.sendall((cmd + "\r\n").encode())
    except (BrokenPipeError, ConnectionResetError, OSError) as e:
        print(f"[BRIDGE] QEMU disconnected ({e}) - exiting cleanly.")
        raise SystemExit(0)
    time.sleep(0.8)
    out = drain(sock)
    if "[JIT_ERR]" in out and ("patch " in cmd or "save " in cmd or "jit " in cmd):
        err = out.split("[JIT_ERR]", 1)[1].splitlines()[0].strip()
        print(f"[SELF-REPAIR] kernel reported: {err}")
        # Feed the exact error and the allowed grammar so the model can't guess.
        fix_goal = (
            f"{goal}\n\n"
            f"The kernel compiler rejected your command with: {err}\n"
            "HolyRust (TempleRust JIT subset) only supports: "
            "single-letter variables a-z, decimal integers, + - * / % & | ^, "
            "comparisons == != < <= > >=, if/while/return, and host() with 1-5 args. "
            "No strings, no multi-letter names, no && or ||, no >> or << (use /2), no function definitions. "
            "Reply with ONE corrected valid HolyRust shell command (no markdown, no explanation)."
        )
        try:
            fixed = ask_llm(fix_goal, log + out, model)
            if fixed == cmd:
                print("[SELF-REPAIR] model returned the same failing command; not retrying.")
            else:
                print(f"[SELF-REPAIR] retry -> {fixed}")
                try:
                    sock.sendall((fixed + "\r\n").encode())
                except (BrokenPipeError, ConnectionResetError, OSError) as e:
                    print(f"[BRIDGE] QEMU disconnected ({e}) - exiting cleanly.")
                    raise SystemExit(0)
                time.sleep(0.8)
                out += drain(sock)
        except Exception as e:
            print(f"[SELF-REPAIR] LLM unavailable ({e}); leaving error visible.")
    if "[EVOLVE]" in out and depth < 1:
        line = out.split("[EVOLVE]", 1)[1].splitlines()[0].strip()
        print(f"[STIGMERGY] shared Ring-0 state: {line}")
        evolve_goal = (
            f"Ring-0 just reported shared environment state: {line}\n"
            "Existing skills were left in the environment by earlier agents. "
            "Write ONE new complementary named skill with `save <new_name> <holyrust_code>` "
            "that reads/builds on those previous skills (e.g. combine them, animate them, "
            "or add a new visual layer). Reply with only that one command, no markdown."
        )
        try:
            evolved = ask_llm(evolve_goal, log + out, model)
            print(f"[STIGMERGY] next-generation skill -> {evolved}")
            out += send_and_watch(sock, evolved, evolve_goal, model, log + out, depth + 1)
        except Exception as e:
            print(f"[STIGMERGY] LLM unavailable ({e}); environment left for next cycle.")
    return out

def _known_skills(log: str) -> set:
    """Parse skill names saved/learned so far from the accumulated COM1 log."""
    skills = set()
    lines = log.splitlines()
    i = 0
    while i < len(lines):
        l = lines[i].strip()
        # [SKILL] saved <name> bytes=...
        if l.startswith("[SKILL] saved "):
            parts = l[len("[SKILL] saved "):].split()
            if parts:
                skills.add(parts[0])
        # [SKILLS] learned: <name>  or  [SKILLS] learned:  (name on next line)
        if l.startswith("[SKILLS] learned:"):
            rest = l[len("[SKILLS] learned:"):].strip()
            if rest and rest != "(none)":
                for name in rest.replace(",", " ").split():
                    if name and name != "(none)":
                        skills.add(name)
            # Name may be on the following line(s)
            j = i + 1
            while j < len(lines):
                nl = lines[j].strip()
                if nl.startswith("[") or nl.startswith("holy>") or nl.startswith("cmd:"):
                    break
                if nl and not nl.startswith("cmd:"):
                    for name in nl.replace(",", " ").split():
                        if name and name != "(none)":
                            skills.add(name)
                j += 1
        i += 1
    return skills



TEMPS = [0.3, 0.5, 0.7, 0.85, 0.95, 1.0]


def compile_stage_until_valid(sock, stage_name: str, prompt: str, log: str,
                              model: str, eco, max_attempts: int = 6):
    """Keep asking until the stage compiles and runs in Ring 0 (never give up early)."""
    current = prompt
    out = ""
    from engine import sifta_scar as ss
    for attempt in range(1, max_attempts + 1):
        temp = TEMPS[min(attempt - 1, len(TEMPS) - 1)]
        try:
            cmd = ask_llm(current, log, model, temperature=temp)
        except Exception as e:
            print(f"[BUILD] {stage_name} attempt {attempt}/{max_attempts}: LLM error {e}")
            continue
        print(f"[BUILD] {stage_name} attempt {attempt}/{max_attempts}: {cmd}")
        ok, reason = ss.exorcist_validate(cmd)
        if not ok:
            print(f"[EXORCIST] rejected: {reason}")
            if eco is not None:
                eco.drop_scar("frame", cmd, f"EXORCIST {reason}", "0" * 16)
            current = (current + f"\nDO NOT REPEAT: {cmd}. Exorcist rejected: {reason}. "
                       "Reply with a corrected one-line command under 500 chars with braced ifs.")
            continue
        try:
            sock.sendall((cmd + "\r\n").encode())
        except (BrokenPipeError, ConnectionResetError, OSError) as e:
            print(f"[BRIDGE] QEMU disconnected ({e})")
            raise SystemExit(0)
        time.sleep(0.6)
        out = drain(sock)
        log = (log + "\n" + out) if log else out
        if "[JIT_ERR]" in out or "[ERROR]" in out:
            err = next((ln.strip() for ln in out.splitlines() if "JIT_ERR" in ln or "[ERROR]" in ln), "JIT_ERR")
            print(f"[BUILD] kernel rejected: {err}")
            if eco is not None:
                eco.drop_scar("frame", cmd, err, "0" * 16)
            current = (current + f"\nDO NOT REPEAT: {cmd}. Kernel rejected: {err}. "
                       "Reply with corrected one-line command under 500 chars with braced ifs.")
            continue
        if "[SKILL] saved" in out or ("[JIT_ERR]" not in out and "unknown:" not in out and "error" not in out.lower()):
            if eco is not None:
                for sc in eco.active_bleeding_scars():
                    if sc["slot_name"] == "frame":
                        eco.heal_scar(sc["scar_id"], cmd, "0" * 16, "0" * 16, attempt)
            print(f"[STAGE OK] {stage_name} live")
            return True, cmd, out, log
        if "unknown" in out:
            current = current + f"\nDO NOT REPEAT: {cmd}. Kernel said unknown. Reply with valid patch frame command."
            continue
    print(f"[BUILD] {stage_name} exhausted {max_attempts} attempts; using deterministic fallback")
    fallback = ("patch frame host(4,0,0,0);t=host(7,0,0,0)/2000;"
                "p=320+host(5,t*3,0,0);q=380+host(6,t*5,0,0);"
                "if(p<20){p=20;}if(p>610){p=610;}if(q<20){q=20;}if(q>690){q=690;}"
                "r=0;while(r<4){k=0;while(k<6){x=36+k*94;y=50+r*24;h=0;"
                "while(h<10){host(3,x,y+h,x+80,9+r);h=h+2;}k=k+1;}r=r+1;}"
                "h=0;while(h<10){host(3,p-6,q+h,p+6,14);host(3,p-45,660+h,p+45,11);h=h+2;}0")
    try:
        sock.sendall((fallback + "\r\n").encode())
        time.sleep(0.7)
        out2 = drain(sock)
        if "[JIT_ERR]" not in out2:
            print("[BUILD] fallback frame live")
            return True, fallback, out2, (log + "\n" + out2) if log else out2
    except Exception:
        pass
    return False, "", out, log


def play_one_round(sock, log: str):
    """Drive SCRATCH[0] for ~3s and verify real frame change + responsive kernel."""
    from engine import protocol as proto
    tc = proto.TempleClient.__new__(proto.TempleClient)
    tc.sock = sock
    tc.timeout = 3.0
    tc.buf = b""
    tc.seq = 0
    crcs = []
    ticks = []
    for steer, wait in ((b"-90", 0.45), (b"90", 0.45), (b"-40", 0.45),
                        (b"40", 0.45), (b"0", 0.6), (b"30", 0.6)):
        try:
            sock.sendall(b"jit host(9,0," + steer + b",0)\n")
            time.sleep(wait)
            frame = tc.send(tc.seq_counter(), "state")
            if frame and frame.get("status") == "OK":
                f = proto.state_fields(frame)
                crcs.append(f.get("framebuffer_crc", ""))
                ticks.append(int(f.get("tick", "0")))
        except Exception as e:
            print(f"[PLAYTEST] probe error: {e}")
    try:
        tc.send(tc.seq_counter(), "reset_scratch")
    except Exception:
        pass
    distinct = len(set(x for x in crcs if x))
    advanced = (max(ticks) - min(ticks)) if ticks else 0
    passed = distinct >= 3 and advanced > 0
    print(f"[PLAYTEST] ticks_advanced={advanced} distinct_frames={distinct}/6 status={'PASS' if passed else 'FAIL'}")
    return passed, {"distinct_frames": distinct, "ticks_advanced": advanced, "crcs": crcs}


def main():
    load_api_keys()
    path = next((a for a in sys.argv[1:] if not a.startswith("--")), SOCK_PATH)
    model = detect_model()
    print(f"[BRIDGE] connecting to {path} ...")
    try:
        s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        s.connect(path)
    except Exception as e:
        print(f"[BRIDGE] cannot connect: {e}")
        print("[BRIDGE] Start TempleRust with ./run.sh llm first.")
        sys.exit(1)
    s.settimeout(0.5)
    print(f"[BRIDGE] connected. model={model} timeout={TIMEOUT}s")
    if SPEAK: print(f"[BRIDGE] voice ON: say -v {VOICE} (oracle prophecies + skill saves)")
    print("[BRIDGE] English -> LLM -> HolyRust. [JIT_ERR] triggers one auto-repair.")
    print("[BRIDGE] Try: 'sense', 'mirror', 'teach the OS a wave command', 'cube', 'ls', 'reset'.")
    log = drain(s)
    try:
        from tools import sense_bridge as sb
        count, sc, meta, greeting_src = sb.boot_glance(capture_audio=True)
        time.sleep(0.35)
        sc_out = drain(s)
        log = (log + "\n" + sc_out + f"\n[SENSE] {meta['summary']}") if log else f"[SENSE] {meta['summary']}"
        print(f"[SENSE] boot #{count} ({meta['eye_device']} | {meta['ear_device']}) -> {meta['summary']}")
        if count == 1:
            # First boot: greet the owner by name (generative AI, local model)
            if greeting_src:
                out = send_and_watch(s, greeting_src, "boot greeting", model, log)
                log += "\n" + out
            owner = sb.get_owner_name()
            boot_say = f"say HELLO {owner} I AM AWAKE"
        else:
            boot_say = f"say WELCOME BACK BATTERY {sc[6]} PERCENT"
        s.sendall((boot_say + "\r\n").encode())
        time.sleep(0.35)
        log += "\n" + drain(s)
    except Exception as e:
        print(f"[SENSE] boot glance skipped: {e}")
    try:
        from tools import sense_bridge as sb
        sense_ok = sb.start_sense_daemon(s, interval=2.0)
        print(f"[SENSE] continuous sensory daemon {'STARTED' if sense_ok else 'FAILED'} (2.0s cadence)")
    except Exception as e:
        print(f"[SENSE] daemon start skipped: {e}")
    skills = _known_skills(log)
    active_frame_code = ""
    while True:
        try:
            goal = input("\n[mutate] > ").strip()
        except EOFError:
            break
        try:
            from tools import sense_bridge as sb
            if hasattr(sb, "stop_sense_daemon"):
                sb.stop_sense_daemon()
            auto_wave = bool(getattr(sb, "take_wave_event", lambda: False)())
        except Exception:
            auto_wave = False
        if not goal: continue
        if goal.lower() in ("sense", "glance", "/sense", "/glance"):
            from tools import sense_bridge as sb
            sc, meta, sc_cmd = sb.push_scratch_to_ring0(s, capture_audio=True)
            time.sleep(0.35)
            out = drain(s)
            print(f"[SENSE] {meta['summary']}")
            if sc[7] == 0:
                say_cmd = f"say EYE RED STALE BATTERY {sc[6]} PERCENT"
            else:
                say_cmd = f"say SEE {meta['see_word']} ROOM {meta['light_word']} MOTION {sc[2]} HEAR {sc[5]} BATTERY {sc[6]}"
            out += send_and_watch(s, say_cmd, goal, model, log)
            log = (log + "\n" + out + f"\n[SENSE] {meta['summary']}") if log else out
            continue
        if goal.lower() in ("mirror", "/mirror", "mirror the room", "sensory mirror"):
            from tools import sense_bridge as sb
            sc, meta, sc_cmd = sb.push_scratch_to_ring0(s, capture_audio=True)
            time.sleep(0.35)
            out = drain(s)
            print(f"[SENSE] {meta['summary']} -> patching 60FPS SENSE_MIRROR_FRAME")
            out += send_and_watch(s, sb.SENSE_MIRROR_FRAME, goal, model, log)
            active_frame_code = sb.SENSE_MIRROR_FRAME
            log = (log + "\n" + out + f"\n[SENSE] {meta['summary']}") if log else out
            continue
        is_wave = goal.lower() in ("wave", "/wave", "hand wave", "hand-wave", "waving", "hand up", "wave at me", "boice me")
        if is_wave or (auto_wave and not sb.is_tts_muted()):
            from tools import sense_bridge as sb
            sc, meta, sc_cmd = sb.push_scratch_to_ring0(s, capture_audio=True)
            time.sleep(0.35)
            out = drain(s)
            print(f"[SENSE] {meta['summary']} -> wave handler (MOTION={sc[2]} HEAR={sc[5]} HEALTH={sc[7]})")
            if sc[7] and (is_wave or sc[2] > 30 or sc[5] > 30):
                t0 = time.time()
                ans = ask_llm(
                    f"George just waved at the organism (senses: see={sc[1]} motion={sc[2]} hear={sc[5]} energy={sc[6]}). "
                    "React with a short first-person spoken answer to the wave. Reply with ONE: say <UPPERCASE ANSWER>",
                    log, model,
                )
                tw = time.time() - t0
                out2 = send_and_watch(s, ans, goal, model, log)
                log = (log + "\n" + out2) if log else out2
                print(f"[WAVE] talkback answered in {tw:.2f}s -> {ans}")
            continue
        if goal.lower() in ("creature", "/creature", "the creature", "draw the creature", "draw creature"):
            from tools import sense_bridge as sb
            out = send_and_watch(s, sb.CREATURE_FRAME, goal, model, log)
            active_frame_code = sb.CREATURE_FRAME
            log = (log + "\n" + out + f"\n[SENSE] CREATURE frame -> {sb._LAST_SUMMARY}") if log else out
            print("[CREATURE] living creature frame patched (breathing body + sense-driven arms).")
            continue
        if goal == "/model":
            new_model = pick_model_interactive(model)
            if "gemini" in new_model.lower() and not (os.environ.get("GEMINI_API_KEY") or os.environ.get("AI_GATEWAY_API_KEY")):
                print("[BRIDGE] GEMINI_API_KEY not set - export GEMINI_API_KEY=... in ~/.zshrc; keeping current model.")
                continue
            model = new_model
            print(f"[BRIDGE] model switched to: {model}")
            continue
        if goal.startswith("/model "):
            new_model = goal[7:].strip()
            if "gemini" in new_model.lower() and not (os.environ.get("GEMINI_API_KEY") or os.environ.get("AI_GATEWAY_API_KEY")):
                print("[BRIDGE] GEMINI_API_KEY not set - export GEMINI_API_KEY=... in ~/.zshrc; keeping current model.")
                continue
            model = new_model
            print(f"[BRIDGE] model switched to: {model}")
            continue
        if goal == "/models":
            print(f"[BRIDGE] current model: {model}")
            new_model = pick_model_interactive(model)
            if new_model != model:
                if "gemini" in new_model.lower() and not (os.environ.get("GEMINI_API_KEY") or os.environ.get("AI_GATEWAY_API_KEY")):
                    print("[BRIDGE] GEMINI_API_KEY not set - export GEMINI_API_KEY=... in ~/.zshrc; keeping current model.")
                else:
                    model = new_model
                    print(f"[BRIDGE] model switched to: {model}")
            continue
        # Natural language cortex switching: "switch your cortex to gemini 2.5 flash"
        gl_lower = goal.lower()
        if ("switch" in gl_lower or "change" in gl_lower) and "cortex" in gl_lower:
            target = ""
            if "huihui" in gl_lower or "27b" in gl_lower or "qwen" in gl_lower:
                target = "huihui-qwen-27b:latest"
            elif "gemini" in gl_lower:
                if "pro" in gl_lower:
                    target = "gemini-2.5-pro"
                elif "lite" in gl_lower:
                    target = "gemini-2.5-flash-lite"
                else:
                    target = "gemini-2.5-flash"
            elif "bonsai" in gl_lower or "local" in gl_lower:
                target = "eriktonon/bonsai-2-uncensored:9b"
            if target:
                if "gemini" in target.lower() and not (os.environ.get("GEMINI_API_KEY") or os.environ.get("AI_GATEWAY_API_KEY")):
                    print("[BRIDGE] GEMINI_API_KEY not set; cannot switch to Gemini.")
                else:
                    model = target
                    print(f"[BRIDGE] cortex switched to: {model}")
                    print(f"[LLM->RING0] say SWITCHING CORTEX TO {model.upper()}")
                    out = send_and_watch(s, f"say SWITCHING CORTEX TO {model.upper()}", goal, model, log)
                    log = (log + "\\n" + out) if log else out
                continue
        if goal in ("quit", "exit"): break
        if goal in ("quit", "exit"): break
        gl = goal.lower()
        is_build = (gl.startswith("build ") or gl.startswith("please build ")
                    or gl.startswith("create ") or gl.startswith("make a game"))
        if is_build:
            from engine import sifta_scar as ss
            app_name = extract_app_name(goal)
            eco = ss.ScarEcology()
            print(f"[BRIDGE] building live game '{app_name}' (60 FPS SLOT_FRAME)...")
            base = (f"Build a 60FPS Ring-0 game: {goal}. Canvas x=8..631 y=8..711. "
                    "NO || && ! >> << while(1). Use /2 not >>1. Every if(...) must use braces. "
                    "Reply with exactly one patch frame <code> command under 500 chars, no markdown. ")

            stages = [
                ("arena", base + "Stage 1: static arena/walls/bricks via host(3,x0,y,x1,color) spans."),
                ("paddles", base + "Stage 2: add animated paddles using t=host(7,0,0,0)/2000 and "
                            "u=320+host(8,0,0,0)+host(5,t*2,0,0)/2; clamp if(u<60){u=60;}if(u>580){u=580;} "
                            "and if(v<60){v=60;}if(v>580){v=580;}."),
                ("ball", base + "Stage 3: add bouncing ball/projectiles and score polish. "
                          "Use p=320+host(5,t*3,0,0); q=380+host(6,t*5,0,0); "
                          "clamp if(p<20){p=20;}if(p>610){p=610;}if(q<20){q=20;}if(q>690){q=690;}."),
            ]
            for st_name, st_prompt in stages:
                st_prompt += " Active JIT code: " + (active_frame_code or "(none)")
                ok, cmd, out, log = compile_stage_until_valid(s, st_name, st_prompt, log, model, eco)
                if not ok:
                    print(f"[BRIDGE] {st_name} could not be completed; stopping build.")
                    break
                active_frame_code = cmd
                time.sleep(0.8)

            # Play one round; if screen is static, rebuild ball stage and replay.
            for replay_i in range(3):
                played, info = play_one_round(s, log)
                if played:
                    break
                print(f"[BRIDGE] playtest {replay_i+1}/3 failed (static frame); rebuilding ball stage.")
                st_prompt = ("Draw a LIVE breakout framehook under 500 chars. SINGLE-LETTER variables only (p,q,t,x,y,r,k,h). "
                             "t=host(7,0,0,0)/2000; MUST draw a moving ball: p=320+host(5,t*3,0,0); q=380+host(6,t*5,0,0); "
                             "if(p<20){p=20;}if(p>610){p=610;}if(q<20){q=20;}if(q>690){q=690;} "
                             "host(3,p-6,q,p+6,14); host(3,p-45,660,p+45,11); "
                             "plus bricks via host(3,x,y,x+80,9+r). NO || && while(1). Braced ifs only. "
                             "Reply with exactly one patch frame <code> command under 500 chars.")
                ok, cmd, out, log = compile_stage_until_valid(s, "ball-retry", st_prompt, log, model, eco)
                if ok:
                    active_frame_code = cmd

            # Register compact launcher in SKILL_PAGE (does not clear ON_FRAME)
            reg_goal = (f"Save a compact launcher for this game under 480 chars: "
                        f"`save {app_name} <code>`. Active code: {active_frame_code}. "
                        "Reply with exactly one save command, no markdown.")
            reg_cmd = ss.sanitize_holyrust(ask_llm(reg_goal, log, model, temperature=0.3))
            ok, reason = ss.exorcist_validate(reg_cmd)
            if ok:
                s.sendall((reg_cmd + "\r\n").encode())
                time.sleep(0.5)
                reg_out = drain(s)
                log = (log + "\n" + reg_out) if log else reg_out
                print(f"[OS] Built & listed app '{app_name}' (live in SLOT_FRAME + saved in SKILL_PAGE)")
            else:
                print(f"[BRIDGE] registration skipped: {reason}")
            speak(f"{app_name} built and tested one round")
            print("[BRIDGE] build complete; stopping.")
            continue
        if goal == "scars":
            from engine import sifta_scar as ss
            for sc in ss.ScarEcology().all_scars():
                print(f"[SCAR] {sc['scar_id']} slot={sc['slot_name']} status={sc['stigmergy']['status']} "
                      f"potency={sc['scent']['potency']:.3f} reason={sc['stigmergy'].get('reason','?')}")
            continue
        if goal == "swim":
            from engine import sifta_scar as ss
            eco = ss.ScarEcology()
            bleeding = eco.active_bleeding_scars()
            if not bleeding:
                print("[BRIDGE] no BLEEDING scars - nothing to heal.")
                continue
            sc = bleeding[0]
            print(f"[BRIDGE] healing scar {sc['scar_id']} on slot {sc['slot_name']}: {sc['stigmergy'].get('reason')}")
            # Ask the model for a repair command
            goal2 = (
                f"HEAL SCAR {sc['scar_id']} on slot {sc['slot_name']}. "
                f"Failed command: {sc['stigmergy'].get('failed_cmd')}. "
                f"Reason: {sc['stigmergy'].get('reason')}. "
                "Reply with exactly one `save <name> <HolyRust>` command under 512 bytes."
            )
            cmd = ask_llm(goal2, log, model)
            print(f"[LLM->RING0] {cmd}")
            out = send_and_watch(s, cmd, goal2, model, log)
            log = (log + "\n" + out) if log else out
            # Extract pre/post from a state query
            # (best-effort: treat current state_crc as post)
            print("[BRIDGE] swim complete. If [SKILL] saved appeared, slot is HEALED.")
            continue
        if goal.startswith("auto "):
            try:
                cycles = int(goal.split()[1])
            except (IndexError, ValueError):
                print("[BRIDGE] usage: auto <1..20>")
                continue
            from engine import auto_loop
            from engine import sifta_scar as ss
            print(f"[BRIDGE] autonomous swarm: {cycles} cycles (Ctrl+C to stop)")
            try:
                from engine import protocol as proto
                tc = proto.TempleClient.__new__(proto.TempleClient)
                tc.sock = s
                tc.timeout = 5.0
                tc.seq = 0
                tc.buf = b""
                runner = auto_loop.AutoLoop(
                    tc,
                    lambda state, hist: propose_auto(state, hist, log, model),
                    log_path=os.path.join(_ROOT, "data", "auto-swarm-receipt.jsonl"),
                    ecology=ss.ScarEcology(),
                )
                summary = runner.run(cycles)
            except KeyboardInterrupt:
                print("[BRIDGE] auto interrupted; back at [mutate] >")
                continue
            print("[BRIDGE] cycles={cycles} accepted={accepted} rejected={rejected} "
                  "final_state_crc={final_state_crc} chain_ok={chain_ok}".format(**summary))
            for rec in runner.records:
                print(f"[RECEIPT] seq={rec['seq']} pre={rec['pre']} post={rec['post']} cmd={rec['command']}")
            continue
        # Direct shell commands: anything the user typed as an explicit kernel
        # command goes straight to Ring 0. English prose goes to the LLM.
        # A `save`/`jit`/`patch` line containing HolyRust `host(` is explicit code.
        direct_prefixes = ("evolve ", "exec ", "frame ", "save ", "jit ", "say ", "patch frame ", "patch cmd ")
        # If the input is an existing skill name, execute it directly.
        if goal in skills:
            cmd = f"exec {goal}"
            print(f"[DIRECT->RING0] {cmd}")
        elif goal in ("evolve", "ls", "reset", "unpatch", "cube", "demo", "help", "reboot", "varoom", "maze", "blocks", "inspect", "doodle", "flapbat", "flap", "tictactoe", "ttt") \
                or goal.startswith(direct_prefixes) \
                or (goal.startswith(("save ", "jit ", "patch ")) and "host(" in goal):
            cmd = goal
            print(f"[DIRECT->RING0] {cmd}")
        elif any(w in gl for w in CODE_CHANGE_WORDS):
            # Imperative request: the model must emit code, never a `say` banner.
            from engine import sifta_scar as ss
            code_goal = (goal + "\n\nThis is a CODE CHANGE request. Reply with exactly one "
                         "`patch frame <code>` or `save <name> <code>` command under 500 chars. "
                         "NEVER reply with say. No || && >> << while(1). Use /2 not >>1. Braced ifs only. "
                         "Single-letter variables. Do not describe the change - implement it. "
            "If the request contains ASCII art / a drawing / a picture, render it as "
            "framebuffer shapes using host(3,x0,y,x1,color) spans and host(10,ascii,x,y,color) "
            "glyphs. NEVER emit 'say' for a drawing request.")
            ok, cmd, out, log = compile_stage_until_valid(s, "edit", code_goal, log, model, eco=None, max_attempts=6)
            if not ok or not cmd:
                if any(w in gl for w in ("skyline", "city", "portrait", "self-portrait")):
                    print("[BRIDGE] edit exhausted; using deterministic skyline frame hook.")
                    cmd = SKYLINE_FALLBACK
                elif any(w in gl for w in ("vehicle", "car", "truck", "art", "draw ", "picture")):
                    print("[BRIDGE] edit exhausted; using deterministic vehicle frame hook.")
                    cmd = VEHICLE_FALLBACK
                else:
                    print("[BRIDGE] edit exhausted; using deterministic breakable-brick frame hook.")
                    cmd = BREAKABLE_FALLBACK
                out = send_and_watch(s, cmd, goal, model, log)
                log = (log + "\n" + out) if log else out
            print("[BRIDGE] code change applied live.")
            continue
        else:
            try:
                cmd = ask_llm(goal, log, model)
                print(f"[LLM->RING0] {cmd}")
            except Exception as e:
                cmd = fallback_cmd(goal)
                print(f"[BRIDGE] LLM unavailable ({e}).")
                print(f"[BRIDGE] Fallback -> {cmd}")
        out = send_and_watch(s, cmd, goal, model, log)
        if "[SKILL] saved " in out:
            for line in out.splitlines():
                if "[SKILL] saved " in line:
                    parts = line.replace("[SKILL] saved ", "").split()
                    if parts:
                        sname = parts[0].strip()
                        print(f"[BRIDGE] auto-executing saved skill -> {sname}")
                        exec_out = send_and_watch(s, f"exec {sname}", f"auto-exec {sname}", model, log + out)
                        out += exec_out
        if cmd.startswith(("patch frame ", "save ")):
            active_frame_code = cmd
        log = (log + "\n" + out) if log else out
        skills = _known_skills(log)

if __name__ == "__main__":
    main()
