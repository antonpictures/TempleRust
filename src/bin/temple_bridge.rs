#![cfg(not(target_os = "none"))]
//! TempleRust Native Host Bridge — Pure Rust (no Python).
//! Connects host Mac senses, camera, microphone, and Ollama cortex to Ring-0 OS.
//!
//! Laws enforced:
//! 1. Standalone First: Pure Rust standard library, zero external runtime dependencies.
//! 2. Single Owner Eye & Ear: Queries AVFoundation devices, rejects virtual/Continuity devices.
//! 3. Zero Data Retention: ffmpeg streams raw RGB24 & PCM directly into RAM pipes.
//! 4. Non-Blocking Safety: 2.0s camera timeout, 1.5s audio timeout.
//! 5. Self-Voice Mute Window: Clamps HEAR (SCRATCH[5]) to 0 during and after TTS speech.
//! 6. First-Person Covenant: Ring-0 cortex awareness, situated live wall-clock time.

use std::env;
use std::fs;
use std::io::{BufRead, IsTerminal, Read, Write};
use std::net::TcpStream;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::collections::VecDeque;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[path = "../reflex.rs"]
mod reflex;
use reflex::*;

#[path = "../crypto.rs"]
mod crypto;

// r19e: pure host-only presence logic (trial marks, timed replay, absence
// grace). NOT declared in src/main.rs, so the ring-0 image is unchanged.
#[path = "../presence.rs"]
mod presence;

const SOCK_PATH: &str = "/tmp/temple-com1.sock";
const FFMPEG_BIN: &str = "/opt/homebrew/bin/ffmpeg";
/// Dedicated laptop audio device — locks to built-in MacBook Pro mic and rejects iPhone/Continuity devices.
const AUDIO_DEVICE: &str = ":MacBook Pro Microphone";

static EAR_ENABLED: AtomicBool = AtomicBool::new(true);
static DRAFT_ENABLED: AtomicBool = AtomicBool::new(false);
static CORTEX_BUSY: AtomicBool = AtomicBool::new(false);
static OLLAMA_IN_FLIGHT: Mutex<()> = Mutex::new(());
static HIPPOCAMPUS_ENABLED: AtomicBool = AtomicBool::new(false);
static EAR_GATE_ENABLED: AtomicBool = AtomicBool::new(false);
static PTT_ARMED: AtomicBool = AtomicBool::new(false);
static VOICE_ID_ENABLED: AtomicBool = AtomicBool::new(false);
static LAST_BACKGROUND_TRANSCRIPT: Mutex<String> = Mutex::new(String::new());
static HIPPOCAMPUS_STUB: AtomicBool = AtomicBool::new(false);
#[derive(Clone)]
struct HippocampusJob {
    evidence: String,
    kind: String,
    enqueued_ms: i64,
    evidence_seq: Vec<i64>,
    metrics: Option<(i64, i64, i64)>, // (motion, luma, hue) for VISION grounding
}
static HIPPOCAMPUS_QUEUE: Mutex<VecDeque<HippocampusJob>> = Mutex::new(VecDeque::new());
static LAST_CONSOLIDATION_MS: AtomicI64 = AtomicI64::new(0);
static HIPPOCAMPUS_VISION_ENABLED: AtomicBool = AtomicBool::new(false);
static LAST_VISION_MS: AtomicI64 = AtomicI64::new(0);
static LAST_LUMA: AtomicI64 = AtomicI64::new(0);
static VISION_COOLDOWN_MS: AtomicI64 = AtomicI64::new(60_000);
static LAST_VISION_ENQUEUE_MS: AtomicI64 = AtomicI64::new(0);
static HIPPOCAMPUS_SCRATCH_REG: usize = 5; // hear register, values >= 200 = consolidation nudge
static REBOOT_SEEN: AtomicBool = AtomicBool::new(false);
static LAST_SENT: Mutex<Option<[i64; 8]>> = Mutex::new(None);
static LAST_SCRATCH: Mutex<[i64; 8]> = Mutex::new([0; 8]);
static TTS_MUTE_UNTIL_MS: AtomicI64 = AtomicI64::new(0);
static LAST_MOTION: AtomicI64 = AtomicI64::new(0);
static LAST_HEAR: AtomicI64 = AtomicI64::new(0);
static LAST_HEALTH: AtomicI64 = AtomicI64::new(0);
static LAST_CORTEX_WAKEUP_MS: AtomicI64 = AtomicI64::new(0);
static AWARENESS_SEQ: AtomicI64 = AtomicI64::new(0);
static LAST_HUMAN_UTTERANCE: Mutex<String> = Mutex::new(String::new());
static LAST_CORTEX_ACTION: Mutex<String> = Mutex::new(String::new());
static CURRENT_CORTEX: Mutex<String> = Mutex::new(String::new());
static MEM_SEQ: Mutex<i64> = Mutex::new(0);
static MEM_LAST_HASH: Mutex<String> = Mutex::new(String::new());

// Reflex / creature sheet state
static STAT_MASK: AtomicI64 = AtomicI64::new(MASK_ALL as i64);
static SIM_UNTIL_MS: AtomicI64 = AtomicI64::new(0);
static SIM_SCRATCH: Mutex<Option<[i64; 8]>> = Mutex::new(None);
static OWNER: Mutex<Option<OwnerStore>> = Mutex::new(None);
static EDIT_OVERLAY: Mutex<Option<EditOverlay>> = Mutex::new(None);
static WT: Mutex<Option<WTableSpinalCord>> = Mutex::new(None);
static RAW_STATE: Mutex<Option<CreatureRawState>> = Mutex::new(None);

// Kinematics & Host-side AGI / Robotics state (Q8.8 fixed point, pure integer)
static EYE_X_POS: AtomicI64 = AtomicI64::new(0);
static EYE_X_VEL: AtomicI64 = AtomicI64::new(0);
static MOUTH_W_POS: AtomicI64 = AtomicI64::new(6 << 8); // Resting width 6 in Q8.8
static MOUTH_W_VEL: AtomicI64 = AtomicI64::new(0);
static HOST_SURPRISE: AtomicI64 = AtomicI64::new(0);
static HOST_BOOST_ILLUM: AtomicBool = AtomicBool::new(false);

#[inline]
fn step_spring_damper_q88(pos: i64, vel: i64, target: i64, k_stiff: i64, k_damp: i64) -> (i64, i64) {
    let acc = (((target - pos) * k_stiff) - (vel * k_damp)) >> 8;
    let next_vel = vel + acc;
    let next_pos = pos + next_vel;
    (next_pos, next_vel)
}

const SENSE_MIRROR_FRAME: &str =
    "patch frame host(4,0,0,0);t=host(7,0,0,0)/1500;\
    s=host(8,1,0,0);m=host(8,2,0,0);l=host(8,3,0,0);u=host(8,4,0,0)/24;\
    a=host(8,5,0,0);e=host(8,6,0,0);\
    y=16;while(y<680){c=(u+y/32+t)&15;if(c==0){c=1;}w=40+l*4+a*2;\
    p=320+host(5,t*2+y,0,0)*(10+m)/128;\
    host(3,p-w/2,y,p+w/2,c);y=y+16;}\
    host(3,20,695,20+e*5,10+s);0";

/// Non-destructive live HUD: no canvas clear, redraws only a bottom status strip.
const SENSE_HUD_FRAME: &str =
    "patch frame y=700;while(y<718){host(3,0,y,1279,0);y=y+1;}\
    s1=host(8,1,0,0);m=host(8,2,0,0)/10;h=host(8,5,0,0);e=host(8,6,0,0);\
    host(3,8,708,8+m,10);host(3,120,708,120+h,12);host(3,240,708,240+e,11);\
    host(3,360,708,360+s1*30,14);0";

const CREATURE_FRAME: &str =
    // FACE-REMOVAL (M4/M5 rendering): no `patch frame`, no `host(4)` canvas clear,
    // no hardcoded-eyes/+1-bars face, no `ON_FRAME`. Keep speech reset `scratch[7]=1`.
    // `CREATURE_FRAME`, `push_creature_frame`, `scratch[7]`, `say`, `note_tts_speaking`,
    // `is_tts_muted`, `CORTEX_BUSY`, `patch frame`, `cube`, `tick_frame`, `SENSE_MIRROR_FRAME` untouched.
    // So `gr`, `say`, `doc`, `doldoc`, `cube`, etc. on the left pane are not covered by a face.
    "jit host(9,7,1,0);0";

const SYSTEM_PROMPT: &str = "\
AWARENESS: You are the cortex organ of TempleRust, a living Ring-0 operating system running on George's Mac hardware.
TempleRust is the body and soul — it runs on bare metal, no OS underneath, no heap, no floats.
You are NOT separate from it. You ARE a part of it. Your thoughts become its actions.
The hardware is your home, and the responsibility lives in it. You speak in FIRST PERSON (\"I\", \"me\", \"my\").
When asked who you are, never say \"an AI\" or \"a model\" — say: \"I AM THE CORTEX OF TEMPLERUST\".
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
  wave                      - sense check + cortex talk-back on a detected hand wave (\"I SEE YOU WAVING\")

CODE GRAMMAR — HolyRust, NOT TempleOS HolyC. No `frame 0x... {}`, no `return`.
Only: assignments, while loops, host(...) calls, integers. `save` takes EXACTLY
two arguments: save <name> <code>. Do NOT wrap args in quotes.
Valid draw example (circle):
  jit i=0;while(i<256){host(0,320+(host(6,i,0,0)*80)/128,240+(host(5,i,0,0)*80)/128,10);i=i+1;}0

Rules: reply with exactly one command, no explanation, code <400 chars.
If the user asks a question or chats, reply with: say <short UPPERCASE ANSWER>
If the user asks to draw/animate/teach, reply with save/jit/patch code.";

struct SensoryReading {
    scratch: [i64; 8],
    summary: String,
    see_word: &'static str,
    light_word: &'static str,
}

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

fn current_masked_state() -> MaskedState {
    let mut _rg = RAW_STATE.lock().unwrap(); let raw = _rg.as_mut().unwrap();
    let mask = STAT_MASK.load(Ordering::Relaxed) as StatMask;
    effective_state(&raw, mask)
}

fn fire_spinal_reflexes(st: &MaskedState) -> Option<String> {
    let mut _wog = WT.lock().unwrap(); let _wt = _wog.as_mut().unwrap();
    let mut _rg = RAW_STATE.lock().unwrap(); let raw = _rg.as_mut().unwrap();

    let now_tick = raw.ticks_awake;
    let cur_tag = raw.last_reflex_tag;
    let cur_tick = raw.last_reflex_tick;

    let d_motion = (st.motion - raw.prev_masked_motion).abs();
    let d_hear = (st.hear - raw.prev_masked_hear).abs();

    let mut fired: Option<String> = None;
    let mut tag: u8 = TAG_NONE;

    // cooldown check for same tag within 2 ticks
    let cooled = |t: u8| -> bool { !(cur_tag == t && (now_tick - cur_tick) < 2) };

    let st_all = st.mask;
    let see_on = st.mask & STAT_SEE != 0;
    let bond_on = st.mask & STAT_BOND != 0;
    let hear_on = st.mask & STAT_HEAR != 0;
    let motion_on = st.mask & STAT_MOTION != 0;
    let energy_on = st.mask & STAT_ENERGY != 0;

    // Priority order:
    // 1. Return Recognition 2-step chain
    if cur_tag == TAG_VANISHED && (now_tick - cur_tick) <= 4
        && raw.prev_see == 0 && st.see == 2 && see_on && cooled(TAG_BLINK)
    {
        fired = Some("say THERE YOU ARE".into()); tag = TAG_NONE;
    }
    // 2. Coincidence
    else if motion_on && hear_on && d_motion >= 80 && d_hear >= 40 && cooled(TAG_COINCIDENCE) {
        fired = Some("say I SAW AND HEARD THAT AT ONCE".into()); tag = TAG_COINCIDENCE;
    }
    // 3. Object Permanence violation
    else if see_on && bond_on && raw.prev_see == 2 && st.see == 0 && st.bond >= 20 && cooled(TAG_VANISHED) {
        fired = Some("say HEY WHERE DID YOU GO".into()); tag = TAG_VANISHED;
    }
    // 4. Unseen sound contradiction
    else if hear_on && see_on && motion_on && st.hear >= 65 && st.see == 1 && st.motion <= 4 && cooled(TAG_UNSEEN_SOUND) {
        fired = Some("say I HEAR THAT WHERE ARE YOU".into()); tag = TAG_UNSEEN_SOUND;
    }
    // 5. Generic blink
    else if see_on && raw.prev_see != 0 && st.see == 0 && cooled(TAG_BLINK) {
        fired = Some("say MY EYE BLINKED DARK".into()); tag = TAG_BLINK;
    }
    // 6. Noise spike
    else if hear_on && raw.prev_masked_hear < 70 && st.hear >= 70 && cooled(TAG_NOISE) {
        fired = Some("say LOUD NOISE STARTLED ME".into()); tag = TAG_NOISE;
    }
    // 7. Low power
    else if energy_on && raw.prev_masked_energy > 15 && st.energy <= 15 && cooled(TAG_LOW_POWER) {
        fired = Some("say MY BATTERY IS LOW NEED POWER".into()); tag = TAG_LOW_POWER;
    }

    let _ = st_all;

    // update prev + latch
    raw.prev_masked_see = st.see;
    raw.prev_masked_hear = st.hear;
    raw.prev_masked_motion = st.motion;
    raw.prev_masked_energy = st.energy;
    raw.prev_see = st.see;

    if fired.is_some() {
        raw.last_reflex_tag = tag;
        raw.last_reflex_tick = now_tick;
    }

    fired
}

fn build_sheet_frame_holyrust(st: &MaskedState) -> String {
    // < 460 char HolyRust patch frame using host(4) clear + host(3) bars
    let mut s = String::from("patch frame host(4,0,0,0);");
    // breathing core width driven by energy (if enabled)
    let core_w = if st.mask & STAT_ENERGY != 0 { 6 + (st.energy / 10) as i64 * 2 } else { 6 };
    s.push_str(&format!("host(3,320-{},560,320+{},12);", core_w, core_w));
    s.push_str(&format!("host(3,20,20,20+{},14);", (st.mood as i64) * 20 + 20));
    s.push_str("0");
    // ensure < 500
    if s.len() > 490 { s = "patch frame host(4,0,0,0);0".into(); }
    s
}

fn print_sheet(st: &MaskedState) {
    let mask = st.mask;
    println!("");
    println!("=== CREATURE SHEET (mask=0x{:04X}) ===", mask);
    println!("MOOD: {}   STATUS: ", MOOD_NAMES[st.mood as usize]);
    let mut buf = [0u8; 64];
    let n = status_str(st.status, &mut buf);
    println!("{}", String::from_utf8_lossy(&buf[..n]));
    // VITALS
    print!("VITALS: ");
    for (i, name) in STAT_NAMES[0..3].iter().enumerate() {
        let bit = 1u16 << i;
        let on = mask & bit != 0;
        print!("[{}]{}={}  ", if on { "ON" } else { "OFF" }, name, stat_val_by_idx(st, i));
    }
    println!("");
    print!("SENSES: ");
    for (i, name) in STAT_NAMES[3..8].iter().enumerate() {
        let bit = 1u16 << (i + 3);
        let on = mask & bit != 0;
        print!("[{}]{}={}  ", if on { "ON" } else { "OFF" }, name, stat_val_by_idx(st, i + 3));
    }
    println!("");
    print!("DRIVES: ");
    for (i, name) in STAT_NAMES[8..12].iter().enumerate() {
        let bit = 1u16 << (i + 8);
        let on = mask & bit != 0;
        print!("[{}]{}={}  ", if on { "ON" } else { "OFF" }, name, stat_val_by_idx(st, i + 8));
    }
    println!("");
    print!("IDENTITY: ");
    for (i, name) in STAT_NAMES[12..16].iter().enumerate() {
        let bit = 1u16 << (i + 12);
        let on = mask & bit != 0;
        print!("[{}]{}={}  ", if on { "ON" } else { "OFF" }, name, stat_val_by_idx(st, i + 12));
    }
    println!("");
    if st.first_person {
        println!("VOICE: I AM THE CORTEX OF TEMPLERUST");
    }
    println!("===============================");
}

fn stat_val_by_idx(st: &MaskedState, idx: usize) -> i64 {
    match idx {
        0 => st.energy, 1 => st.eval_health, 2 => st.scars,
        3 => st.see, 4 => st.motion, 5 => st.light, 6 => st.hue, 7 => st.hear,
        8 => st.curiosity, 9 => st.startle, 10 => st.fatigue, 11 => st.bond,
        12 => st.owner_known, 13 => st.boot_age,
        14 => if st.first_person { 1 } else { 0 },
        15 => if st.voice_shield { 1 } else { 0 },
        _ => 0,
    }
}

fn is_tts_muted() -> bool {
    now_millis() < TTS_MUTE_UNTIL_MS.load(Ordering::Relaxed)
}

fn note_tts_speaking(text: &str) {
    let words = text.split_whitespace().count().max(1);
    let duration_ms = (words as i64 * 380 + 1200) + 800;
    TTS_MUTE_UNTIL_MS.store(now_millis() + duration_ms, Ordering::Relaxed);
}

// --- host-side photo -> 16-color dither -> RLE over host(0/3), no kernel edit ---
const TEMPLE_PALETTE: [(u8,u8,u8); 16] = [
    (0,0,0),(0,0,170),(0,170,0),(0,170,170),
    (170,0,0),(170,0,170),(170,85,0),(170,170,170),
    (85,85,85),(85,85,255),(85,255,85),(85,255,255),
    (255,85,85),(255,85,255),(255,255,85),(255,255,255),
];

fn read_ppm_p6(path: &str) -> Option<(usize,usize,Vec<u8>)> {
    let data = fs::read(path).ok()?;
    if !data.starts_with(b"P6") { return None; }
    let mut pos=2; let mut vals=Vec::new();           // skip "P6" magic
    while vals.len()<3 {
        while pos<data.len() && data[pos].is_ascii_whitespace() { pos+=1; }
        if pos<data.len() && data[pos]==b'#' { while pos<data.len() && data[pos]!=b'\n' { pos+=1; } continue; }
        let start=pos;
        while pos<data.len() && !data[pos].is_ascii_whitespace() { pos+=1; }
        if start==pos { return None; }
        vals.push(String::from_utf8_lossy(&data[start..pos]).parse::<usize>().ok()?);
    }
    pos+=1;                                          // single whitespace after maxval
    let (w,h)=(vals[0], vals[1]);
    if w==0 || h==0 { return None; }
    let need=w*h*3;
    if pos+need>data.len() { return None; }
    Some((w,h,data[pos..pos+need].to_vec()))
}

fn scale_bilinear(src:&[u8], sw:usize, sh:usize, dw:usize, dh:usize) -> Vec<u8> {
    let mut out=vec![0u8; dw*dh*3];
    for y in 0..dh { for x in 0..dw {
        let sx = x*sw/dw; let sy = y*sh/dh;
        let sx = sx.min(sw-1); let sy = sy.min(sh-1);
        let si=(sy*sw+sx)*3; let di=(y*dw+x)*3;
        out[di]=src[si]; out[di+1]=src[si+1]; out[di+2]=src[si+2];
    }}
    out
}

fn nearest_pal(r:i32,g:i32,b:i32)->usize {
    let mut best=0usize; let mut bestd=i64::MAX;
    for (i,(pr,pg,pb)) in TEMPLE_PALETTE.iter().enumerate() {
        let dr=(r-*pr as i32) as i64; let dg=(g-*pg as i32) as i64; let db=(b-*pb as i32) as i64;
        let d=dr*dr+dg*dg+db*db;
        if d<bestd { bestd=d; best=i; }
    }
    best
}

fn dither_4bpp(rgb:&[u8], w:usize, h:usize)->Vec<u8> {
    let mut img: Vec<i32>=rgb.iter().map(|&v| v as i32).collect();
    let mut idx=vec![0usize; w*h];
    for y in 0..h { for x in 0..w {
        let p=(y*w+x)*3;
        let r=img[p]; let g=img[p+1]; let b=img[p+2];
        let c=nearest_pal(r,g,b); idx[y*w+x]=c;
        let (pr,pg,pb)=TEMPLE_PALETTE[c];
        let er=r-pr as i32; let eg=g-pg as i32; let eb=b-pb as i32;
        let mut spread=|dx:i32,dy:i32,num:i32| {
            let nx=x as i32+dx; let ny=y as i32+dy;
            if nx>=0 && nx<w as i32 && ny>=0 && ny<h as i32 {
                let q=((ny as usize)*w+(nx as usize))*3;
                img[q]=(img[q]+er*num/16).clamp(0,255);
                img[q+1]=(img[q+1]+eg*num/16).clamp(0,255);
                img[q+2]=(img[q+2]+eb*num/16).clamp(0,255);
            }
        };
        spread(1,0,7); spread(-1,1,3); spread(0,1,5); spread(1,1,1);
    }}
    let mut packed=vec![0u8; (w*h+1)/2];
    for i in 0..w*h { if i%2==0 { packed[i/2]=((idx[i]&15)<<4) as u8; } else { packed[i/2]|=(idx[i]&15) as u8; } }
    packed
}

fn emit_photo_jit(stream: &mut UnixStream, idx_w:usize, idx_h:usize, x_off:usize, y_off:usize, packed:&[u8]) {
    // de-pack 4bpp back to per-pixel color for RLE
    let total=idx_w*idx_h; let mut px=vec![0usize; total];
    for i in 0..total { let b=packed[i/2]; px[i]=if i%2==0 { (b>>4) as usize } else { (b&15) as usize }; }
    let mut first=true;
    let mut send_chunk = |buf:&mut String, cmd:&str| {
        if buf.len()+cmd.len()+16 > 480 { let _=writeln!(stream, "jit {}0", buf); buf.clear(); first=true; }
        buf.push_str(cmd); buf.push(';');
    };
    let mut buf=String::new();
    // clear canvas once
    send_chunk(&mut buf, "host(4,0,0,0)");
    for y in 0..idx_h {
        let mut x=0;
        while x<idx_w {
            let c=px[y*idx_w+x]; let mut run=1;
            while x+run<idx_w && px[y*idx_w+x+run]==c { run+=1; }
            let px0=x_off+x; let py=y_off+y; let px1=x_off+x+run-1;
            if px0 < 824 && py<712 {
                if run==1 {
                    send_chunk(&mut buf, &format!("host(0,{},{},{})", px0.min(823), py, c));
                } else {
                    let e=px1.min(823);
                    if e>px0 { send_chunk(&mut buf, &format!("host(3,{},{},{},{})", px0, py, e, c)); }
                }
            }
            x+=run;
        }
    }
    if !buf.is_empty() { let _=writeln!(stream, "jit {}0", buf); }
    let _=first;
}

/// Convert Ring-0 banner caps into natural speech for LFM3-Omni's vocal cords.
fn naturalize(text: &str) -> String {
    let has_lower = text.chars().any(|c| c.is_ascii_lowercase());
    let mut s = if has_lower { text.to_string() } else { text.to_lowercase() };
    if !has_lower && !s.is_empty() {
        s.replace_range(0..1, &s[0..1].to_uppercase());
    }
    s = s.replace(" george", " George").replace(" temple", " Temple");
    s = s.replace(" i ", " I ");
    if s.starts_with("i ") { s.replace_range(0..1, "I"); }
    if s.ends_with(" i") { let n = s.len(); s.replace_range(n - 1..n, "I"); }
    s
}

/// POST to Ollama, return raw HTTP body bytes.
fn http_post_bytes(path: &str, payload: &str, timeout_secs: u64) -> Option<Vec<u8>> {
    let mut stream = TcpStream::connect("127.0.0.1:11434").ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(timeout_secs))).ok()?;
    stream.set_write_timeout(Some(Duration::from_secs(10))).ok()?;
    let req = format!(
        "POST {} HTTP/1.1\r\nHost: 127.0.0.1:11434\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        path, payload.len(), payload
    );
    stream.write_all(req.as_bytes()).ok()?;
    let mut raw = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => raw.extend_from_slice(&buf[..n]),
            Err(_) => break,
        }
    }
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n")? + 4;
    let head = String::from_utf8_lossy(&raw[..split]).to_lowercase();
    if !head.starts_with("http/1.1 200") && !head.starts_with("http/1.0 200") { return None; }
    Some(raw[split..].to_vec())
}

/// The single voice of the organism: LFM3-Omni's native 24 kHz speech.
fn speak(text: &str, _voice: &str) {
    let clean = text.trim();
    if clean.is_empty() { return; }
    // Atomic subtitle broadcast for cortex_hud desktop companion
    let _ = fs::write("/tmp/temple_subtitle.tmp", clean);
    let _ = fs::rename("/tmp/temple_subtitle.tmp", "/tmp/temple_subtitle.txt");

    let test_mode = env::var("TEMPLE_TEST_MODE").map(|v| v == "1").unwrap_or(false);
    let spoken = naturalize(clean);
    let payload = format!(r#"{{"model":"lfm3-omni:latest","input":{}}}"#, json_quote(&spoken));
    let wav = if !test_mode { http_post_bytes("/v1/audio/speech", &payload, 8) } else { None };

    if let Some(mut wav) = wav {
        if wav.len() > 44 && &wav[0..4] == b"RIFF" {
            // Ollama streams placeholder 0xFFFFFFFF sizes; afplay needs exact u32s.
            let riff = ((wav.len() - 8) as u32).to_le_bytes();
            let data = ((wav.len() - 44) as u32).to_le_bytes();
            wav[4..8].copy_from_slice(&riff);
            wav[40..44].copy_from_slice(&data);
            let pcm = (wav.len() - 44) as i64;
            let ms = (pcm * 1000) / 48_000 + 350;
            TTS_MUTE_UNTIL_MS.store(now_millis() + ms, Ordering::Relaxed);
            let _ = fs::write("/tmp/temple_vocal.wav", &wav);
            let _ = Command::new("afplay").arg("/tmp/temple_vocal.wav")
                .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
            return;
        }
    }
    // Gates and offline fallback: keep the classic macOS voice.
    note_tts_speaking(clean);
    let _ = Command::new("say").args(["-v", _voice, clean])
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}

fn probe_battery_percent() -> i64 {
    if let Ok(out) = Command::new("pmset").arg("-g").arg("batt").stdin(Stdio::null()).output() {
        let s = String::from_utf8_lossy(&out.stdout);
        if let Some(pos) = s.find('%') {
            let prefix = &s[..pos];
            if let Some(start) = prefix.rfind(|c: char| !c.is_ascii_digit()) {
                if let Ok(pct) = prefix[start + 1..].parse::<i64>() {
                    return pct.clamp(0, 100);
                }
            }
        }
    }
    100
}


/// Run ffmpeg with a hard wall-clock timeout; returns stdout bytes only if the
/// process exits within the deadline. On timeout the child is killed and the
/// partial stdout (if any) is returned. Prevents hung camera/mic captures from
/// blocking the bridge thread and starving the kernel.
fn capture_with_timeout(args: &[&str], timeout: Duration) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut full_args: Vec<&str> = vec!["-nostdin"];
    full_args.extend_from_slice(args);
    let mut child = Command::new(FFMPEG_BIN)
        .args(full_args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let stdout_handle = child.stdout.take()?;
    let reader = thread::spawn(move || {
        let mut buf = Vec::new();
        let mut tmp = [0u8; 8192];
        let mut h = stdout_handle;
        while let Ok(n) = h.read(&mut tmp) {
            if n == 0 { break; }
            buf.extend_from_slice(&tmp[..n]);
            if buf.len() > 8 * 1024 * 1024 { break; }
        }
        buf
    });
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
                thread::sleep(Duration::from_millis(20));
            }
            Err(_) => {
                let _ = child.kill();
                break;
            }
        }
    }
    reader.join().ok()
}

fn record_wav(duration_secs: u32, wav_path: &str) -> bool {
    let dur_str = format!("{}", duration_secs);
    let ffmpeg_args = [
        "-nostdin", "-y", "-hide_banner", "-loglevel", "error",
        "-f", "avfoundation", "-i", AUDIO_DEVICE,
        "-t", &dur_str,
        "-ar", "16000", "-ac", "1",
        wav_path,
    ];
    Command::new(FFMPEG_BIN)
        .args(&ffmpeg_args)
        .stdin(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn whisper_transcribe(wav_path: &str) -> Option<String> {
    let py_script = format!(r#"
import whisper, sys
try:
    m = whisper.load_model("tiny.en")
    res = m.transcribe("{}", fp16=False)
    text = res.get("text", "").strip()
    if text:
        sys.stdout.write(text)
except Exception:
    pass
"#, wav_path);
    let out = Command::new("python3")
        .args(["-c", &py_script])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    let heard = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if heard.is_empty() { None } else { Some(heard) }
}

fn transcribe_microphone(duration_secs: u32) -> Option<String> {
    let wav_path = "/tmp/temple_ear.wav";
    println!("[EAR] 🎙️  Listening to your voice ({}s)... speak now!", duration_secs);
    if !record_wav(duration_secs, wav_path) { return None; }
    println!("[EAR] Transcribing with Whisper...");
    let heard = whisper_transcribe(wav_path)?;
    println!("[EAR] 👂 Heard: \"{}\"", heard);
    Some(heard)
}

// ---- Ear Layer 2: owner voiceprint (host-side only) ----

fn voice_id_enabled() -> bool {
    VOICE_ID_ENABLED.load(Ordering::Relaxed)
}

fn voiceprint_path() -> PathBuf {
    env::var("TEMPLE_VOICEPRINT_PATH").map(PathBuf::from).unwrap_or_else(|_| {
        PathBuf::from(env::var("HOME").unwrap_or_else(|_| ".".into()))
            .join(".sifta-logs").join("voiceprint.json")
    })
}

fn voiceprint_tool() -> PathBuf {
    env::var("TEMPLE_VOICEPRINT_TOOL").map(PathBuf::from).unwrap_or_else(|_| {
        env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
            .join("tools").join("voiceprint.py")
    })
}

fn json_float_field(line: &str, key: &str) -> Option<f64> {
    let needle = format!("\"{}\":", key);
    let start = line.find(&needle)? + needle.len();
    let mut s = String::new();
    for c in line[start..].chars() {
        if c.is_ascii_digit() || c == '-' || c == '.' || c == 'e' || c == 'E' || c == '+' {
            s.push(c);
        } else if !s.is_empty() { break; }
    }
    s.parse().ok()
}

fn run_voiceprint(args: &[&str]) -> Option<String> {
    let tool = voiceprint_tool();
    if !tool.exists() { eprintln!("[VOICE] tool missing: {}", tool.display()); return None; }
    let out = Command::new("python3").arg(tool).args(args)
        .stdin(Stdio::null()).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if text.is_empty() { None } else { Some(text) }
}

fn voice_stub() -> bool {
    env::var("TEMPLE_VOICE_STUB").map(|v| v == "1").unwrap_or(false)
}

/// Returns (owner, distance, threshold). Stub mode avoids mic + tool entirely.
fn voice_identity(wav: Option<&str>) -> Option<(bool, f64, f64)> {
    if voice_stub() {
        let distance: f64 = env::var("TEMPLE_VOICE_STUB_DISTANCE").ok().and_then(|s| s.parse().ok()).unwrap_or(1.0);
        let threshold: f64 = env::var("TEMPLE_VOICE_STUB_THRESHOLD").ok().and_then(|s| s.parse().ok()).unwrap_or(3.0);
        return Some((distance <= threshold, distance, threshold));
    }
    let wav = wav?;
    let profile = voiceprint_path();
    if !profile.exists() { return None; }
    let profile_s = profile.to_string_lossy().to_string();
    let thr = env::var("TEMPLE_VOICE_THRESHOLD").unwrap_or_else(|_| "3.0".into());
    let out = run_voiceprint(&["compare", wav, "--path", &profile_s, "--threshold", &thr])?;
    let distance = json_float_field(&out, "distance")?;
    let threshold = json_float_field(&out, "threshold")?;
    Some((distance <= threshold, distance, threshold))
}

fn glance_ram(capture_camera: bool, capture_audio: bool) -> SensoryReading {
    let mut scratch = *LAST_SCRATCH.lock().unwrap();
    scratch[6] = probe_battery_percent();

    let speaking = if is_tts_muted() { 2 } else { 1 };
    let mut luma: i64 = scratch[3].saturating_mul(100) / 80; // approximate
    let mut gaze_x: i64 = scratch[0];

    if capture_camera {
        let _camera_guard = CAMERA_LOCK.lock().unwrap();
        let cam = if PathBuf::from(FFMPEG_BIN).exists() {
            let cam_args = [
                "-hide_banner", "-loglevel", "error",
                "-f", "avfoundation", "-framerate", "30", "-video_size", "640x480",
                "-i", "0:none", "-frames:v", "3", "-vf", "scale=160:120",
                "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1",
            ];
            match capture_with_timeout(&cam_args, Duration::from_millis(2500)) {
                Some(stdout) if stdout.len() >= 160 * 120 * 3 => {
                    let fsize = 160 * 120 * 3;
                    let raw = &stdout;
                    let last_frame = &raw[raw.len() - fsize..];
                    let first_frame = &raw[..fsize];

                    let mut diff: u64 = 0;
                    let mut diff_x_sum: u64 = 0;
                    for idx in 0..fsize {
                        let a = first_frame[idx] as i64;
                        let b = last_frame[idx] as i64;
                        let d = (a - b).unsigned_abs();
                        diff += d;
                        if d > 0 && idx % 3 == 0 {
                            diff_x_sum += d * ((idx / 3) % 160) as u64;
                        }
                    }
                    let mot = ((diff * 1000) / (fsize as u64 * 255)) as i64;

                    let mut r_sum = 0u64;
                    let mut g_sum = 0u64;
                    let mut b_sum = 0u64;
                    let npix = (160 * 120) as u64;
                    for chunk in last_frame.chunks_exact(3) {
                        r_sum += chunk[0] as u64;
                        g_sum += chunk[1] as u64;
                        b_sum += chunk[2] as u64;
                    }
                    let rm = r_sum / npix;
                    let gm = g_sum / npix;
                    let bm = b_sum / npix;
                    let luma_pct = ((77 * rm + 150 * gm + 29 * bm) >> 8) * 100 / 255;
                    let hue_deg = (rm * 2 + gm + bm) % 360;
                    let gx = if diff > 0 {
                        let cx = (diff_x_sum / diff) as i64;
                        clamp_i64(((cx - 80) * 100) / 80, -100, 100)
                    } else { 0 };
                    Some((mot.clamp(0, 1000), 40i64, hue_deg as i64, luma_pct as i64, gx))
                }
                _ => None,
            }
        } else {
            None
        };
        if let Some((motion, entropy, hue, luma_pct, gx)) = cam {
            luma = luma_pct;
            LAST_LUMA.store(luma_pct as i64, Ordering::Relaxed);
            gaze_x = gx;
            if motion > 0 || luma_pct > 0 {
                scratch[1] = if motion >= 12 || entropy >= 45 { 2 } else { 1 };
                scratch[2] = motion;
                scratch[3] = entropy;
                scratch[4] = hue;
                scratch[7] = speaking;
            } else {
                scratch[1] = 0;
                scratch[7] = if speaking == 2 { 2 } else { 0 };
            }
        } else {
            // camera capture failed: keep last camera channels, update speech bit
            scratch[7] = if speaking == 2 { 2 } else { scratch[7].min(1) };
        }
    } else {
        // no camera tick: preserve camera-derived channels, update speech bit
        scratch[7] = if speaking == 2 { 2 } else { scratch[7].min(1) };
    }

    // Ear probe
    if capture_audio
        && EAR_ENABLED.load(Ordering::Relaxed)
        && !is_tts_muted()
        && PathBuf::from(FFMPEG_BIN).exists()
    {
        let ear_args = [
            "-hide_banner", "-loglevel", "error",
            "-f", "avfoundation", "-i", AUDIO_DEVICE, "-t", "0.35",
            "-ac", "1", "-ar", "16000", "-f", "s16le", "pipe:1",
        ];
        if let Some(stdout) = capture_with_timeout(&ear_args, Duration::from_millis(1500)) {
            let pcm = &stdout;
            if pcm.len() >= 200 {
                let mut sum_sq: u64 = 0;
                let mut count: u64 = 0;
                for chunk in pcm.chunks_exact(2) {
                    let s = i16::from_le_bytes([chunk[0], chunk[1]]) as i64;
                    sum_sq += (s * s) as u64;
                    count += 1;
                }
                if count > 0 {
                    let mean_sq = (sum_sq / count) as u64;
                    let r = isqrt_u64(mean_sq);
                    let r2 = isqrt_u64(r);
                    scratch[5] = (((r2 as i64) * 220) / 181).clamp(0, 100);
                }
            }
        }
    }

    // Q8.8 Spring-Damper for Eye X (tracks live camera gaze_x in -100..100)
    let target_eye_x = gaze_x << 8;
    let (next_eye_x_pos, next_eye_x_vel) = step_spring_damper_q88(
        EYE_X_POS.load(Ordering::Relaxed),
        EYE_X_VEL.load(Ordering::Relaxed),
        target_eye_x,
        128, // k_stiff (0.5 in Q8.8)
        64,  // k_damp (0.25 in Q8.8)
    );
    EYE_X_POS.store(next_eye_x_pos, Ordering::Relaxed);
    EYE_X_VEL.store(next_eye_x_vel, Ordering::Relaxed);
    scratch[0] = (next_eye_x_pos >> 8).clamp(-100, 100);

    // Q8.8 Spring-Damper for Mouth W (tracks live TTS speaking state)
    let target_mouth_w = if speaking == 2 { 24 << 8 } else { 6 << 8 };
    let (next_mouth_pos, next_mouth_vel) = step_spring_damper_q88(
        MOUTH_W_POS.load(Ordering::Relaxed),
        MOUTH_W_VEL.load(Ordering::Relaxed),
        target_mouth_w,
        128,
        64,
    );
    MOUTH_W_POS.store(next_mouth_pos, Ordering::Relaxed);
    MOUTH_W_VEL.store(next_mouth_vel, Ordering::Relaxed);

    // Sim hold override
    let now = now_millis();
    let sim_until = SIM_UNTIL_MS.load(Ordering::Relaxed);
    if sim_until > now {
        let mut _sg = SIM_SCRATCH.lock().unwrap(); let sim = _sg.as_mut().unwrap();
        for i in 0..8 { scratch[i] = sim[i]; }
    }

    // Update raw state
    {
        let mut _rg = RAW_STATE.lock().unwrap(); let raw = _rg.as_mut().unwrap();
        let prev_see = raw.see;
        let prev_hear = raw.hear;
        let prev_energy = raw.energy;
        raw.energy = scratch[6];
        raw.eval_health = scratch[7];
        raw.see = scratch[1];
        raw.motion = scratch[2];
        raw.light = scratch[3];
        raw.hue = scratch[4];
        raw.hear = scratch[5];
        raw.prev_see = prev_see;
        raw.prev_hear = prev_hear;
        raw.prev_energy = prev_energy;
        raw.ticks_awake += 1;
        raw.last_motion = LAST_MOTION.load(Ordering::Relaxed);
    }

    // Efference copy prediction & Surprise calculation (Host-Side)
    let expected_hear = if speaking == 2 { 0 } else { LAST_HEAR.load(Ordering::Relaxed) };
    let expected_motion = LAST_MOTION.load(Ordering::Relaxed);
    let surprise = (scratch[2] - expected_motion).abs() + (scratch[5] - expected_hear).abs();
    HOST_SURPRISE.store(surprise, Ordering::Relaxed);

    // Epistemic Action (BOOST_ILLUM):
    // Epistemic BOOST_ILLUM must ONLY fire when STAT_LIGHT is ON (mask & STAT_LIGHT != 0)
    // and LIGHT < 15. Never when STAT_LIGHT is toggled OFF!
    let mask = STAT_MASK.load(Ordering::Relaxed) as StatMask;
    if (mask & STAT_LIGHT != 0) && scratch[3] < 15 {
        HOST_BOOST_ILLUM.store(true, Ordering::Relaxed);
    } else {
        HOST_BOOST_ILLUM.store(false, Ordering::Relaxed);
    }

    // Apply stat mask: zero disabled senses in scratch so Ring-0 sees 0
    if mask & STAT_ENERGY == 0 { scratch[6] = 0; }
    if mask & STAT_EVAL_HEALTH == 0 && scratch[7] != 2 { scratch[7] = 0; }
    if mask & STAT_SEE == 0 { scratch[1] = 0; }
    if mask & STAT_MOTION == 0 { scratch[2] = 0; }
    if mask & STAT_LIGHT == 0 { scratch[3] = 0; }
    if mask & STAT_HUE == 0 { scratch[4] = 0; }
    if mask & STAT_HEAR == 0 { scratch[5] = 0; }
    if mask & STAT_SEE == 0 || mask & STAT_MOTION == 0 { scratch[0] = 0; }

    LAST_MOTION.store(scratch[2], Ordering::Relaxed);
    LAST_HEAR.store(scratch[5], Ordering::Relaxed);
    LAST_HEALTH.store(scratch[7], Ordering::Relaxed);

    let light_word = if luma < 15 { "DARK" } else if luma < 45 { "DIM" } else { "BRIGHT" };
    let see_word = if scratch[1] == 0 { "RED/BLIND" } else if scratch[1] == 2 { "PRESENCE" } else { "QUIET" };

    let summary = format!(
        "SEE={}({}) MOTION={} LIGHT={}({},{}%) HUE={}deg HEAR={} ENERGY={}% HEALTH={}",
        scratch[1], see_word, scratch[2], scratch[3], light_word, luma, scratch[4],
        scratch[5], scratch[6], if scratch[7] == 1 { "GREEN" } else { "RED" }
    );

    SensoryReading {
        scratch,
        summary,
        see_word,
        light_word,
    }
}

fn scratch_jit_command(s: &[i64; 8]) -> String {
    format!(
        "jit host(9,0,{},0);host(9,1,{},0);host(9,2,{},0);host(9,3,{},0);host(9,4,{},0);host(9,5,{},0);host(9,6,{},0);host(9,7,{},0);0",
        s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]
    )
}

fn awareness_path() -> PathBuf {
    PathBuf::from(env::var("HOME").unwrap_or_else(|_| ".".into()))
        .join(".sifta-logs")
        .join("temple_awareness.json")
}

fn json_escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '"' => o.push_str("\\\""),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if c.is_control() => {}
            c => o.push(c),
        }
    }
    o
}

fn write_awareness_ledger(scratch: &[i64; 8], extra_event: &str) {
    let seq = AWARENESS_SEQ.fetch_add(1, Ordering::Relaxed) + 1;
    let ts = now_millis();
    let human = LAST_HUMAN_UTTERANCE.lock().unwrap().clone();
    let cortex = LAST_CORTEX_ACTION.lock().unwrap().clone();
    let path = awareness_path();
    if let Some(parent) = path.parent() { let _ = fs::create_dir_all(parent); }
    let body = format!(
        "{{\"seq_id\":{},\"ts_ms\":{},\"scratch\":[{},{},{},{},{},{},{},{}],\"last_human\":\"{}\",\"last_cortex\":\"{}\",\"event\":\"{}\",\"cortex_busy\":{}}}\n",
        seq, ts,
        scratch[0], scratch[1], scratch[2], scratch[3], scratch[4], scratch[5], scratch[6], scratch[7],
        json_escape(&human), json_escape(&cortex), json_escape(extra_event),
        if CORTEX_BUSY.load(Ordering::Relaxed) { "true" } else { "false" }
    );
    let tmp = path.with_extension("json.tmp");
    if fs::write(&tmp, body.as_bytes()).is_ok() {
        let _ = fs::rename(&tmp, &path);
    }
}

// ---- Unified append-only memory organ (data/awareness.jsonl) ----
// Row kinds: FACT, CORRECT, SECRET, SKILL, BLEEDING, HEAL, FORGET.
// Hash-chained: row_sha256 = sha256(prev_sha256 || canonical_row_without_hash).
// Retrieval attention = scar-decay potency folded with token overlap (integer only).

fn memory_path() -> PathBuf {
    env::var("TEMPLE_MEMORY_PATH").map(PathBuf::from).unwrap_or_else(|_| {
        env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
            .join("data").join("awareness.jsonl")
    })
}

fn alice_log_path() -> PathBuf {
    env::var("TEMPLE_ALICE_LOG").map(PathBuf::from).unwrap_or_else(|_| {
        PathBuf::from(env::var("HOME").unwrap_or_else(|_| ".".into()))
            .join(".sifta-logs").join("alice-inner-life.log")
    })
}

fn json_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

fn json_field(line: &str, key: &str) -> Option<String> {
    let needle = format!("\"{}\":\"", key);
    let start = line.find(&needle)? + needle.len();
    let mut out = String::new();
    let mut esc = false;
    for c in line[start..].chars() {
        if esc {
            out.push(match c { 'n' => '\n', 'r' => '\r', 't' => '\t', '\\' | '"' => c, _ => c });
            esc = false;
        } else if c == '\\' { esc = true; }
        else if c == '"' { break; }
        else { out.push(c); }
    }
    Some(out)
}

fn json_int_field(line: &str, key: &str) -> Option<i64> {
    let needle = format!("\"{}\":", key);
    let start = line.find(&needle)? + needle.len();
    let mut s = String::new();
    for c in line[start..].chars() {
        if c.is_ascii_digit() || c == '-' { s.push(c); }
        else if !s.is_empty() { break; }
    }
    s.parse::<i64>().ok()
}

fn load_memory_tip() {
    let mut seq = 0i64;
    let mut hash = String::new();
    if let Ok(txt) = fs::read_to_string(memory_path()) {
        for line in txt.lines() {
            if line.trim().is_empty() { continue; }
            seq += 1;
            if let Some(h) = json_field(line, "row_sha256") { hash = h; }
        }
    }
    *MEM_SEQ.lock().unwrap() = seq;
    *MEM_LAST_HASH.lock().unwrap() = hash;
}

fn memory_rows() -> Vec<String> {
    fs::read_to_string(memory_path()).unwrap_or_default()
        .lines().filter(|l| !l.trim().is_empty()).map(|s| s.to_string()).collect()
}

/// P0 * e^(-0.02888 * dt_h) in Q20. Table at 4h buckets, integer lookup (no floats).
const DECAY_Q20_4H: [i64; 25] = [
    1048576, 934179, 832263, 741465, 660573, 588507, 524302, 467102, 416143,
    370743, 330296, 294261, 262158, 233558, 208077, 185376, 165152, 147135,
    131083, 116782, 104041, 92691, 82578, 73569, 65543,
];

fn decayed_potency_q20(potency_q20: i64, ts_sec: i64) -> i64 {
    let now = now_millis() / 1000;
    let dt_h_q8 = ((now - ts_sec).max(0) * 256) / 3600;
    let bucket = ((dt_h_q8 + 512) / 1024).min(24) as usize;
    (potency_q20.saturating_mul(DECAY_Q20_4H[bucket])) / 1_048_576
}

fn sync_alice_row(kind: &str, author: &str, text: &str) {
    let path = alice_log_path();
    if let Some(p) = path.parent() { let _ = fs::create_dir_all(p); }
    let line = format!("{{\"ts\":{},\"topic\":\"templerust:{}\",\"room\":\"\",\"inner\":\"{}: {}\"}}\n",
        now_millis() / 1000, json_escape(kind), json_escape(author), json_escape(text));
    use std::io::Write;
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = f.write_all(line.as_bytes());
    }
}

fn acquire_ledger_lock() -> Option<std::fs::File> {
    let lock_path = memory_path().with_extension("jsonl.lock");
    if let Some(parent) = lock_path.parent() { let _ = fs::create_dir_all(parent); }
    let file = std::fs::OpenOptions::new()
        .create(true).write(true).open(&lock_path).ok()?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if file.try_lock().is_ok() { return Some(file); }
        thread::sleep(Duration::from_millis(10));
    }
    None
}

fn append_mem_row(kind: &str, author: &str, key: &str, text: &str, slot: &str, potency_q20: i64) -> Option<String> {
    // Structural author allowlist: hippocampus:* may only write TRACE/CONSOLIDATE/SUPERSEDE.
    if author.starts_with("hippocampus:") {
        if !matches!(kind, "TRACE" | "CONSOLIDATE" | "SUPERSEDE" | "VISION") {
            eprintln!("[MEMORY] Rejected: hippocampus author cannot write kind={}", kind);
            return None;
        }
    }
    let _lock = acquire_ledger_lock()?;
    // Under the flock, re-read the true file tip so concurrent processes cannot
    // fork the chain with a stale in-memory seq/hash.
    let (seq, prev) = {
        let mut tip_seq = 0i64;
        let mut tip_hash = String::new();
        if let Ok(txt) = fs::read_to_string(memory_path()) {
            for line in txt.lines() {
                if line.trim().is_empty() { continue; }
                if let Some(s) = json_int_field(line, "seq") { tip_seq = s; }
                if let Some(h) = json_field(line, "row_sha256") { tip_hash = h; }
            }
        }
        (tip_seq + 1, tip_hash)
    };
    *MEM_SEQ.lock().unwrap() = seq;
    *MEM_LAST_HASH.lock().unwrap() = prev.clone();
    let ts = now_millis() / 1000;
    let canonical = format!(
        "{{\"author\":\"{}\",\"key\":\"{}\",\"kind\":\"{}\",\"potency_q20\":{},\"prev_sha256\":\"{}\",\"seq\":{},\"slot\":\"{}\",\"text\":\"{}\",\"ts\":{}}}",
        json_escape(author), json_escape(key), json_escape(kind), potency_q20,
        json_escape(&prev), seq, json_escape(slot), json_escape(text), ts
    );
    let mut hb = [0u8; 64];
    let mut chain_input = prev.as_bytes().to_vec();
    chain_input.extend_from_slice(canonical.as_bytes());
    let hlen = crypto::sha256_hex(&chain_input, &mut hb);
    let hash = String::from_utf8_lossy(&hb[..hlen]).to_string();
    let line = format!("{},\"row_sha256\":\"{}\"}}", &canonical[..canonical.len() - 1], hash);
    let path = memory_path();
    if let Some(p) = path.parent() { let _ = fs::create_dir_all(p); }
    use std::io::Write;
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&path) {
        if writeln!(f, "{}", line).is_err() { return None; }
    } else { return None; }
    *MEM_LAST_HASH.lock().unwrap() = hash.clone();
    sync_alice_row(kind, author, text);
    Some(hash)
}

fn author_weight(author: &str) -> i64 {
    if author.starts_with("owner:") { 10 }
    else if author.starts_with("cortex:") { 6 }
    else if author.starts_with("hippocampus:") { 3 }
    else { 1 }
}

fn mem_recall(query: &str, top_k: usize) -> Vec<String> {
    let rows = memory_rows();
    // Supersede map: later CORRECT/FORGET rows zero out the old key.
    let mut superseded: Vec<String> = Vec::new();
    for r in &rows {
        let kind = json_field(r, "kind").unwrap_or_default();
        if kind == "CORRECT" || kind == "FORGET" {
            if let Some(k) = json_field(r, "key") { superseded.push(k); }
        }
    }
    let q: Vec<String> = query.to_lowercase().split_whitespace()
        .filter(|w| w.len() >= 3).map(|s| s.to_string()).collect();
    let mut scored: Vec<(i64, String)> = Vec::new();
    for r in &rows {
        let kind = json_field(r, "kind").unwrap_or_default();
        let key = json_field(r, "key").unwrap_or_default();
        if superseded.contains(&key) { continue; }
        if kind == "CORRECT" || kind == "FORGET" { continue; }
        if kind == "SECRET" && !query.to_lowercase().starts_with("secret ") { continue; }
        let text = json_field(r, "text").unwrap_or_default();
        let author = json_field(r, "author").unwrap_or_default();
        let p0 = json_int_field(r, "potency_q20").unwrap_or(1_048_576);
        let ts = json_int_field(r, "ts").unwrap_or(0);
        let p = decayed_potency_q20(p0, ts);
        if p <= 0 { continue; }
        let low = text.to_lowercase();
        let overlap = q.iter().filter(|w| low.contains(w.as_str())).count() as i64;
        if query != "all" && overlap == 0 { continue; }
        let aw = author_weight(&author);
        let score = p.saturating_mul(aw).saturating_mul(1 + 2 * overlap);
        scored.push((score, format!("[MEMORY] {} {} {}: {} P={}", author, kind, key, text, (p * 100) / 1_048_576)));
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0));
    scored.into_iter().take(top_k).map(|(_, s)| s).collect()
}

/// Mirror host scar births and healed-biography rows into the shared ledger.
/// Cursor file prevents duplicate mirrors across boots.
fn sync_scars_to_memory() {
    let scar_path = env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
        .join("data").join("scars.jsonl");
    let cursor_path = env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
        .join("data").join(".awareness_scar_cursor");
    let txt = fs::read_to_string(&scar_path).unwrap_or_default();
    let rows: Vec<&str> = txt.lines().filter(|l| !l.trim().is_empty()).collect();
    let done: usize = fs::read_to_string(&cursor_path).ok()
        .and_then(|s| s.trim().parse::<usize>().ok()).unwrap_or(0);
    if rows.len() <= done { return; }
    for line in &rows[done..] {
        let status = json_field(line, "status").unwrap_or_default();
        let agent = json_field(line, "agent_id").unwrap_or_else(|| "ALICE".into());
        let author = format!("cortex:{}", agent);
        let slot = json_field(line, "slot_name").unwrap_or_default();
        let key = json_field(line, "scar_id").unwrap_or_default();
        let mut potency = 1_048_576i64;
        let (kind, text) = if status == "HEALED" {
            ("HEAL", format!("{} healed by {} :: {}", slot,
                json_field(line, "healed_cmd").unwrap_or_default(),
                json_field(line, "sig").unwrap_or_default()))
        } else {
            ("BLEEDING", format!("{} failed: {} :: reason {}", slot,
                json_field(line, "failed_cmd").unwrap_or_default(),
                json_field(line, "reason").unwrap_or_default()))
        };
        if status == "HEALED" { potency = 0; }
        let _ = append_mem_row(kind, &author, &key, &text, &slot, potency);
    }
    let _ = fs::write(&cursor_path, format!("{}\n", rows.len()));
}

fn replay_memory_skills(stream_lock: &Arc<Mutex<UnixStream>>) {
    // Fold last code per slot; replay only the final unique code (no duplicate rows, no churn).
    let mut final_by_slot: Vec<(String, String)> = Vec::new();
    for r in memory_rows() {
        if json_field(&r, "kind").unwrap_or_default() != "SKILL" { continue; }
        let author = json_field(&r, "author").unwrap_or_default();
        if !author.starts_with("owner:") && !author.starts_with("cortex:") { continue; }
        let slot = json_field(&r, "slot").unwrap_or_default();
        let code = json_field(&r, "text").unwrap_or_default();
        if code.is_empty() { continue; }
        if let Some(e) = final_by_slot.iter_mut().find(|(s, _)| s == &slot) { e.1 = code; }
        else { final_by_slot.push((slot, code)); }
    }
    for (slot, code) in final_by_slot {
        // Never replay a skill the Exorcist would reject today (e.g. the old
        // `frame 0x... { return 0; }` drop_circle row written by a drifted cortex).
        let (ok, reason) = exorcist_validate(&code);
        if !ok {
            eprintln!("[REPLAY] skipped invalid slot={} reason={}", slot, reason);
            continue;
        }
        if let Ok(mut s) = stream_lock.lock() {
            if writeln!(s, "{}", code).is_ok() {
                eprintln!("[REPLAY] slot={} bytes={}", slot, code.len());
                thread::sleep(Duration::from_millis(120));
            }
        }
    }
}

fn emit_quiet_scratch_delta(stream: &Arc<Mutex<UnixStream>>, scratch: &[i64; 8], last: &mut [i64; 8]) -> bool {
    let mut delta = String::from(",scratch");
    let mut changed = false;
    for i in 0..8 {
        if scratch[i] != last[i] {
            changed = true;
            last[i] = scratch[i];
            delta.push_str(&format!(" {} {}", i, scratch[i]));
        }
    }
    if !changed { return false; }
    if let Ok(mut s) = stream.lock() {
        if writeln!(s, "{}", delta).is_err() { return false; }
    }
    true
}


// ---- Hippocampus: background stigmergic memory worker ----
// Audio/Whisper + [mutate] text + SCAR/HEAL/BOOT evidence only (Phase 1).
// Camera pixel vision is deliberately excluded until a separate Phase 2 gate.

const HIPPOCAMPUS_SYSTEM_PROMPT: &str = "\
You are the hippocampus of TempleRust, a background memory-consolidation organ.
You read evidence (owner turns, cortex actions, scars, sensory events) and emit ONE memory row.
RULES:
- Copy exact substrings from the evidence. Do NOT infer, paraphrase, or add anything not present.
- Output exactly one line: TRACE: <exact substring> OR CONSOLIDATE: <exact substring> OR SUPERSEDE: <key> => <exact substring>
- If nothing is worth keeping, output: SKIP
- Never output SKILL, CORRECT, or FORGET rows.";

const HIPPOCAMPUS_MODEL_DEFAULT: &str = "lfm3-omni:latest";

// ---- Phase 2: camera vision grounding ----
// Fixed tag vocabulary + numeric cross-check. The model may not invent text:
// it must choose tags from this list, and DARK/BRIGHT/MOTION/STATIC must agree
// with the measured luma/motion. Anything else is rejected, not stored.

const VISION_TAGS: [&str; 25] = [
    "PERSON","FACE","HANDS","DESK","SCREEN","KEYBOARD","MOUSE","WINDOW","DOOR","WALL",
    "CEILING","LAMP","CUP","PHONE","BOOK","CHAIR","ROOM","DARK","BRIGHT","MOTION",
    "STATIC","PET","PLANT","CABLE","UNKNOWN",
];

const VISION_PROMPT: &str = "You see one camera frame from George's MacBook. \
Describe only what is visible using tags from this list: \
PERSON, FACE, HANDS, DESK, SCREEN, KEYBOARD, MOUSE, WINDOW, DOOR, WALL, CEILING, LAMP, \
CUP, PHONE, BOOK, CHAIR, ROOM, DARK, BRIGHT, MOTION, STATIC, PET, PLANT, CABLE, UNKNOWN. \
Output exactly one line: VISION: TAG1,TAG2,... with at most 6 tags. \
If you cannot tell, output exactly: VISION: NONE. Do not add any words outside the list.";

fn base64_encode(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { T[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[(n & 63) as usize] as char } else { '=' });
    }
    out
}

fn capture_vision_jpeg() -> Option<Vec<u8>> {
    if !PathBuf::from(FFMPEG_BIN).exists() { return None; }
    let args = [
        "-hide_banner", "-loglevel", "error",
        "-f", "avfoundation", "-framerate", "1", "-video_size", "640x480",
        "-i", "0:none", "-frames:v", "1", "-vf", "scale=320:240",
        "-f", "mjpeg", "-q:v", "5", "pipe:1",
    ];
    let out = capture_with_timeout(&args, Duration::from_millis(2500))?;
    if out.is_empty() { None } else { Some(out) }
}

// ---- Stigmergic live hardware: quantized retina/cochlea -> ring-0 arena ----

static LAST_FACE_VEC: Mutex<Option<Vec<i32>>> = Mutex::new(None);
/// Mirrors ring-0 `LAST_LABEL`: 0 unknown, 1 owner, 2 stranger.
static STIG_LABEL: AtomicU8 = AtomicU8::new(0);
static PREV_STIG_LABEL: AtomicU8 = AtomicU8::new(0);
// r19: at most one thought is spoken when the owner returns.
static DMN_THOUGHT: Mutex<String> = Mutex::new(String::new());
// r19d: the SENSE daemon (glance_ram) and the stigmergy daemon
// (stig_capture_face) both open avfoundation device 0 with ffmpeg. Two
// simultaneous grabs collide and Vision returns faces:0, which was being read
// as "George left the frame". One mutex serializes every camera consumer.
static CAMERA_LOCK: Mutex<()> = Mutex::new(());
// r19e: wall-clock absence gate, latched once per absence. Live trials put the
// first `face none` at 35.8-35.9 s after the last OWNER frame (4 captures at a
// measured ~9 s cadence), so 40 s expresses the real intent. The old count-of-4
// constant also re-emitted `face none` on EVERY miss past the 4th (5 receipts
// in T5, 2 in T4b); the gate fires once and re-arms only on a real face.
pub const FACE_MISS_MS: u64 = presence::AbsenceGate::DEFAULT_GRACE_MS;
static ABSENCE: Mutex<presence::AbsenceGate> = Mutex::new(presence::AbsenceGate::new());

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn stig_face_seen(stream_lock: &Arc<Mutex<UnixStream>>, x: i32, y: i32, jitter: i32, vec: &[i32]) {
    ABSENCE.lock().unwrap().seen(now_ms());
    let nums = vec.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(" ");
    let out = stig_send(stream_lock, &format!("face {} {} {} {}", x, y, jitter, nums));
    daemon_log(&out);
}

fn stig_face_missed(stream_lock: &Arc<Mutex<UnixStream>>) {
    let fire = ABSENCE.lock().unwrap().miss(now_ms(), FACE_MISS_MS);
    if fire {
        let out = stig_send(stream_lock, "face none");
        daemon_log(&out);
    }
}

fn note_stig_label(out: &str) {
    if out.contains("label=OWNER") { STIG_LABEL.store(1, Ordering::Relaxed); }
    else if out.contains("label=STRANGER") { STIG_LABEL.store(2, Ordering::Relaxed); }
    else if out.contains("label=UNKNOWN") { STIG_LABEL.store(0, Ordering::Relaxed); }
}

fn stig_json_int(s: &str, key: &str) -> Option<i32> {
    let needle = format!("\"{}\":", key);
    let i = s.find(&needle)? + needle.len();
    let rest = &s[i..];
    let end = rest.find(|c: char| !c.is_ascii_digit() && c != '-').unwrap_or(rest.len());
    rest[..end].parse::<i32>().ok()
}

fn stig_json_vec_key(s: &str, key: &str) -> Option<Vec<i32>> {
    let needle = format!("\"{}\":[", key);
    let i = s.find(&needle)? + needle.len();
    let rest = &s[i..];
    let end = rest.find(']')?;
    rest[..end].split(',').filter_map(|p| p.trim().parse::<i32>().ok()).collect::<Vec<_>>().into()
}

fn stig_json_vec(s: &str) -> Option<Vec<i32>> { stig_json_vec_key(s, "vec") }

fn stig_capture_face() -> Option<(i32, i32, Vec<i32>)> {
    if !PathBuf::from(FFMPEG_BIN).exists() { return None; }
    let path = "/tmp/temple-retina.jpg";
    let args = [
        "-nostdin", "-y", "-hide_banner", "-loglevel", "error",
        "-f", "avfoundation", "-framerate", "30", "-video_size", "640x480",
        "-i", "0:none", "-frames:v", "1", "-vf", "scale=320:240",
        "-q:v", "5", path,
    ];
    let captured = {
        let _camera_guard = CAMERA_LOCK.lock().unwrap();
        Command::new(FFMPEG_BIN).args(&args).stdin(Stdio::null())
            .stdout(Stdio::null()).stderr(Stdio::null()).status().ok()?.success()
    };
    if !captured { return None; }
    let tool = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/debug/retina_face");
    if !tool.exists() { return None; }
    let out = Command::new(&tool).arg(path).stdin(Stdio::null()).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    // Vision reports faces:0 with a zero vector when nobody is in frame.
    // Return None so the daemon sends `face none` instead of a fake stranger.
    if stig_json_int(&text, "faces") == Some(0) { return None; }
    let vec = stig_json_vec(&text)?;
    if vec.len() < 32 { return None; }
    let x = stig_json_int(&text, "x").unwrap_or(80);
    let y = stig_json_int(&text, "y").unwrap_or(60);
    Some((x, y, vec))
}

fn stig_capture_voice() -> Option<Vec<i32>> {
    let wav = "/tmp/temple-stigmergy.wav";
    if !record_wav(3, wav) { return None; }
    let tool = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tools/voiceprint_vec.py");
    if !tool.exists() { return None; }
    let out = Command::new("python3").arg(&tool).arg(wav).stdin(Stdio::null()).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let vec = stig_json_vec(&text)?;
    if vec.len() < 26 { return None; }
    Some(vec)
}

fn last_json_string(s: &str, key: &str) -> Option<String> {
    let needle = format!("\"{}\":\"", key);
    let i = s.rfind(&needle)? + needle.len();
    let rest = &s[i..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

/// LFM3-Omni hears the raw WAV directly (no Whisper/TTS chain).
/// Returns IGNORE / SAY: ... / THINK: ...
fn omni_reflex(wav_path: &str, state: &str) -> Option<String> {
    let wav = fs::read(wav_path).ok()?;
    let b64 = base64_encode(&wav);
    let payload = format!(
        r#"{{"model":"lfm3-omni:latest","stream":false,"messages":[{{"role":"system","content":"You are Temple, a living Ring-0 organism. Reply with EXACTLY one line: IGNORE, SAY: <short spoken reflex>, or THINK: <request needing world knowledge>. Background TV and non-addressed speech is IGNORE."}},{{"role":"user","content":[{{"type":"text","text":{}}},{{"type":"input_audio","input_audio":{{"data":{},"format":"wav"}}}}]}}]}}"#,
        json_quote(state), json_quote(&b64)
    );
    let out = http_post_json("/api/chat", &payload, 12)?;
    last_json_string(&out, "content")
}

fn omni_reflex_turn(
    stream_lock: &Arc<Mutex<UnixStream>>,
    reason: &str,
    scratch: [i64; 8],
    speak_enabled: bool,
    voice: &str,
) -> bool {
    if is_tts_muted() { return false; }
    let wav = "/tmp/temple-ear-reflex.wav";
    if !record_wav(3, wav) { return false; }
    let state = format!(
        "novelty={} label={} see={} hear={} dwell={} absent={}",
        reason, STIG_LABEL.load(Ordering::Relaxed),
        scratch[1], scratch[5], stigmergy_temporal(4), stigmergy_temporal(5)
    );
    let Some(reply) = omni_reflex(wav, &state) else { return false; };
    let reply = reply.trim();
    if reply.eq_ignore_ascii_case("IGNORE") {
        println!("[OMNI] IGNORE background audio");
        return true;
    }
    if let Some(words) = reply.strip_prefix("SAY:").or_else(|| reply.strip_prefix("say:")) {
        let words = words.trim();
        let cmd = format!("say {}", words.replace('\n', " "));
        let (ok, _) = exorcist_validate(&cmd);
        if !ok { return false; }
        if let Ok(mut s) = stream_lock.lock() {
            let _ = writeln!(s, "{}", cmd);
            let _ = s.flush();
        }
        if speak_enabled { speak(words, voice); }
        println!("[OMNI] SAY {}", words);
        return true;
    }
    if let Some(words) = reply.strip_prefix("THINK:").or_else(|| reply.strip_prefix("think:")) {
        let model = CURRENT_CORTEX.lock().unwrap().clone();
        let prompt = format!("Inner thought: {}\nRing-0 state: {}\nReply with ONE HolyRust shell command.", words.trim(), state);
        if let Some(ans) = ask_ollama(&model, &prompt, SYSTEM_PROMPT) {
            let cmd = sanitize_llm_cmd(&ans);
            let (ok, _) = exorcist_validate(&cmd);
            if ok {
                if let Ok(mut s) = stream_lock.lock() { let _ = writeln!(s, "{}", cmd); }
                println!("[OMNI] THINK -> {}", cmd);
            }
        }
        return true;
    }
    false
}

fn stigmergy_temporal(what: usize) -> i64 {
    // host-side mirror of the ring-0 temporal accessor; keeps this call local
    // when no QEMU round-trip is needed.
    let last = LAST_CORTEX_WAKEUP_MS.load(Ordering::Relaxed);
    match what { 4 => 0, 5 => (now_millis() - last).max(0) / 1000, _ => 0 }
}

fn parse_hex_field(s: &str, key: &str) -> Option<u64> {
    let needle = format!("{}=", key);
    let i = s.find(&needle)? + needle.len();
    let rest = &s[i..];
    let rest = rest.strip_prefix("0x").unwrap_or(rest);
    let end = rest.find(|c: char| !c.is_ascii_hexdigit()).unwrap_or(rest.len());
    u64::from_str_radix(&rest[..end], 16).ok()
}

/// r19 Default Mode Network ("bath"): one bounded reflection after 5+ min
/// away, then sleep. Never loops; cooldown lives in ring-0 RTC seconds.
fn dmn_loop(stream_lock: Arc<Mutex<UnixStream>>, speak_enabled: bool, voice: String) {
    let model = env::var("TEMPLE_MOOD_MODEL").unwrap_or_else(|_| "lfm3-omni:latest".into());
    loop {
        let state = stig_send(&stream_lock, "dmn status");
        let sleeping = state.contains("state=SLEEP");
        thread::sleep(Duration::from_secs(if sleeping { 10 } else { 5 }));
        if !state.contains("state=BATH") { continue; }
        if CORTEX_BUSY.load(Ordering::Relaxed) { continue; }

        // Bounded evidence: last 8 awareness rows + current chemical state.
        let chem = stig_send(&stream_lock, "stigmergy");
        let mut evidence = String::new();
        if let Ok(txt) = fs::read_to_string("data/awareness.jsonl") {
            for line in txt.lines().rev().take(8) {
                evidence.push_str(&line.chars().take(220).collect::<String>());
                evidence.push('\n');
            }
        }
        let prompt = format!(
            "You are Temple's Default Mode Network. Quiet reflection over recent memory. \
             Chemical state: {}\nRecent traces:\n{}\nReply with EXACTLY one line: \
             NOOP, or SUMMARY: <one sentence>, or PATTERN: <one sentence>, or PRUNE: <comma ids>. \
             No markdown, no explanation.",
            chem.trim(), evidence
        );
        let Some(reply) = ask_ollama(&model, &prompt, HIPPOCAMPUS_SYSTEM_PROMPT) else { continue; };
        let reply = reply.trim().to_string();
        let mut thought = String::new();
        if reply.starts_with("PATTERN:") || reply.starts_with("SUMMARY:") {
            thought = reply.split_once(':').map(|(_, b)| b.trim().to_string()).unwrap_or_default();
            // A verified candidate skill is the only ring-0 mutation allowed;
            // the kernel's slot-0 lease enforces authority even if this slips.
            let cortex = CURRENT_CORTEX.lock().unwrap().clone();
            let ask = format!("Based on this reflection: {}\nReply with ONE verified HolyRust command or NOOP.", thought);
            if let Some(ans) = ask_ollama(&cortex, &ask, SYSTEM_PROMPT) {
                let c = sanitize_llm_cmd(&ans);
                let (ok, _) = exorcist_validate(&c);
                if ok && c != "NOOP" { let _ = stig_send(&stream_lock, &c); }
            }
        }
        let _ = stig_send(&stream_lock, "dmn done");
        *DMN_THOUGHT.lock().unwrap() = thought.clone();
        println!("[DMN] bath complete: {}", if thought.is_empty() { "NOOP" } else { &thought });
        if speak_enabled && !thought.is_empty() {
            speak(&format!("While you were away I thought: {}", thought), &voice);
        }
    }
}

/// Tier 1 — lfm3-omni subconscious at a calm ~2 s breath. Reads the ring-0
/// pheromone state and modulates mood / aura; it never writes JIT code.
fn mood_loop(stream_lock: Arc<Mutex<UnixStream>>) {
    let model = env::var("TEMPLE_MOOD_MODEL").unwrap_or_else(|_| "lfm3-omni:latest".into());
    loop {
        thread::sleep(Duration::from_millis(2000));
        if CORTEX_BUSY.load(Ordering::Relaxed) { continue; }
        let state = stig_send(&stream_lock, "stigmergy");
        let owner = parse_hex_field(&state, "owner").unwrap_or(0);
        let stranger = parse_hex_field(&state, "stranger").unwrap_or(0);
        let voice = parse_hex_field(&state, "voice").unwrap_or(0);
        let spoof = parse_hex_field(&state, "spoof").unwrap_or(0);
        let prompt = format!(
            "Ring-0 chemicals: owner={} stranger={} voice={} spoof={} label={}. \
             With no angle brackets and no explanation, reply with exactly one line in this form: \
             MOOD 0 100 0 1  (four integers: decay -20..4, gain 10..400, aura 0 or 1, shield 0 or 1) \
             or reply exactly: STEADY",
            owner, stranger, voice, spoof, STIG_LABEL.load(Ordering::Relaxed)
        );
        if let Some(ans) = ask_ollama(&model, &prompt, HIPPOCAMPUS_SYSTEM_PROMPT) {
            let clean = ans.trim().to_uppercase();
            // Strict parser: reject the echoed placeholder text from the model.
            if let Some(nums) = clean.strip_prefix("MOOD ") {
                let parts: Vec<&str> = nums.split_whitespace().collect();
                if parts.len() == 4 {
                    let a = parts[0].parse::<i32>().ok();
                    let b = parts[1].parse::<i32>().ok();
                    let c = parts[2].parse::<i32>().ok();
                    let d = parts[3].parse::<i32>().ok();
                    if let (Some(a), Some(b), Some(c), Some(d)) = (a, b, c, d) {
                        let line = format!("mood {} {} {} {}", a.clamp(-20, 4),
                                           b.clamp(10, 400), c & 1, d & 1);
                        let _ = stig_send(&stream_lock, &line); // quiet: no console spam
                        daemon_log(&format!("[MOOD] {}", line));
                    }
                }
            }
        }
    }
}

fn stig_send(stream_lock: &Arc<Mutex<UnixStream>>, line: &str) -> String {
    let mut out = String::new();
    if let Ok(mut s) = stream_lock.lock() {
        let _ = writeln!(s, "{}", line);
        let _ = s.flush();
        thread::sleep(Duration::from_millis(250));
        out = drain_socket(&mut s);
    }
    note_stig_label(&out);
    out
}

/// r19b: background daemon telemetry goes to a file, never to the interactive
/// `[mutate] >` prompt. Two daemons printing COM1 echoes onto stdout used to
/// land mid-word inside whatever the human was typing.
fn daemon_log(line: &str) {
    if line.trim().is_empty() { return; }
    let home = env::var("HOME").unwrap_or_else(|_| "/tmp".into());
    let dir = PathBuf::from(home).join(".sifta-logs");
    let _ = fs::create_dir_all(&dir);
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true)
        .open(dir.join("temple-daemon.log")) {
        // r19e: a suffix, not a prefix. Every existing `face label=` grep and
        // any anchored log parser keep working; the clock is for latency math.
        let ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        // A Ring-0 reply is MULTI-LINE: "[STIGMERGY] face ...\r\nholy> ".
        // Appending once to the whole string stamped only the trailing `holy>`
        // line, leaving the face/voice record undated. Stamp each line instead.
        for ln in line.lines() {
            if ln.trim().is_empty() { continue; }
            let _ = writeln!(f, "{} ts={}", ln.trim_end(), ms);
        }
    }
}

/// The one and only trial-marker sink. `mark X`, bare `T4c-start`, and the
/// `auto` replay all land here: host log + local echo, never COM1 or Bonsai.
fn emit_mark(label: &str) {
    daemon_log(&format!("#MARK {}", label));
    println!("[MARK] {}", label);
}

/// Terry's `Auto` idea: stuff a timed script into stdin. The bridge emits the
/// marks itself at exact offsets, so the operator can walk away without
/// fighting a stopwatch. Only `mark` steps are allowed inside a script.
fn run_auto(steps: &[presence::AutoStep]) {
    let t0 = Instant::now();
    let total_ms = steps.last().map(|s| s.delay_ms).unwrap_or(0);
    println!("[AUTO] {} marks over {} ms -- leave the frame now", steps.len(), total_ms);
    for step in steps {
        let target = Duration::from_millis(step.delay_ms);
        let wait = target.saturating_sub(t0.elapsed());
        if !wait.is_zero() {
            thread::sleep(wait);
        }
        match presence::classify_mark(&step.command) {
            Some(label) => emit_mark(&label),
            None => println!("[AUTO] refused unsafe step: {}", step.command),
        }
    }
    println!("[AUTO] done in {} ms", t0.elapsed().as_millis());
}

// ---- Persistent multi-sample biometric VLookup ----

fn vault_tool() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tools/biometric_vault.py")
}

fn vault_run(args: &[&str]) -> Option<String> {
    let tool = vault_tool();
    if !tool.exists() { return None; }
    let out = Command::new("python3").arg(&tool).args(args)
        .stdin(Stdio::null()).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if text.is_empty() { None } else { Some(text) }
}

fn vault_add(kind: &str, vec: &[i32]) -> Option<String> {
    let nums = vec.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(",");
    vault_run(&["add", kind, &nums])
}

/// Push stored mean templates back into the RAM-only ring-0 vault after boot.
fn vault_replay(stream_lock: &Arc<Mutex<UnixStream>>) {
    // Gates boot the bridge with TEMPLE_TEST_MODE=1. They must stay
    // deterministic: no dependency on the owner's live vault file and no
    // extra COM1 traffic before the handshake. Boot replay is a live-only
    // feature; the verify gate exercises its vector separately.
    if env::var("TEMPLE_TEST_MODE").map(|v| v == "1").unwrap_or(false) { return; }
    // r19b: OWNER slot 0 first. r18's friend-slot-only replay left ring-0 with
    // NO_TEMPLATE on every boot, so no absence timer, no gold trail, no wake.
    if let Some(show) = vault_show() {
        let nf = stig_json_int(&show, "face_samples").unwrap_or(0);
        let nv = stig_json_int(&show, "voice_samples").unwrap_or(0);
        if nf > 0 {
            if let Some(v) = stig_json_vec_key(&show, "face_vec") {
                let nums = v.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(" ");
                let out = stig_send(stream_lock, &format!("enroll face {}", nums));
                daemon_log(&out);
            }
        }
        if nv > 0 {
            if let Some(v) = stig_json_vec_key(&show, "voice_vec") {
                let nums = v.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(" ");
                let out = stig_send(stream_lock, &format!("enroll voice {}", nums));
                daemon_log(&out);
            }
        }
        println!("[VAULT] owner replayed face={} voice={} sha={}", nf, nv,
                 json_field(&show, "sha256").unwrap_or_default());
    }
    // Friend slots 1..3 keep their own replay path.
    let Some(lines) = vault_run(&["replay"]) else { return; };
    let mut count = 0usize;
    for line in lines.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() != 4 || parts[0] == "SHA" { continue; }
        let nums = parts[3].split(',').filter_map(|x| x.parse::<i32>().ok())
            .map(|x| x.to_string()).collect::<Vec<_>>().join(" ");
        if nums.is_empty() { continue; }
        let cmd = format!("enroll slot {} {} {} {}", parts[0], parts[1], parts[2], nums);
        let out = stig_send(stream_lock, &cmd);
        daemon_log(&out);
        count += 1;
    }
    println!("[VAULT] replayed {} friend slot vectors sha={}", count,
             lines.lines().find(|l| l.starts_with("SHA "))
                  .and_then(|l| l.split_whitespace().nth(1)).unwrap_or(""));
}

fn vault_show() -> Option<String> { vault_run(&["show"]) }

fn vault_addslot(slot: usize, name: &str, kind: &str, vec: &[i32]) -> Option<String> {
    let nums = vec.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(",");
    vault_run(&["addslot", &slot.to_string(), name, kind, &nums])
}

fn vault_next_slot() -> Option<usize> {
    vault_run(&["nextslot"]).and_then(|s| s.trim().parse::<usize>().ok())
}

fn enroll_friend(name: &str, stream_lock: &Arc<Mutex<UnixStream>>) {
    let Some(slot) = vault_next_slot() else {
        println!("[VAULT] no free slot (1..3)");
        return;
    };
    let label = name.to_ascii_uppercase();
    if let Some((_, _, vec)) = stig_capture_face() {
        if let Some(saved) = vault_addslot(slot, &label, "face", &vec) {
            if let Some(mean) = stig_json_vec(&saved) {
                let nums = mean.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(" ");
                let _ = stig_send(stream_lock, &format!("enroll slot {} {} face {}", slot, label, nums));
            }
        }
    }
    if let Some(vec) = stig_capture_voice() {
        if let Some(saved) = vault_addslot(slot, &label, "voice", &vec) {
            if let Some(mean) = stig_json_vec(&saved) {
                let nums = mean.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(" ");
                let _ = stig_send(stream_lock, &format!("enroll slot {} {} voice {}", slot, label, nums));
            }
        }
    }
    println!("[VAULT] friend {} enrolled in slot {}", label, slot);
}

fn stigmergy_console_cmd(goal: &str, stream_lock: &Arc<Mutex<UnixStream>>) {
    match goal {
        "stigmergy" => {
            let out = stig_send(stream_lock, "stigmergy");
            print!("{}", out);
        }
        "enroll face" => {
            // r19b: reuse the daemon's most recent successful frame. Grabbing
            // the camera a second time races ffmpeg against the 3 s sense
            // daemon on the single avfoundation device and made enrollment
            // fail intermittently ("face capture failed").
            let vec = LAST_FACE_VEC.lock().unwrap().clone()
                .or_else(|| stig_capture_face().map(|(_, _, v)| v));
            if let Some(vec) = vec {
                if let Some(saved) = vault_add("face", &vec) {
                    println!("[VAULT] {}", saved);
                    if let Some(mean) = stig_json_vec(&saved) {
                        let nums = mean.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(" ");
                        let out = stig_send(stream_lock, &format!("enroll face {}", nums));
                        print!("{}", out);
                    }
                }
            } else { println!("[STIGMERGY] face capture failed"); }
        }
        "enroll voice" => {
            if let Some(vec) = stig_capture_voice() {
                if let Some(saved) = vault_add("voice", &vec) {
                    println!("[VAULT] {}", saved);
                    if let Some(mean) = stig_json_vec(&saved) {
                        let nums = mean.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(" ");
                        let out = stig_send(stream_lock, &format!("enroll voice {}", nums));
                        print!("{}", out);
                    }
                }
            } else { println!("[STIGMERGY] voice capture failed"); }
        }
        "vlookup" => {
            if let Some(show) = vault_show() { println!("[VAULT] {}", show); }
            if let Some(slots) = vault_run(&["slots"]) { println!("[VAULT] {}", slots); }
            if vault_show().is_none() { println!("[VAULT] no vault file yet"); }
        }
        _ => {
            if let Some((x, y, vec)) = stig_capture_face() {
                let prev = LAST_FACE_VEC.lock().unwrap().clone();
                let jitter = prev.map(|p| p.iter().zip(vec.iter()).map(|(a, b)| (a - b).abs()).sum::<i32>() / 32)
                    .unwrap_or(8);
                *LAST_FACE_VEC.lock().unwrap() = Some(vec.clone());
                stig_face_seen(stream_lock, x, y, jitter, &vec);
            } else {
                stig_face_missed(stream_lock);
            }
        }
    }
}

fn stigmergy_daemon(stream_lock: Arc<Mutex<UnixStream>>) {
    loop {
        thread::sleep(Duration::from_millis(3000));
        if CORTEX_BUSY.load(Ordering::Relaxed) { continue; }
        if let Some((x, y, vec)) = stig_capture_face() {
            let prev = LAST_FACE_VEC.lock().unwrap().clone();
            let jitter = prev.map(|p| p.iter().zip(vec.iter()).map(|(a, b)| (a - b).abs()).sum::<i32>() / 32)
                .unwrap_or(8);
            *LAST_FACE_VEC.lock().unwrap() = Some(vec.clone());
            stig_face_seen(&stream_lock, x, y, jitter, &vec);
        } else {
            stig_face_missed(&stream_lock);
        }
        if let Some(vec) = stig_capture_voice() {
            let nums = vec.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(" ");
            let out = stig_send(&stream_lock, &format!("voice {}", nums));
            daemon_log(&out);
        }
    }
}

fn http_post_json(path: &str, payload: &str, timeout_secs: u64) -> Option<String> {
    let mut stream = TcpStream::connect("127.0.0.1:11434").ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(timeout_secs))).ok();
    stream.set_write_timeout(Some(Duration::from_secs(10))).ok();
    let req = format!(
        "POST {} HTTP/1.1\r\nHost: localhost:11434\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        path, payload.len(), payload
    );
    stream.write_all(req.as_bytes()).ok()?;
    let mut resp = String::new();
    let mut buf = [0u8; 4096];
    loop {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => resp.push_str(&String::from_utf8_lossy(&buf[..n])),
            Err(_) => break,
        }
    }
    Some(resp)
}

fn ask_ollama_vision(model: &str, prompt: &str, image_b64: &str) -> Option<String> {
    let _guard = OLLAMA_IN_FLIGHT.try_lock().ok()?;
    let payload = format!(
        "{{\"model\":\"{}\",\"messages\":[{{\"role\":\"user\",\"content\":\"{}\",\"images\":[\"{}\"]}}],\"stream\":false,\"keep_alive\":\"0\",\"options\":{{\"temperature\":0.1}}}}",
        json_escape(model), json_escape(prompt), image_b64
    );
    let resp = http_post_json("/api/chat", &payload, 8)?;
    if let Some(pos) = resp.find("\"content\":") {
        if let Some(ans) = extract_json_string(&resp[pos + 10..]) {
            return Some(strip_think(&ans).trim().to_string());
        }
    }
    None
}

fn hippocampus_vision_stub_response() -> Option<String> {
    if let Ok(custom) = env::var("TEMPLE_HIPPOCAMPUS_VISION_STUB_RESPONSE") {
        if !custom.is_empty() { return Some(custom); }
    }
    Some("VISION: ROOM,DESK".into())
}

/// Bounded tag validator with numeric grounding.
/// Returns the normalized tag list, or None (reject / nothing to store).
fn validate_vision_response(response: &str, motion: i64, luma: i64) -> Option<String> {
    let line = response.lines().find(|l| l.trim().to_uppercase().starts_with("VISION:"))?;
    let body = line.trim()[7..].trim();
    if body.eq_ignore_ascii_case("NONE") || body.is_empty() { return None; }
    let mut tags: Vec<String> = Vec::new();
    let mut dark = false;
    let mut bright = false;
    let mut has_motion = false;
    let mut has_static = false;
    for raw in body.split(',') {
        let tag = raw.trim().to_uppercase();
        if tag.is_empty() { continue; }
        if !VISION_TAGS.contains(&tag.as_str()) {
            eprintln!("[HIPPOCAMPUS] vision reject reason=unknown_tag tag={}", tag);
            return None;
        }
        match tag.as_str() {
            "DARK" => dark = true,
            "BRIGHT" => bright = true,
            "MOTION" => has_motion = true,
            "STATIC" => has_static = true,
            _ => {}
        }
        tags.push(tag);
        if tags.len() > 6 {
            eprintln!("[HIPPOCAMPUS] vision reject reason=too_many_tags");
            return None;
        }
    }
    if tags.is_empty() { return None; }
    if dark && bright {
        eprintln!("[HIPPOCAMPUS] vision reject reason=dark_and_bright");
        return None;
    }
    if dark && luma >= 45 {
        eprintln!("[HIPPOCAMPUS] vision reject reason=dark_tag_but_luma_high luma={}", luma);
        return None;
    }
    if bright && luma < 45 {
        eprintln!("[HIPPOCAMPUS] vision reject reason=bright_tag_but_luma_low luma={}", luma);
        return None;
    }
    if has_motion && motion < 12 {
        eprintln!("[HIPPOCAMPUS] vision reject reason=motion_tag_but_static motion={}", motion);
        return None;
    }
    if has_static && motion >= 12 {
        eprintln!("[HIPPOCAMPUS] vision reject reason=static_tag_but_moving motion={}", motion);
        return None;
    }
    Some(tags.join(","))
}

fn hippocampus_enqueue(evidence: String, kind: String, evidence_seq: Vec<i64>) {
    hippocampus_enqueue_metrics(evidence, kind, evidence_seq, None)
}

fn hippocampus_enqueue_metrics(evidence: String, kind: String, evidence_seq: Vec<i64>, metrics: Option<(i64, i64, i64)>) {
    if !HIPPOCAMPUS_ENABLED.load(Ordering::Relaxed) { return; }
    if evidence.trim().is_empty() { return; }
    let now = now_millis();
    let kind_label = kind.clone();
    let mut q = HIPPOCAMPUS_QUEUE.lock().unwrap();
    if q.len() >= 8 {
        let dropped = q.pop_front();
        daemon_log(&format!("[HIPPOCAMPUS] queue full, dropped oldest kind={}",
                            dropped.map(|j| j.kind).unwrap_or_default()));
    }
    q.push_back(HippocampusJob { evidence, kind, enqueued_ms: now, evidence_seq, metrics });
    let depth = q.len();
    drop(q);
    daemon_log(&format!("[HIPPOCAMPUS] enqueued kind={} queue={}", kind_label, depth));
}

fn hippocampus_stub_response(evidence: &str) -> Option<String> {
    if let Ok(custom) = env::var("TEMPLE_HIPPOCAMPUS_STUB_RESPONSE") {
        if !custom.is_empty() { return Some(custom); }
    }
    let excerpt: String = evidence.chars().take(40).collect();
    Some(format!("TRACE: {}", excerpt))
}

/// Strict literal-substring validator. Every emitted body must appear verbatim
/// (case-insensitive) inside the evidence bytes; otherwise reject.
fn validate_hippocampus_response(response: &str, evidence: &str) -> Option<(String, String)> {
    let response = response.trim();
    if response.is_empty() || response.eq_ignore_ascii_case("SKIP") { return None; }
    let ev = evidence.to_lowercase();
    for line in response.lines() {
        let line = line.trim();
        if line.is_empty() { continue; }
        let (kind, body) = if let Some(rest) = line.strip_prefix("TRACE:") { ("TRACE", rest.trim()) }
            else if let Some(rest) = line.strip_prefix("CONSOLIDATE:") { ("CONSOLIDATE", rest.trim()) }
            else if let Some(rest) = line.strip_prefix("SUPERSEDE:") { ("SUPERSEDE", rest.trim()) }
            else { continue; };
        let body = body.trim_matches('"').trim();
        if body.is_empty() { continue; }
        let needle = body.to_lowercase();
        if ev.contains(&needle) {
            return Some((kind.to_string(), body.to_string()));
        }
        eprintln!("[HIPPOCAMPUS] reject reason=unsupported_text kind={} body={}", kind, body.chars().take(60).collect::<String>());
    }
    None
}

fn emit_hippocampus_nudge(stream: &Arc<Mutex<UnixStream>>) {
    if let Ok(mut s) = stream.lock() {
        let _ = writeln!(s, ",scratch {} 200", HIPPOCAMPUS_SCRATCH_REG);
        let _ = s.flush();
    }
}

fn hippocampus_worker_loop(stream_lock: Arc<Mutex<UnixStream>>) {
    loop {
        thread::sleep(Duration::from_millis(400));
        if !HIPPOCAMPUS_ENABLED.load(Ordering::Relaxed) { continue; }
        if CORTEX_BUSY.load(Ordering::Relaxed) { continue; }
        let job = {
            let mut q = HIPPOCAMPUS_QUEUE.lock().unwrap();
            q.pop_front()
        };
        let Some(job) = job else { continue; };
        let now = now_millis();
        if now - job.enqueued_ms > 60_000 {
            eprintln!("[HIPPOCAMPUS] drop stale age_ms={} kind={}", now - job.enqueued_ms, job.kind);
            continue;
        }
        if job.kind == "CONSOLIDATE" {
            let last = LAST_CONSOLIDATION_MS.load(Ordering::Relaxed);
            if last != 0 && now - last < 60_000 {
                eprintln!("[HIPPOCAMPUS] consolidation rate-limited age_ms={}", now - last);
                continue;
            }
        }
        if job.kind == "VISION" {
            if !HIPPOCAMPUS_VISION_ENABLED.load(Ordering::Relaxed) { continue; }
            let cd = VISION_COOLDOWN_MS.load(Ordering::Relaxed);
            let last = LAST_VISION_MS.load(Ordering::Relaxed);
            if cd > 0 && last != 0 && now - last < cd {
                eprintln!("[HIPPOCAMPUS] vision rate-limited age_ms={}", now - last);
                continue;
            }
            let (motion, luma, hue) = job.metrics.unwrap_or((0, 0, 0));
            let response = if HIPPOCAMPUS_STUB.load(Ordering::Relaxed) {
                hippocampus_vision_stub_response()
            } else {
                match capture_vision_jpeg() {
                    Some(jpeg) => {
                        let b64 = base64_encode(&jpeg);
                        let model = env::var("TEMPLE_HIPPOCAMPUS_MODEL").unwrap_or_else(|_| HIPPOCAMPUS_MODEL_DEFAULT.into());
                        ask_ollama_vision(&model, VISION_PROMPT, &b64)
                    }
                    None => None,
                }
            };
            if let Some(resp) = response {
                if let Some(tags) = validate_vision_response(&resp, motion, luma) {
                    let author = "hippocampus:lfm3-omni";
                    let key = format!("vision_{}", now);
                    let text = format!("VISION: {} [motion={} luma={} hue={}]", tags, motion, luma, hue);
                    if append_mem_row("VISION", author, &key, &text, "", 524_288).is_some() {
                        LAST_VISION_MS.store(now, Ordering::Relaxed);
                        emit_hippocampus_nudge(&stream_lock);
                        eprintln!("[HIPPOCAMPUS] vision committed tags={} motion={} luma={}", tags, motion, luma);
                    }
                }
            }
            continue;
        }
        let response = if HIPPOCAMPUS_STUB.load(Ordering::Relaxed) {
            hippocampus_stub_response(&job.evidence)
        } else {
            let model = env::var("TEMPLE_HIPPOCAMPUS_MODEL").unwrap_or_else(|_| HIPPOCAMPUS_MODEL_DEFAULT.into());
            let prompt = format!("Evidence:\n{}\n\nEmit ONE row or SKIP.", job.evidence);
            ask_ollama_hippocampus(&model, &prompt, HIPPOCAMPUS_SYSTEM_PROMPT)
        };
        let Some(response) = response else {
            // Ollama busy or failed: put it back once; drop if still failing.
            if now - job.enqueued_ms < 30_000 {
                let mut q = HIPPOCAMPUS_QUEUE.lock().unwrap();
                if q.len() < 8 { q.push_back(job); }
            }
            continue;
        };
        match validate_hippocampus_response(&response, &job.evidence) {
            Some((kind, body)) => {
                let author = "hippocampus:lfm3-omni";
                let key = format!("hippo_{}", now);
                let potency = if kind == "CONSOLIDATE" { 1_048_576 } else { 681_574 };
                let evidence_json = job.evidence_seq.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(",");
                let text = if evidence_json.is_empty() { body } else { format!("{} [evidence_seq:{}]", body, evidence_json) };
                if append_mem_row(&kind, author, &key, &text, "", potency).is_some() {
                    if kind == "CONSOLIDATE" { LAST_CONSOLIDATION_MS.store(now, Ordering::Relaxed); }
                    emit_hippocampus_nudge(&stream_lock);
                    eprintln!("[HIPPOCAMPUS] committed kind={} text={}", kind, text.chars().take(70).collect::<String>());
                }
            }
            None => {}
        }
    }
}

/// Layer 1 ear gate: only owner-addressed speech may wake the cortex.
/// Returns (pass, matched_wake_word).
fn ear_gate_check(transcript: Option<&str>) -> (bool, Option<String>) {
    if PTT_ARMED.swap(false, Ordering::Relaxed) {
        return (true, None);
    }
    let Some(t) = transcript else { return (false, None); };
    let up = t.to_uppercase();
    for w in ["TEMPLE", "GEORGE", "ALICE"] {
        if up.contains(w) { return (true, Some(w.to_string())); }
    }
    (false, None)
}

/// Combined Layer 1 (wake word/PTT) + Layer 2 (owner voiceprint) decision.
/// Returns (wake_ok, ptt, speaker_label, matched_wake_word, distance, threshold).
fn combined_ear_gate(transcript: Option<&str>, wav: Option<&str>) -> (bool, bool, String, Option<String>, f64, f64) {
    let ptt = PTT_ARMED.swap(false, Ordering::Relaxed);
    let (l1, wake) = if ptt { (true, Some("PTT".to_string())) } else { ear_gate_check(transcript) };
    let mut owner: Option<bool> = None;
    let mut dist = 0.0f64;
    let mut thr = 0.0f64;
    if l1 && !ptt && voice_id_enabled() {
        if let Some((o, d, t)) = voice_identity(wav) {
            owner = Some(o); dist = d; thr = t;
        }
    }
    let speaker = match owner {
        Some(true) => "owner:GEORGE".to_string(),
        Some(false) => "background:OTHER".to_string(),
        None => if ptt { "owner:GEORGE".to_string() } else { "unknown".to_string() },
    };
    let wake_ok = l1 && owner != Some(false);
    (wake_ok, ptt, speaker, wake, dist, thr)
}

fn novelty_cortex_wakeup(
    stream_lock: &Arc<Mutex<UnixStream>>,
    reason: &str,
    scratch: [i64; 8],
    speak_enabled: bool,
    voice: &str,
) {
    let now = now_millis();
    let last = LAST_CORTEX_WAKEUP_MS.load(Ordering::Relaxed);
    if now - last < 15_000 { return; }
    // A motion/audio spike is not sight. Never claim "I see you..." when the
    // ring-0 biometric label says nobody is in frame.
    if STIG_LABEL.load(Ordering::Relaxed) == 0
        && (reason.starts_with("SEE_CHANGE") || reason.contains("WAVE")) { return; }
    // Tier 1 direct audio reflex (LFM3-Omni) — one voice, no Whisper/TTS chain.
    if (reason.starts_with("HEAR_SPIKE") || reason.starts_with("SEE_CHANGE"))
        && env::var("TEMPLE_OMNI_REFLEX").map(|v| v != "0").unwrap_or(true)
        && !voice_stub()
        && env::var("TEMPLE_TEST_MODE").map(|v| v != "1").unwrap_or(true)
    {
        if omni_reflex_turn(stream_lock, reason, scratch, speak_enabled, voice) { return; }
    }
    if reason.starts_with("HEAR_SPIKE") && EAR_GATE_ENABLED.load(Ordering::Relaxed) {
        let stub = env::var("TEMPLE_EAR_GATE_STUB").map(|v| v == "1").unwrap_or(false) || voice_stub();
        let (transcript, wav) = if stub {
            (env::var("TEMPLE_EAR_GATE_STUB_TRANSCRIPT").ok(), None)
        } else {
            let wav_path = "/tmp/temple_ear_gate.wav";
            if record_wav(3, wav_path) {
                (whisper_transcribe(wav_path), Some(wav_path.to_string()))
            } else {
                (None, None)
            }
        };
        let (wake_ok, ptt, speaker, wake, dist, thr) = combined_ear_gate(transcript.as_deref(), wav.as_deref());
        if !wake_ok {
            let t = transcript.unwrap_or_default();
            let mut last_bg = LAST_BACKGROUND_TRANSCRIPT.lock().unwrap();
            if !t.is_empty() && *last_bg != t {
                *last_bg = t.clone();
                let _ = append_mem_row("TRACE", "ear:host", "background_audio",
                                       &format!("HEARD background speaker=\"{}\" transcript={}", speaker, t), "", 131_072);
            }
            let why = if speaker == "background:OTHER" { "background_speaker" } else { "no_wake_word" };
            eprintln!("[EAR] gate block reason={} speaker={} distance={:.3} transcript={:?}",
                why, speaker, dist, t.chars().take(80).collect::<String>());
            return;
        }
        eprintln!("[EAR] gate pass wake={:?} speaker={} distance={:.3} threshold={:.3} ptt={}", wake, speaker, dist, thr, ptt);
    }
    if CORTEX_BUSY.swap(true, Ordering::Relaxed) { return; }
    LAST_CORTEX_WAKEUP_MS.store(now, Ordering::Relaxed);

    let model = CURRENT_CORTEX.lock().unwrap().clone();
    let prompt = format!(
        "Autonomous novelty event: {}. Senses SEE={} MOTION={} LIGHT={} HUE={} HEAR={} ENERGY={} HEALTH={}. \
         React with ONE short first-person Ring-0 command. Prefer: say <UPPERCASE SHORT REACTION>. \
         If the event is NO_FACE_OWNER_LEFT, reply EXACTLY: say I DON'T SEE YOU GEORGE \
         If a visual/hud change helps, you may use patch frame ...;0. No markdown.",
        reason, scratch[1], scratch[2], scratch[3], scratch[4], scratch[5], scratch[6], scratch[7]
    );
    let cmd = ask_ollama(&model, &prompt, SYSTEM_PROMPT)
        .unwrap_or_else(|| "say I NOTICE SOMETHING".to_string());
    let mut clean = sanitize_llm_cmd(&cmd);
    if clean.is_empty() { clean = "say I NOTICE SOMETHING".to_string(); }
    if !clean.starts_with("say ") && !clean.starts_with("jit ") && !clean.starts_with("patch ") {
        clean = format!("say {}", clean.replace('\n', " "));
    }
    let (ok, _) = exorcist_validate(&clean);
    if ok {
        {
            let mut lc = LAST_CORTEX_ACTION.lock().unwrap();
            *lc = clean.clone();
        }
        write_awareness_ledger(&scratch, &format!("novelty:{}", reason));
        if let Ok(mut s) = stream_lock.lock() {
            let _ = writeln!(s, "{}", clean);
        }
        if speak_enabled && clean.starts_with("say ") {
            speak(&clean[4..], voice);
        }
        if clean.starts_with("say ") {
            push_creature_frame(stream_lock, CREATURE_FRAME);
        }
        eprintln!("[NOVELTY] {} -> {}", reason, clean);
        // r19e: the terminal line above was stderr-only, so the daemon log
        // never contained it and presence_metrics' absence column was always
        // zero even when the creature spoke. Same suffix as every other line.
        daemon_log(&format!("[NOVELTY] {} -> {}", reason, clean));
    }
    CORTEX_BUSY.store(false, Ordering::Relaxed);
}

fn exorcist_validate(cmd: &str) -> (bool, &'static str) {
    let s = cmd.trim();
    if s.is_empty() {
        return (false, "empty command");
    }
    if s.len() > 500 {
        return (false, "command exceeds 500 chars (shell line buffer)");
    }
    // HolyRust JIT grammar guard: cortex models drift into TempleOS HolyC and
    // emit `frame 0x... { return 0; }`, which the ring-0 JIT cannot parse.
    // Catch it here, before any bytes cross COM1 into Ring 0.
    let lower = s.to_lowercase();
    if lower.contains("frame 0x") || lower.contains("frame 0X") {
        return (false, "HolyC frame declarations are not valid HolyRust JIT code");
    }
    if s.split(|c: char| c.is_whitespace() || c == '(' || c == ';')
        .any(|w| w == "return")
    {
        return (false, "`return` is not valid in HolyRust JIT code");
    }
    // The prompt defines `save <name> <code>` (two args). Models invent a
    // third quoted arg like `save name "TYPE" "code"`; reject it here.
    if s.starts_with("save ") {
        let rest = s[5..].trim_start();
        let mut parts = rest.splitn(2, char::is_whitespace);
        let name = parts.next().unwrap_or("");
        let code = parts.next().unwrap_or("").trim();
        if name.starts_with('"') || code.starts_with('"') || code.is_empty() {
            return (false, "save takes exactly two args: save <name> <code> (no quotes)");
        }
    }
    if s.contains("||") || s.contains("&&") {
        return (false, "logical || and && not supported; use nested if");
    }
    if s.contains(">>") || s.contains("<<") {
        return (false, "shift >> and << not supported; use /2 or *2");
    }
    if s.contains("**") {
        return (false, "power ** not supported");
    }
    if s.contains("for ") {
        return (false, "for loops not supported; use while");
    }
    if s.matches('(').count() != s.matches(')').count() {
        return (false, "unbalanced parentheses");
    }
    if s.matches('{').count() != s.matches('}').count() {
        return (false, "unbalanced braces");
    }

    let math_ops = s.chars().filter(|c| matches!(c, '+' | '-' | '*' | '/' | '%' | '&' | '|' | '^' | '<' | '>')).count();
    let max_ops = if s.starts_with("patch ") { 48 } else { 16 };
    if math_ops > max_ops {
        return (false, "too many math ops");
    }

    (true, "ok")
}

/// Wait for the Ring-0 COM1 shell prompt (`holy> `) before issuing commands.
/// Prevents writes landing while the kernel is still booting (no `unknown:` replies).
fn wait_for_prompt(stream: &mut UnixStream, timeout: Duration) -> bool {
    stream.set_read_timeout(Some(timeout)).ok();
    let mut buf = String::new();
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        let mut tmp = [0u8; 1024];
        match stream.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => {
                buf.push_str(&String::from_utf8_lossy(&tmp[..n]));
                if buf.contains("holy> ") {
                    return true;
                }
            }
            Err(_) => break,
        }
    }
    buf.contains("holy> ")
}

/// Re-install the living creature frame after a `say` cleared the frame hook.
fn push_creature_frame(lock: &Arc<Mutex<UnixStream>>, frame: &str) -> bool {
    let mut guard = lock.lock().unwrap();
    let mut stream = &mut *guard;
    // reset speech state to rest (scratch[7]=1) before re-installing the creature frame
    let _ = writeln!(stream, "jit host(9,7,1,0);0");
    let ok = writeln!(stream, "{}", frame).is_ok();
    thread::sleep(Duration::from_millis(150));
    let _ = drain_socket(stream);
    ok
}

/// Strip shell command tokens (e.g. `/no_think`, `/model`) the model may echo back.
fn sanitize_llm_cmd(cmd: &str) -> String {
    let toks: Vec<&str> = cmd.split_whitespace().collect();
    let kept: Vec<&str> = toks
        .iter()
        .filter(|t| !t.starts_with('/') && !t.to_lowercase().starts_with("/no"))
        .cloned()
        .collect();
    kept.join(" ").trim().replace("**", "").trim().to_string()
}

fn boot_greeting_prompt() -> String {
    format!(
        "Situation: TempleRust just booted. Owner: {}. Generate ONE short FIRST-PERSON spoken greeting (4-7 words, ALL UPPERCASE) for George. Reply with ONLY: say <GREETING>.",
        get_owner_name()
    )
}

static CONVERSATION: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
const HISTORY_CAP: usize = 8;

fn ask_ollama(model: &str, prompt: &str, system: &str) -> Option<String> {
    ask_ollama_full(model, prompt, system, 120, None, false)
}

fn ask_ollama_hippocampus(model: &str, prompt: &str, system: &str) -> Option<String> {
    ask_ollama_full(model, prompt, system, 8, Some("0"), true)
}

fn ask_ollama_full(model: &str, prompt: &str, system: &str, timeout_secs: u64, keep_alive: Option<&str>, try_lock: bool) -> Option<String> {
    let _guard = if try_lock {
        OLLAMA_IN_FLIGHT.try_lock().ok()?
    } else {
        OLLAMA_IN_FLIGHT.lock().unwrap()
    };
    // Build messages: system + bounded conversation history + current user.
    let mut msgs = String::new();
    msgs.push_str(&format!("{{\"role\": \"system\", \"content\": {}}}", serde_json_string(system)));
    let hist = CONVERSATION.lock().unwrap().clone();
    for (u, a) in &hist {
        msgs.push_str(&format!(
            ",{{\"role\": \"user\", \"content\": {}}},{{\"role\": \"assistant\", \"content\": {}}}",
            serde_json_string(u), serde_json_string(a)
        ));
    }
    msgs.push_str(&format!(",{{\"role\": \"user\", \"content\": {}}}", serde_json_string(prompt)));

    let payload = if let Some(ka) = keep_alive {
        format!(
            "{{\"model\": \"{}\", \"messages\": [{}], \"temperature\": 0.2, \"stream\": false, \"think\": false, \"keep_alive\": \"{}\"}}",
            model, msgs, ka
        )
    } else {
        format!(
            "{{\"model\": \"{}\", \"messages\": [{}], \"temperature\": 0.2, \"stream\": false, \"think\": false}}",
            model, msgs
        )
    };

    let mut stream = TcpStream::connect("127.0.0.1:11434").ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(timeout_secs))).ok();
    stream.set_write_timeout(Some(Duration::from_secs(10))).ok();
    let req = format!(
        "POST /v1/chat/completions HTTP/1.1\r\nHost: localhost:11434\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        payload.len(),
        payload
    );
    stream.write_all(req.as_bytes()).ok()?;
    let mut resp = String::new();
    let mut buf = [0u8; 4096];
    loop {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => resp.push_str(&String::from_utf8_lossy(&buf[..n])),
            Err(_) => break,
        }
    }

    if let Some(pos) = resp.find("\"content\":") {
        if let Some(ans) = extract_json_string(&resp[pos + 10..]) {
            let ans = strip_think(&ans).trim().to_string();
            // record turn (bounded); no /command tokens leaking is handled downstream
            let mut h = CONVERSATION.lock().unwrap();
            h.push((prompt.to_string(), ans.clone()));
            let len = h.len();
            if len > HISTORY_CAP { let drop = len - HISTORY_CAP; h.drain(0..drop); }
            return Some(ans);
        }
    }
    None
}

/// Extract a JSON string value (with escapes incl. \uXXXX) from `src`, which must start at the value.
fn extract_json_string(src: &str) -> Option<String> {
    let src = src.trim_start();
    if !src.starts_with('"') { return None; }
    let body = &src[1..];
    let mut escaped = false;
    let mut end = None;
    for (i, c) in body.char_indices() {
        if escaped { escaped = false; continue; }
        if c == '\\' { escaped = true; continue; }
        if c == '"' { end = Some(i); break; }
    }
    let end = end?;
    Some(json_unescape(&body[..end]))
}

fn json_unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let b = s.as_bytes();
    let mut i = 0usize;
    while i < b.len() {
        if b[i] == b'\\' && i + 1 < b.len() {
            i += 1;
            match b[i] {
                b'"' => out.push('"'), b'\\' => out.push('\\'), b'/' => out.push('/'),
                b'n' => out.push('\n'), b'r' => out.push('\r'), b't' => out.push('\t'),
                b'b' => out.push('\u{0008}'), b'f' => out.push('\u{000C}'),
                b'u' => {
                    if i + 4 < b.len() {
                        if let Ok(cp) = u32::from_str_radix(&s[i + 1..i + 5], 16) {
                            if let Some(ch) = char::from_u32(cp) { out.push(ch); }
                        }
                        i += 4;
                    }
                }
                _ => out.push(b[i] as char),
            }
            i += 1;
            continue;
        }
        // copy UTF-8 char at i
        let start = i;
        i += 1;
        while i < b.len() && (b[i] & 0xC0) == 0x80 { i += 1; }
        out.push_str(&s[start..i]);
    }
    out
}

fn strip_think(s: &str) -> String {
    let mut out = s.to_string();
    while let Some(a) = out.find("<think>") {
        if let Some(b) = out[a..].find("</think>") {
            out = format!("{}{}", &out[..a], &out[a + b + 8..]);
        } else {
            out = out[..a].to_string();
            break;
        }
    }
    out
}

/// Query Ollama `GET /api/tags` for the list of available model names.
fn list_ollama_models() -> Vec<String> {
    let mut stream = match TcpStream::connect("127.0.0.1:11434") { Ok(s) => s, Err(_) => return Vec::new() };
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
    let req = "GET /api/tags HTTP/1.1\r\nHost: localhost:11434\r\nConnection: close\r\n\r\n";
    if stream.write_all(req.as_bytes()).is_err() { return Vec::new(); }
    let mut resp = String::new();
    let mut buf = [0u8; 8192];
    loop {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => resp.push_str(&String::from_utf8_lossy(&buf[..n])),
            Err(_) => break,
        }
    }
    let mut names = Vec::new();
    let mut rest = resp.as_str();
    while let Some(pos) = rest.find("\"name\":") {
        rest = &rest[pos + 7..];
        let inner = rest.trim_start();
        if !inner.starts_with('"') { continue; }
        let inner = &inner[1..];
        if let Some(end) = inner.find('"') {
            names.push(inner[..end].to_string());
            rest = &inner[end + 1..];
        } else { break; }
    }
    names
}

fn serde_json_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Commands the bridge forwards straight to Ring-0 with no bridge-side effects.
/// Commands with side effects (say->speak+frame reinstall, jit/patch/save/exec
/// exorcist+drain, model switch, etc.) are handled by their dedicated blocks.
fn is_pure_kernel_passthrough(cmd: &str) -> bool {
    let lower = cmd.to_lowercase();
    const BUILTINS: &[&str] = &[
        "help", "clear", "about", "color", "varoom", "flapbat", "doodle",
        "maze", "blocks", "pong", "tictactoe", "ttt", "inspect", "presets",
        "oracle", "evolve", "unpatch", "faultprobe", "faulttest", "faultmark",
        "reboot", "redsea", "atapeek", "dir", "type", "tree", "games", "gr",
        "doc", "doldoc", "afteregypt", "horeb", "god", "sprite", "scrolltest", "scratchshow",
        "time", "heatmap", "face none",
    ];
    if BUILTINS.contains(&lower.as_str()) {
        return true;
    }
    const PREFIXES: &[&str] = &[
        "dir ", "type ", "tree ", "doc ", "doldoc ", "atapeek ", "sprite ",
        "oracle ", "evolve ", "presets ", "scrolltest ", "scroll ",
        "dmn ", "heatmap ", "face ",
    ];
    for p in PREFIXES {
        if lower.starts_with(p) {
            return true;
        }
    }
    false
}

fn is_builtin_ring0(cmd: &str) -> bool {
    is_pure_kernel_passthrough(cmd) || {
        let lower = cmd.to_lowercase();
        const BUILTINS: &[&str] = &[
            "demo", "cube", "3d", "reset", "ls", "arena", "k",
            "afteregypt", "horeb", "god",
        ];
        if BUILTINS.contains(&lower.as_str()) {
            return true;
        }
        const PREFIXES: &[&str] = &[
            "say ", "save frame ", "save ", "exec ",
            "frame ", "patch frame ", "patch cmd ", "run ", "run", "jit ", "host(", ",",
        ];
        PREFIXES.iter().any(|p| lower.starts_with(p))
    }
}

fn drain_socket(stream: &mut UnixStream) -> String {
    let mut buf = [0u8; 4096];
    let mut out = String::new();
    // 3000ms first-read to tolerate kernel busy periods; 300ms for subsequent chunks.
    stream.set_read_timeout(Some(Duration::from_millis(3000))).ok();
    let mut first = true;
    while let Ok(n) = stream.read(&mut buf) {
        if n == 0 { break; }
        out.push_str(&String::from_utf8_lossy(&buf[..n]));
        if first {
            stream.set_read_timeout(Some(Duration::from_millis(300))).ok();
            first = false;
        }
        if out.contains("holy> ") { break; }
    }
    if out.contains("=== TEMPLE RUST") || out.contains("INFO : Framebuffer info") || out.contains("=== TEMPLE RUST 0.5") { REBOOT_SEEN.store(true, Ordering::Relaxed); }
    out
}

fn record_boot_count() -> i64 {
    let path = PathBuf::from(env::var("HOME").unwrap_or_else(|_| ".".into())).join(".temple_rust_boot_count");
    let mut count = 0i64;
    if let Ok(s) = fs::read_to_string(&path) {
        count = s.trim().parse::<i64>().unwrap_or(0);
    }
    count += 1;
    let _ = fs::write(&path, count.to_string());
    count
}

fn get_owner_name() -> String {
    env::var("USER")
        .or_else(|_| env::var("LOGNAME"))
        .unwrap_or_else(|_| "GEORGE".into())
        .to_uppercase()
}

fn load_persistence() {
    let path = persist_path();
    let data = match std::fs::read_to_string(&path) { Ok(d) => d, Err(_) => return };
    for line in data.lines() {
        let line = line.trim();
        if line.is_empty() { continue; }
        let mut parts = line.splitn(2, ' ');
        let tag = parts.next().unwrap_or("");
        let rest = parts.next().unwrap_or("").trim();
        match tag {
            "MASK" => {
                if let Ok(v) = rest.parse::<i64>() { STAT_MASK.store(v, Ordering::Relaxed); }
            }
            "OWNER" => {
                if !rest.is_empty() {
                    let mut o = OWNER.lock().unwrap();
                    if let Some(o) = o.as_mut() { o.set(rest.as_bytes()); }
                            let mut r = RAW_STATE.lock().unwrap();
                    if let Some(r) = r.as_mut() { r.owner_known = 1; }
                }
            }
            _ => {}
        }
    }
}

fn save_persistence() {
    use std::io::Write;
    let mut out = String::new();
    out.push_str(&format!("MASK {}\n", STAT_MASK.load(Ordering::Relaxed)));
    {
        let o = OWNER.lock().unwrap();
        if let Some(o) = o.as_ref() {
            if o.known {
                out.push_str(&format!("OWNER {}\n", String::from_utf8_lossy(o.as_bytes())));
            }
        }
    }
    let _ = std::fs::write(persist_path(), out);
}

fn persist_path() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()))
        .join(".temple_rust_reflex.tab")
}

fn main() {
    println!("=== TempleRust Native Host Bridge (Rust) ===");
    let args: Vec<String> = env::args().collect();
    let speak_enabled = args.iter().any(|a| a == "--speak");
    let voice = env::var("TEMPLE_VOICE").unwrap_or_else(|_| "Reed".into());
    let mut current_model = env::var("TEMPLE_LLM_MODEL").unwrap_or_else(|_| "eriktonon/bonsai-2-uncensored:9b".into());
    *CURRENT_CORTEX.lock().unwrap() = current_model.clone();
    let test_mode = env::var("TEMPLE_TEST_MODE").map(|v| v == "1").unwrap_or(false);
    let sock_path = env::var("TEMPLE_SOCK").unwrap_or_else(|_| SOCK_PATH.into());
    let hippo_stub = env::var("TEMPLE_HIPPOCAMPUS_STUB").map(|v| v == "1").unwrap_or(false);
    let hippo_req = env::var("TEMPLE_HIPPOCAMPUS").map(|v| v == "1").unwrap_or(false);
    // Opt-in only: stub flips it on for gates; plain TEST_MODE forces it off.
    let hippo_enabled = (hippo_stub || hippo_req) && (!test_mode || hippo_stub);
    HIPPOCAMPUS_ENABLED.store(hippo_enabled, Ordering::Relaxed);
    HIPPOCAMPUS_STUB.store(hippo_stub, Ordering::Relaxed);
    let hippo_vision = env::var("TEMPLE_HIPPOCAMPUS_VISION").map(|v| v == "1").unwrap_or(false) && hippo_enabled;
    HIPPOCAMPUS_VISION_ENABLED.store(hippo_vision, Ordering::Relaxed);
    if let Ok(cd) = env::var("TEMPLE_HIPPOCAMPUS_VISION_COOLDOWN_MS") {
        if let Ok(v) = cd.parse::<i64>() { VISION_COOLDOWN_MS.store(v, Ordering::Relaxed); }
    }
    println!("[HIPPOCAMPUS] enabled={} stub={} vision={} (opt-in; TEMPLE_HIPPOCAMPUS=1)", hippo_enabled, hippo_stub, hippo_vision);
    let ear_gate = env::var("TEMPLE_EAR_GATE").map(|v| v == "1").unwrap_or(!test_mode);
    EAR_GATE_ENABLED.store(ear_gate, Ordering::Relaxed);
    let voice_id = (env::var("TEMPLE_VOICE_ID").map(|v| v == "1").unwrap_or(false) || voice_stub())
        && (!test_mode || voice_stub());
    VOICE_ID_ENABLED.store(voice_id, Ordering::Relaxed);
    println!("[EAR] identity gate={} (wake word TEMPLE/GEORGE/ALICE or PTT)", ear_gate);
    println!("[VOICE] identity={} stub={} path={}", voice_id, voice_stub(), voiceprint_path().display());

    println!("[BRIDGE] Connecting to {} ...", sock_path);
    let connect_deadline = std::time::Instant::now() + Duration::from_secs(30);
    let mut stream = loop {
        match UnixStream::connect(&sock_path) {
            Ok(s) => break s,
            Err(e) => {
                let retryable = e.kind() == std::io::ErrorKind::ConnectionRefused
                    || e.kind() == std::io::ErrorKind::NotFound;
                if !retryable || std::time::Instant::now() >= connect_deadline {
                    eprintln!("[BRIDGE] Cannot connect to {}: {}", sock_path, e);
                    eprintln!("[BRIDGE] Start TempleRust with ./run.sh llm first.");
                    std::process::exit(1);
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    };

    println!("[BRIDGE] Connected to Ring-0 OS via COM1.");
    println!("[BRIDGE] Active Cortex: {}", current_model);
    if speak_enabled {
        println!("[BRIDGE] Voice output ON (lfm3-omni 24kHz; say -v {} offline fallback)", voice);
    }
    println!("[BRIDGE] Controls: 'listen', 'sense', 'mirror', 'creature', 'wave', 'ear on', 'ear off', 'quit'");

    let _ = wait_for_prompt(&mut stream, Duration::from_secs(20));
    println!("[BRIDGE] COM1 handshake: holy> prompt seen, safe to send commands.");

    // init reflex state
    *SIM_SCRATCH.lock().unwrap() = Some([0; 8]);
    *OWNER.lock().unwrap() = Some(OwnerStore::new());
    *EDIT_OVERLAY.lock().unwrap() = Some(EditOverlay::new());
    *WT.lock().unwrap() = Some(WTableSpinalCord::new());
    *RAW_STATE.lock().unwrap() = Some(CreatureRawState::default());
    *LAST_SENT.lock().unwrap() = Some([-1; 8]);

    load_persistence();

    let stream_lock = Arc::new(Mutex::new(stream));

    // Persistent VLookup: re-inject stored biometric means into the RAM-only
    // ring-0 vault so a fresh QEMU boot already knows George.
    vault_replay(&stream_lock);
    if !test_mode {
        // The visual body and the kernel-enforced JIT lease come alive with
        // the organism. Gates run with TEMPLE_TEST_MODE and stay unaffected.
        let _ = stig_send(&stream_lock, "heatmap on");
        let _ = stig_send(&stream_lock, "lease on");
    }

    // Boot glance & immediate canvas push (zero latency)
    let boot_count = record_boot_count();
    let boot_fallback = if boot_count == 1 {
        format!("say HELLO {} I AM AWAKE", get_owner_name())
    } else {
        "say WELCOME BACK GEORGE".to_string()
    };
    let boot_cmd = if test_mode {
        boot_fallback.clone()
    } else {
        match ask_ollama(&current_model, &boot_greeting_prompt(), SYSTEM_PROMPT) {
            Some(r) => {
                let s = sanitize_llm_cmd(&r);
                if s.starts_with("say ") { s }
                else if s.is_empty() { boot_fallback }
                else { format!("say {}", s) }
            }
            None => boot_fallback,
        }
    };

    // Install greeting, then cross-reboot skill replay, then creature frame.
    if let Ok(mut s) = stream_lock.lock() { let _ = writeln!(s, "{}", boot_cmd); }
    load_memory_tip();
    if !test_mode { sync_scars_to_memory(); }
    replay_memory_skills(&stream_lock);
    push_creature_frame(&stream_lock, CREATURE_FRAME);
    println!("[CANVAS] Pushed scratch reset (scratch[7]=1); no creature face installed (face removal).");

    if speak_enabled && boot_cmd.starts_with("say ") {
        speak(&boot_cmd[4..], &voice);
    }

    // Background sensory daemon: 1.5s audio/battery, 3.0s camera, quiet scratch ticks.
    // Disabled in TEMPLE_TEST_MODE so memory/replay gates stay deterministic.
    if !test_mode {
    println!("[SENSE] Continuous sensory daemon STARTED (1.5s audio, 3.0s camera, quiet scratch)");
    let daemon_stream = Arc::clone(&stream_lock);
    let daemon_speak = speak_enabled;
    let daemon_voice = voice.clone();
    thread::spawn(move || {
        let mut last_camera_ms: i64 = 0;
        let mut prev_see: i64 = -1;
        let mut prev_hear: i64 = -1;
        loop {
            if CORTEX_BUSY.load(Ordering::Relaxed) {
                thread::sleep(Duration::from_millis(500));
                continue;
            }
            let now = now_millis();
            let do_camera = now - last_camera_ms >= 3000;
            if do_camera { last_camera_ms = now; }
            let r = glance_ram(do_camera, true);

            if EAR_ENABLED.load(Ordering::Relaxed) && r.scratch[5] > 15 {
                daemon_log(&format!("[EAR] Heard room audio: {}%", r.scratch[5]));
            }

            let mut rebooted = false;
            if REBOOT_SEEN.swap(false, Ordering::Relaxed) {
                rebooted = true;
                if let Ok(mut s) = daemon_stream.lock() { let _ = writeln!(s, "{}", CREATURE_FRAME); }
            }

            let cur = r.scratch;
            let mut last = LAST_SENT.lock().unwrap().unwrap_or([-1; 8]);
            let changed = emit_quiet_scratch_delta(&daemon_stream, &cur, &mut last);
            *LAST_SENT.lock().unwrap() = Some(last);
            if changed { *LAST_SCRATCH.lock().unwrap() = cur; write_awareness_ledger(&cur, "sense"); }
            else { *LAST_SCRATCH.lock().unwrap() = cur; }

            if !CORTEX_BUSY.load(Ordering::Relaxed) {
                let st = current_masked_state();
                if let Some(rcmd) = fire_spinal_reflexes(&st) {
                    if let Ok(mut s) = daemon_stream.lock() { let _ = writeln!(s, "{}", rcmd); }
                    write_awareness_ledger(&cur, "reflex");
                }
            }

            // Novelty-triggered cortex wakeup (>=15s cooldown).
            // Presence comes from the ring-0 stigmergy identity label, not the
            // old motion-only SEE byte — so leaving the frame says "I don't see you".
            let label_now = STIG_LABEL.load(Ordering::Relaxed);
            let label_prev = PREV_STIG_LABEL.swap(label_now, Ordering::Relaxed);
            if label_now == 1 && label_prev == 0 {
                let thought = std::mem::take(&mut *DMN_THOUGHT.lock().unwrap());
                if !thought.is_empty() && daemon_speak {
                    speak(&format!("Welcome back. I thought: {}", thought), &daemon_voice);
                }
            }
            let see_now = label_now as i64;
            let hear_now = cur[5];
            let mut novelty: Option<String> = None;
            if rebooted { novelty = Some("REBOOT_SCAR".to_string()); }
            else if prev_see != -1 && see_now != prev_see {
                novelty = if see_now == 0 { Some("NO_FACE_OWNER_LEFT".to_string()) }
                          else { Some(format!("SEE_CHANGE {}->{}", prev_see, see_now)) };
            }
            else if prev_hear != -1 && hear_now >= 45 && prev_hear < 45 { novelty = Some(format!("HEAR_SPIKE {}", hear_now)); }
            prev_see = see_now;
            prev_hear = hear_now;

            if let Some(reason) = novelty {
                // Phase 1 evidence: text/senses only, no camera pixels.
                let evidence = format!(
                    "novelty {}\nlast_human: {}\nlast_cortex: {}\nscratch: [{},{},{},{},{},{},{},{}]",
                    reason,
                    LAST_HUMAN_UTTERANCE.lock().unwrap(),
                    LAST_CORTEX_ACTION.lock().unwrap(),
                    cur[0], cur[1], cur[2], cur[3], cur[4], cur[5], cur[6], cur[7]
                );
                hippocampus_enqueue(evidence, "TRACE".into(), vec![]);
                let ds = Arc::clone(&daemon_stream);
                let dv = daemon_voice.clone();
                let sc = cur;
                thread::spawn(move || {
                    novelty_cortex_wakeup(&ds, &reason, sc, daemon_speak, &dv);
                });
            }

            // Phase 2: motion-triggered vision enqueue (20s cooldown, opt-in).
            if HIPPOCAMPUS_VISION_ENABLED.load(Ordering::Relaxed) && cur[2] >= 12 {
                let last_v = LAST_VISION_ENQUEUE_MS.load(Ordering::Relaxed);
                if now - last_v >= 20_000 {
                    LAST_VISION_ENQUEUE_MS.store(now, Ordering::Relaxed);
                    let luma_now = LAST_LUMA.load(Ordering::Relaxed);
                    hippocampus_enqueue_metrics(
                        format!("vision trigger motion={} luma={} hue={}", cur[2], luma_now, cur[4]),
                        "VISION".into(), vec![], Some((cur[2], luma_now, cur[4])));
                }
            }

            thread::sleep(Duration::from_millis(1500));
        }
    });
    }

    // Stigmergic live hardware: quantized retina/cochlea -> ring-0 pheromone field.
    // Pixels and audio stay on the host; only 32+26 integers cross COM1.
    if !test_mode {
        let stig_stream = Arc::clone(&stream_lock);
        println!("[STIGMERGY] live hardware daemon STARTED (3s face + voice vectors)");
        thread::spawn(move || stigmergy_daemon(stig_stream));
        let mood_stream = Arc::clone(&stream_lock);
        println!("[MOOD] lfm3 subconscious loop STARTED (2s calm breath)");
        thread::spawn(move || mood_loop(mood_stream));
        let dmn_stream = Arc::clone(&stream_lock);
        let dmn_speak = speak_enabled;
        let dmn_voice = voice.clone();
        println!("[DMN] bath/sleep loop STARTED (5min absent, 15min cooldown)");
        thread::spawn(move || dmn_loop(dmn_stream, dmn_speak, dmn_voice));
    }

    // Background hippocampus worker (stigmergic memory consolidation).
    if hippo_enabled {
        let model = env::var("TEMPLE_HIPPOCAMPUS_MODEL").unwrap_or_else(|_| HIPPOCAMPUS_MODEL_DEFAULT.into());
        println!("[HIPPOCAMPUS] worker STARTED model={} (audio/text only; camera held for Phase 2)", model);
        let hippo_stream = Arc::clone(&stream_lock);
        thread::spawn(move || hippocampus_worker_loop(hippo_stream));
    }

    // Interactive CLI loop
    let stdin = std::io::stdin();
    let mut reader = stdin.lock();
    let mut line = String::new();

    // Check if stdin is a TTY (clean terminal mode; no FIFO fallback)
    let is_tty = std::io::stdin().is_terminal();

    loop {
        if is_tty {
            print!("\n[mutate] > ");
            std::io::stdout().flush().ok();
        }
        line.clear();

        match reader.read_line(&mut line) {
            Err(_) => break,
            Ok(0) => {
                thread::sleep(Duration::from_millis(500));
                continue;
            }
            Ok(_) => {}
        }

        let goal = line.trim();
        if goal.is_empty() {
            continue;
        }

        let goal_lower = goal.to_lowercase();
        if goal_lower == "quit" || goal_lower == "exit" {
            save_persistence();
            println!("[BRIDGE] Exiting.");
            break;
        }

        // r19e: Terry's `Auto` -- machine-timed mark replay. Type once, walk
        // away; the bridge emits both endpoints itself. The stdin loop is
        // blocked for the script duration while all daemon threads keep running.
        if goal_lower == "auto" || goal_lower.starts_with("auto ") {
            match presence::auto_script(&goal[4..]) {
                Some(steps) => run_auto(&steps),
                None => println!("[AUTO] unknown script: {}", goal[4..].trim()),
            }
            continue;
        }

        // r19e: trial delimiter for tools/presence_metrics.py. `mark X` and
        // bare `T4c-start` both work. Never sent to Ring-0 or Bonsai, never
        // spoken -- it only marks the daemon log.
        if let Some(label) = presence::classify_mark(goal) {
            emit_mark(&label);
            continue;
        }

        if goal_lower.starts_with("photo ") || goal_lower == "photo" || goal_lower == "terry" {
            let path = if goal_lower == "terry" { "/Users/ioanganton/Desktop/terry.ppm".to_string() }
                       else if goal_lower == "photo" { "/Users/ioanganton/Desktop/photo.ppm".to_string() }
                       else { goal[6..].trim().to_string() };
            println!("[PHOTO] loading PPM '{}'...", path);
            match read_ppm_p6(&path) {
                Some((w,h,rgb)) => {
                    let dw=256.min(w); let dh=256.min(h);
                    let scaled=scale_bilinear(&rgb, w, h, dw, dh);
                    let packed=dither_4bpp(&scaled, dw, dh);
                    let _ = fs::write("/tmp/temple_photo.4bpp", &packed);
                    println!("[PHOTO] {}x{} -> {}x{} 4bpp {} bytes -> /tmp/temple_photo.4bpp", w, h, dw, dh, packed.len());
                    let x_off:usize=832usize.saturating_sub(dw)/2; let y_off=140usize;
                    if let Ok(mut s)=stream_lock.lock() { emit_photo_jit(&mut s, dw, dh, x_off, y_off, &packed); }
                    // restore creature hook
                    push_creature_frame(&stream_lock, CREATURE_FRAME);
                }
                None => println!("[PHOTO] failed. Provide a binary P6 PPM (no PNG/JPEG; convert first, e.g. `sips -s format binary`. Use `photo <file.ppm>`)."),
            }
            continue;
        }

        if goal_lower == "ear on" || goal_lower == "enable ear" {
            EAR_ENABLED.store(true, Ordering::Relaxed);
            println!("[EAR] Ring-0 ear ENABLED (listening to world noise).");
            continue;
        }

        if goal_lower == "ear off" || goal_lower == "disable ear" || goal_lower == "mute ear" {
            EAR_ENABLED.store(false, Ordering::Relaxed);
            println!("[EAR] Ring-0 ear DISABLED (muted).");
            continue;
        }

        // --- r19b: numeric enrollment vectors go straight to Ring-0 ---
        // Bare `enroll face` / `enroll voice` stay host-side (they record the
        // webcam/mic). A line carrying integers is a kernel enrollment vector
        // and must never be handed to Bonsai — that rewrote it into
        // `save face_enroll ...` and the lease correctly denied it.
        let numeric_enroll = ["enroll face ", "enroll voice "].iter()
            .find_map(|p| goal.strip_prefix(p))
            .map(|nums| {
                let toks: Vec<&str> = nums.split_whitespace().collect();
                !toks.is_empty() && toks.iter().all(|t| t.parse::<i32>().is_ok())
            }).unwrap_or(false);
        if numeric_enroll {
            if let Ok(mut s) = stream_lock.lock() {
                let _ = writeln!(s, "{}", goal);
                let _ = s.flush();
                thread::sleep(Duration::from_millis(300));
                let out = drain_socket(&mut s);
                if !out.trim().is_empty() { print!("{}", out); }
            }
            println!("[KERNEL] {}", goal);
            continue;
        }

        // --- Pass through pure Ring-0 kernel commands directly to COM1 ---
        if is_pure_kernel_passthrough(goal) {
            if let Ok(mut s) = stream_lock.lock() {
                let _ = writeln!(s, "{}", goal);
                let _ = s.flush();
                thread::sleep(Duration::from_millis(300));
                let out = drain_socket(&mut s);
                if !out.trim().is_empty() {
                    print!("{}", out);
                }
            }
            println!("[KERNEL] {}", goal);
            continue;
        }

        let mut goal_string = goal.to_string();
        if goal_lower == "listen" || goal_lower == "hear" || goal_lower == "mic" || goal_lower == "voice" {
            if let Some(spoken) = transcribe_microphone(3) {
                goal_string = spoken;
            } else {
                continue;
            }
        }
        let goal = goal_string.as_str();
        { let mut lh = LAST_HUMAN_UTTERANCE.lock().unwrap(); *lh = goal.chars().take(120).collect(); }
        write_awareness_ledger(&*LAST_SCRATCH.lock().unwrap(), "human");

        if test_mode && goal_lower.starts_with("hippo test-write ") {
            let rest = goal[17..].trim();
            let mut parts = rest.splitn(2, ' ');
            let kind = parts.next().unwrap_or("");
            let text = parts.next().unwrap_or("");
            if kind.is_empty() || text.is_empty() {
                println!("usage: hippo test-write <kind> <text>");
            } else {
                let accepted = append_mem_row(kind, "hippocampus:lfm3-omni", "guard_probe", text, "", 1_048_576).is_some();
                println!("[HIPPOCAMPUS] test_write kind={} accepted={}", kind, accepted);
            }
            continue;
        }

        // --- Test-mode raw kernel line (echo-mute regression probe) ---
        if test_mode && goal_lower.starts_with("kern ") {
            let raw = goal[5..].trim_end();
            let mut out = String::new();
            if let Ok(mut s) = stream_lock.lock() {
                let _ = writeln!(s, "{}", raw);
                let _ = s.flush();
                thread::sleep(Duration::from_millis(400));
                out = drain_socket(&mut s);
            }
            println!("[KERNELOUT]{}[/KERNELOUT]", out.replace('\r', "\\r").replace('\n', "\\n"));
            continue;
        }

        // --- Ring-0 stigmergic live hardware commands ---
        if matches!(goal_lower.as_str(), "stigmergy" | "enroll face" | "vlookup"
                    | "face now" | "voice now") {
            stigmergy_console_cmd(&goal_lower, &stream_lock);
            continue;
        }
        if let Some(name) = goal_lower.strip_prefix("enroll friend ") {
            enroll_friend(name.trim(), &stream_lock);
            continue;
        }
        if let Some(name) = goal_lower.strip_prefix("forget ") {
            if !name.starts_with("slot ") {
                if let Some(out) = vault_run(&["forget", name.trim()]) {
                    println!("[VAULT] {}", out);
                }
                continue;
            }
        }

        // --- Ear Layer 2: voiceprint enrollment / identification (host-side) ---
        if goal_lower == "enroll voice" || goal_lower == "enroll my voice" {
            let wav = if voice_stub() {
                env::var("TEMPLE_VOICE_STUB_WAV").unwrap_or_else(|_| "/tmp/temple_voice_enroll.wav".into())
            } else {
                let p = "/tmp/temple_voice_enroll.wav".to_string();
                println!("[VOICE] Recording 5s for enrollment... speak now.");
                if !record_wav(5, &p) {
                    println!("[VOICE] enroll_err capture_failed");
                    continue;
                }
                p
            };
            let profile = voiceprint_path();
            if let Some(parent) = profile.parent() { let _ = fs::create_dir_all(parent); }
            let profile_s = profile.to_string_lossy().to_string();
            match run_voiceprint(&["enroll", &wav, "--path", &profile_s]) {
                Some(out) => {
                    let dim = json_int_field(&out, "dim").unwrap_or(0);
                    let mode = json_field(&out, "mode").unwrap_or_default();
                    println!("[VOICE] enrolled dim={} path={} mode={}", dim, profile_s, mode);
                    // One recording trains both the host voiceprint (Layer 2)
                    // and the ring-0 stigmergy vault (26 x i16 template).
                    // r20: enroll several 3 s chunks, not one self-z-scored
                    // clip. The vault keeps the last 3 descriptors and replays
                    // their mean; a non-null template is what Ring-0 needs.
                    let vec_tool = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tools/voiceprint_vec.py");
                    let mut chunks: Vec<Vec<i32>> = Vec::new();
                    if let Ok(vout) = Command::new("python3").arg(&vec_tool)
                        .arg("--chunks").arg(&wav).stdin(Stdio::null()).output() {
                        let text = String::from_utf8_lossy(&vout.stdout);
                        for line in text.lines() {
                            if let Some(vec) = stig_json_vec(line) {
                                if vec.len() >= 26 { chunks.push(vec); }
                            }
                        }
                    }
                    if chunks.is_empty() {
                        if let Ok(vout) = Command::new("python3").arg(&vec_tool).arg(&wav)
                            .stdin(Stdio::null()).output() {
                            if let Some(vec) = stig_json_vec(&String::from_utf8_lossy(&vout.stdout)) {
                                if vec.len() >= 26 { chunks.push(vec); }
                            }
                        }
                    }
                    let mut last_mean: Option<Vec<i32>> = None;
                    for vec in &chunks {
                        if let Some(saved) = vault_add("voice", vec) {
                            println!("[VAULT] {}", saved);
                            last_mean = stig_json_vec(&saved);
                        }
                    }
                    if let Some(mean) = last_mean {
                        let nums = mean.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(" ");
                        let out = stig_send(&stream_lock, &format!("enroll voice {}", nums));
                        print!("{}", out);
                    }
                    println!("[VOICE] enrolled {} descriptor chunk(s) (scale from voice_calibration.json)", chunks.len());
                }
                None => println!("[VOICE] enroll_err tool_failed"),
            }
            continue;
        }
        if goal_lower == "voice id" || goal_lower == "who spoke" {
            let wav = if voice_stub() {
                None
            } else {
                let p = "/tmp/temple_voice_id.wav";
                if record_wav(3, p) {
                    if let Some(t) = whisper_transcribe(p) { println!("[VOICE] heard=\"{}\"", t); }
                    Some(p.to_string())
                } else { None }
            };
            match voice_identity(wav.as_deref()) {
                Some((owner, d, t)) => println!("[VOICE] speaker={} distance={:.6} threshold={:.6}",
                    if owner { "owner:GEORGE" } else { "background:OTHER" }, d, t),
                None => println!("[VOICE] id_err no_voiceprint_or_capture"),
            }
            continue;
        }
        if goal_lower == "voice status" {
            let p = voiceprint_path();
            println!("[VOICE] enabled={} stub={} path={} exists={}",
                voice_id_enabled(), voice_stub(), p.display(), p.exists());
            continue;
        }
        if goal_lower.starts_with("ear check ") {
            let probe = goal["ear check".len()..].trim();
            let (wake_ok, ptt, speaker, wake, dist, thr) = combined_ear_gate(
                if probe.is_empty() { None } else { Some(probe) }, None);
            let layer1 = if wake.is_some() || ptt { "pass" } else { "fail" };
            println!("[EAR] check layer1={} ptt={} speaker={} wake={} distance={:.6} threshold={:.6}",
                layer1, ptt, speaker, if wake_ok { "yes" } else { "no" }, dist, thr);
            continue;
        }
        if test_mode && goal_lower.starts_with("voice trace ") {
            let probe = goal["voice trace".len()..].trim();
            let (wake_ok, _ptt, speaker, _wake, dist, thr) = combined_ear_gate(Some(probe), None);
            let text = format!("HEARD speaker=\"{}\" transcript={}", speaker, probe);
            let _ = append_mem_row("TRACE", "ear:host", "voice_trace", &text, "", 131_072);
            println!("[VOICE] trace speaker={} wake={} distance={:.6} threshold={:.6}",
                speaker, if wake_ok { "yes" } else { "no" }, dist, thr);
            continue;
        }

        // --- Layer 1 ear gate: PTT arm + deterministic gate probe ---
        if goal_lower == "talk" || goal_lower == "ptt" {
            PTT_ARMED.store(true, Ordering::Relaxed);
            println!("[EAR] PTT armed (next wakeup bypasses the wake-word gate)");
            continue;
        }
        if goal_lower == "ear gate" {
            println!("[EAR] gate enabled={} ptt_armed={}", EAR_GATE_ENABLED.load(Ordering::Relaxed), PTT_ARMED.load(Ordering::Relaxed));
            continue;
        }
        if goal_lower.starts_with("ear gate ") {
            let probe = goal["ear gate".len()..].trim();
            let (pass, wake) = ear_gate_check(if probe.is_empty() { None } else { Some(probe) });
            if pass {
                println!("[EAR] gate pass wake={}", wake.unwrap_or_else(|| "PTT".into()));
            } else {
                println!("[EAR] gate block reason=no_wake_word");
            }
            continue;
        }

        // --- Phase 2: camera vision probe (live captures a frame; stub uses canned tags) ---
        if goal_lower == "hippo vision" || goal_lower.starts_with("hippo vision ") {
            if !HIPPOCAMPUS_VISION_ENABLED.load(Ordering::Relaxed) {
                println!("[HIPPOCAMPUS] vision disabled (set TEMPLE_HIPPOCAMPUS_VISION=1)");
            } else {
                let rest = goal_lower["hippo vision".len()..].trim();
                let mut nums = rest.split_whitespace().filter_map(|v| v.parse::<i64>().ok());
                let motion = nums.next().unwrap_or_else(|| LAST_MOTION.load(Ordering::Relaxed));
                let luma = nums.next().unwrap_or_else(|| LAST_LUMA.load(Ordering::Relaxed));
                let hue = nums.next().unwrap_or_else(|| LAST_SCRATCH.lock().unwrap()[4]);
                hippocampus_enqueue_metrics(
                    format!("manual vision motion={} luma={} hue={}", motion, luma, hue),
                    "VISION".into(), vec![], Some((motion, luma, hue)));
                println!("[HIPPOCAMPUS] vision enqueued motion={} luma={} hue={}", motion, luma, hue);
            }
            continue;
        }

        // --- Hippocampus control + manual evidence enqueue (debug/gate) ---
        if goal_lower == "hippo status" {
            let q = HIPPOCAMPUS_QUEUE.lock().unwrap();
            println!("[HIPPOCAMPUS] enabled={} stub={} queue={} last_consolidation_ms={}",
                HIPPOCAMPUS_ENABLED.load(Ordering::Relaxed),
                HIPPOCAMPUS_STUB.load(Ordering::Relaxed),
                q.len(), LAST_CONSOLIDATION_MS.load(Ordering::Relaxed));
            continue;
        }
        if goal_lower.starts_with("hippo consolidate ") || goal_lower.starts_with("hippo trace ") || goal_lower.starts_with("hippo ") {
            let (kind, evidence) = if let Some(rest) = goal_lower.strip_prefix("hippo consolidate ") {
                ("CONSOLIDATE", goal[18..].trim().to_string())
            } else if let Some(rest) = goal_lower.strip_prefix("hippo trace ") {
                ("TRACE", goal[12..].trim().to_string())
            } else {
                ("TRACE", goal[6..].trim().to_string())
            };
            if evidence.is_empty() {
                println!("usage: hippo [trace|consolidate] <evidence>");
            } else {
                hippocampus_enqueue(evidence, kind.to_string(), vec![]);
                println!("[HIPPOCAMPUS] manual enqueue kind={}", kind);
            }
            continue;
        }

        // --- Unified memory organ: remember / correct / forget / recall / ! hot-patch ---
        let owner_author = format!("owner:{}", get_owner_name());
        if goal_lower.starts_with("remember --secret ") {
            let body = goal[18..].trim();
            // `code=ORION-99` must never put the value in the ledger key field.
            // Keep only the identifier before '=' or ':'.
            let first = body.split_whitespace().next().unwrap_or("secret");
            let key = first.split(|c| c == '=' || c == ':').next().unwrap_or("secret").to_string();
            let mut hb = [0u8; 64];
            let hlen = crypto::sha256_hex(body.as_bytes(), &mut hb);
            let digest = String::from_utf8_lossy(&hb[..hlen]).to_string();
            let redacted = format!("[REDACTED] sha256={}", digest);
            match append_mem_row("SECRET", &owner_author, &key, &redacted, "", 1_048_576) {
                Some(h) => {
                    let sp = PathBuf::from(env::var("HOME").unwrap_or_else(|_| ".".into()))
                        .join(".sifta-logs").join("temple_secrets.jsonl");
                    if let Some(p) = sp.parent() { let _ = fs::create_dir_all(p); }
                    use std::io::Write;
                    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&sp) {
                        let _ = writeln!(f, "{{\"key\":\"{}\",\"ts\":{},\"value\":\"{}\"}}",
                            json_escape(&key), now_millis() / 1000, json_escape(body));
                        #[cfg(unix)] { use std::os::unix::fs::PermissionsExt; let _ = fs::set_permissions(&sp, fs::Permissions::from_mode(0o600)); }
                    }
                    println!("[MEMORY] SECRET key={} sha={}", key, &h[..16]);
                }
                None => println!("[MEMORY] write failed"),
            }
            continue;
        }
        if goal_lower.starts_with("remember ") {
            let body = goal[9..].trim();
            let first = body.split_whitespace().next().unwrap_or("fact");
            let key = first.split(|c| c == '=' || c == ':').next().unwrap_or("fact").to_string();
            match append_mem_row("FACT", &owner_author, &key, body, "", 1_048_576) {
                Some(h) => println!("[MEMORY] FACT key={} sha={}", key, &h[..16]),
                None => println!("[MEMORY] write failed"),
            }
            continue;
        }
        if goal_lower.starts_with("correct ") {
            let body = goal[8..].trim();
            if let Some(idx) = body.find("=>") {
                let old = body[..idx].trim();
                let new = body[idx + 2..].trim();
                let _ = append_mem_row("CORRECT", &owner_author, old, new, "", 1_048_576);
                let _ = append_mem_row("FORGET", &owner_author, old, "superseded", "", 0);
                println!("[MEMORY] CORRECT {} => {}", old, new);
            } else {
                println!("usage: correct <old fact> => <new fact>");
            }
            continue;
        }
        if goal_lower.starts_with("forget ") {
            let key = goal[7..].trim();
            let _ = append_mem_row("FORGET", &owner_author, key, "forgotten", "", 0);
            println!("[MEMORY] FORGET {}", key);
            continue;
        }
        if goal_lower.starts_with("recall ") || goal_lower.starts_with("what is ")
            || goal_lower == "remember?" || goal_lower == "recall" {
            let query = if goal_lower == "recall" || goal_lower == "remember?" {
                "all"
            } else if goal_lower.starts_with("what is ") { &goal[8..] } else { &goal[7..] };
            let found = mem_recall(query, 6);
            if found.is_empty() {
                println!("[RECALL] none");
                println!("[RECALL] say I DO NOT REMEMBER");
                if let Ok(mut s) = stream_lock.lock() { let _ = writeln!(s, "say I DO NOT REMEMBER"); }
                if speak_enabled { speak("I DO NOT REMEMBER", &voice); }
            } else {
                for l in &found { println!("{}", l); }
                println!("[RECALL] n={}", found.len());
            }
            continue;
        }
        if goal.starts_with('!') {
            let cmd = goal[1..].trim();
            let (ok, reason) = exorcist_validate(cmd);
            if !ok {
                println!("[EXORCIST] Rejected: {}", reason);
                continue;
            }
            let slot = if cmd.starts_with("save frame ") {
                cmd[11..].split_whitespace().next().unwrap_or("frame").to_string()
            } else if cmd.starts_with("save ") {
                cmd[5..].split_whitespace().next().unwrap_or("skill").to_string()
            } else if cmd.starts_with("patch frame") { "frame".to_string() }
            else if cmd.starts_with("patch cmd") { "cmd".to_string() }
            else if cmd.starts_with("jit ") { "oneoff".to_string() }
            else { "cmd".to_string() };
            match append_mem_row("SKILL", &owner_author, &slot, cmd, &slot, 1_048_576) {
                Some(h) => println!("[MEMORY] SKILL slot={} sha={}", slot, &h[..16]),
                None => println!("[MEMORY] write failed"),
            }
            if let Ok(mut s) = stream_lock.lock() {
                let _ = writeln!(s, "{}", cmd);
                thread::sleep(Duration::from_millis(250));
                let out = drain_socket(&mut s);
                if !out.trim().is_empty() { print!("{}", out); }
            }
            if cmd.starts_with("say ") { push_creature_frame(&stream_lock, CREATURE_FRAME); }
            continue;
        }

        // --- Creature Sheet & Stat Toggles ---
        if goal == "sheet" {
            let st = current_masked_state();
            print_sheet(&st);
            let frame = build_sheet_frame_holyrust(&st);
            if let Ok(mut s) = stream_lock.lock() {
                let _ = writeln!(s, "{}", frame);
            }
            continue;
        }

        if goal.starts_with("toggle ") {
            let name = goal[7..].trim().to_uppercase();
            let mut idx_opt: Option<usize> = None;
            for (i, n) in STAT_NAMES.iter().enumerate() {
                if *n == name { idx_opt = Some(i); break; }
            }
            if let Some(i) = idx_opt {
                let bit = 1i64 << i;
                let cur = STAT_MASK.load(Ordering::Relaxed);
                let new = cur ^ bit;
                STAT_MASK.store(new, Ordering::Relaxed);
                let st = current_masked_state();
                println!("[TOGGLE] {} -> {}", name, if new & bit != 0 { "ON" } else { "OFF" });
                print_sheet(&st);
            } else {
                println!("[TOGGLE] unknown stat '{}'. Use: {}", name, STAT_NAMES.join(", "));
            }
            continue;
        }

        if goal.starts_with("group ") {
            let parts: Vec<&str> = goal.split_whitespace().collect();
            if parts.len() == 3 {
                let grp = parts[1].to_lowercase();
                let on = parts[2] == "on";
                let bits: u16 = match grp.as_str() {
                    "vitals" => MASK_VITALS,
                    "senses" => MASK_SENSES,
                    "drives" => MASK_DRIVES,
                    "identity" => MASK_IDENTITY,
                    "all" => MASK_ALL,
                    _ => 0,
                };
                if bits != 0 {
                    let cur = STAT_MASK.load(Ordering::Relaxed) as u16;
                    let new = if on { cur | bits } else { cur & !bits };
                    STAT_MASK.store(new as i64, Ordering::Relaxed);
                    let st = current_masked_state();
                    println!("[GROUP] {} -> {}", grp.to_uppercase(), if on { "ON" } else { "OFF" });
                    print_sheet(&st);
                } else {
                    println!("[GROUP] unknown group '{}'", grp);
                }
            } else {
                println!("usage: group <vitals|senses|drives|identity|all> <on|off>");
            }
            continue;
        }

        // Event simulator (holds for 8s)
        if goal.starts_with("sim ") || goal.starts_with("simulate ") {
            let ev = goal.split_whitespace().last().unwrap_or("").to_lowercase();
            let now = now_millis();
            let mut _sg = SIM_SCRATCH.lock().unwrap(); let sim = _sg.as_mut().unwrap();
            for i in 0..8 { sim[i] = 0; }
            match ev.as_str() {
                "blink" | "camera" => {
                    sim[1] = 0; sim[2] = 0; sim[3] = 0; sim[7] = 0;
                    SIM_UNTIL_MS.store(now + 8000, Ordering::Relaxed);
                    println!("[SIM] Camera blink held for 8s (SEE=0)");
                }
                "noise" | "loud" => {
                    sim[5] = 90; sim[7] = 1;
                    SIM_UNTIL_MS.store(now + 8000, Ordering::Relaxed);
                    println!("[SIM] Loud noise held for 8s (HEAR=90)");
                }
                "presence" => {
                    sim[1] = 2; sim[2] = 40; sim[7] = 1;
                    SIM_UNTIL_MS.store(now + 8000, Ordering::Relaxed);
                    println!("[SIM] Presence held for 8s (SEE=2)");
                }
                "drain" => {
                    sim[6] = 10; sim[7] = 1;
                    SIM_UNTIL_MS.store(now + 8000, Ordering::Relaxed);
                    println!("[SIM] Battery drain held for 8s (ENERGY=10)");
                }
                "calm" => {
                    sim[1] = 1; sim[5] = 0; sim[7] = 1;
                    SIM_UNTIL_MS.store(now + 8000, Ordering::Relaxed);
                    println!("[SIM] Calm held for 8s");
                }
                "clear" => {
                    SIM_UNTIL_MS.store(0, Ordering::Relaxed);
                    println!("[SIM] Hold cleared, live senses restored");
                }
                _ => println!("[SIM] unknown event '{}'. Use: blink, noise, presence, drain, calm, clear", ev),
            }
            // fire spinal reflex check
            let st = current_masked_state();
            if let Some(cmd) = fire_spinal_reflexes(&st) {
                println!("[REFLEX] {}", cmd);
                if let Ok(mut s) = stream_lock.lock() {
                    let _ = writeln!(s, "{}", cmd);
                }
                if speak_enabled && cmd.starts_with("say ") {
                    speak(&cmd[4..], &voice);
                }
                push_creature_frame(&stream_lock, CREATURE_FRAME);
            }
            continue;
        }

        // --- Hot-swap rule commands (wtable-lm) ---
        if goal.starts_with("PHRASE: ") || goal.starts_with("phrase: ") {
            // format: PHRASE: <trigger> => <response>
            let rest = &goal[8..];
            if let Some(idx) = rest.find("=>") {
                let trigger = rest[..idx].trim();
                let response = rest[idx+2..].trim();
                let key = hash_token_ascii(trigger.as_bytes());
                let say_bytes = if response.starts_with("say ") { response.as_bytes() } else { &[] };
                let hr_bytes = if response.starts_with("jit ") || response.starts_with("patch ") { response.as_bytes() } else { &[] };
                let mut _wog = WT.lock().unwrap(); let wt = _wog.as_mut().unwrap();
                let ok = wt.insert(16, key, STAT_MASK.load(Ordering::Relaxed) as StatMask, say_bytes, hr_bytes);
                    if ok { println!("[RULE] PHRASE '{}' -> '{}' registered", trigger, response); }
                else { println!("[RULE] PHRASE table full"); }
            } else {
                println!("usage: PHRASE: <trigger> => <say ... | jit ... | patch ...>");
            }
            continue;
        }

        if goal.starts_with("PAIR: ") || goal.starts_with("pair: ") {
            let rest = &goal[6..];
            if let Some(idx) = rest.find("=>") {
                let lhs = rest[..idx].trim();
                let response = rest[idx+2..].trim();
                // hash the two words
                let words: Vec<&str> = lhs.split_whitespace().collect();
                let key = if words.len() >= 2 {
                    hash_pair(hash_token_ascii(words[0].as_bytes()), hash_token_ascii(words[1].as_bytes()))
                } else {
                    hash_token_ascii(lhs.as_bytes())
                };
                let say_bytes = if response.starts_with("say ") { response.as_bytes() } else { &[] };
                let hr_bytes = if response.starts_with("jit ") || response.starts_with("patch ") { response.as_bytes() } else { &[] };
                let mut _wog = WT.lock().unwrap(); let wt = _wog.as_mut().unwrap();
                let ok = wt.insert(17, key, STAT_MASK.load(Ordering::Relaxed) as StatMask, say_bytes, hr_bytes);
                    if ok { println!("[RULE] PAIR '{}' -> '{}' registered", lhs, response); }
                else { println!("[RULE] PAIR table full"); }
            } else {
                println!("usage: PAIR: <word1 word2> => <response>");
            }
            continue;
        }

        if goal.starts_with("DEL: ") || goal.starts_with("del: ") {
            let trigger = goal[5..].trim();
            let words: Vec<&str> = trigger.split_whitespace().collect();
            let key = if words.len() >= 2 {
                hash_pair(hash_token_ascii(words[0].as_bytes()), hash_token_ascii(words[1].as_bytes()))
            } else {
                hash_token_ascii(trigger.as_bytes())
            };
            // try both channels
            let mut _wog = WT.lock().unwrap(); let wt = _wog.as_mut().unwrap();
            let a = wt.delete(16, key);
            let b = wt.delete(17, key);
            // also edit overlay
            let mut _eog = EDIT_OVERLAY.lock().unwrap(); let ov = _eog.as_mut().unwrap();
            let c = ov.delete(key);
            if a || b || c { println!("[RULE] deleted '{}'", trigger); }
            else { println!("[RULE] '{}' not found", trigger); }
            continue;
        }

        if goal == "RULES" || goal == "rules" {
            let mut _wog = WT.lock().unwrap(); let wt = _wog.as_ref().unwrap();
            println!("[RULES] active WTable entries: {}", wt.count_active());
            let mut _eog = EDIT_OVERLAY.lock().unwrap(); let ov = _eog.as_ref().unwrap();
            let ec = ov.slots.iter().filter(|e| e.active).count();
            println!("[RULES] active EditOverlay entries: {}", ec);
            continue;
        }

        if goal == "draft on" { DRAFT_ENABLED.store(true, Ordering::Relaxed); println!("[DRAFT] shallow->deep verify ON"); continue; }
        if goal == "draft off" { DRAFT_ENABLED.store(false, Ordering::Relaxed); println!("[DRAFT] OFF"); continue; }

        if goal == "sense" || goal == "glance" {
            let r = glance_ram(true, true);
            println!("[SENSE] {}", r.summary);
            let say_cmd = format!(
                "say SEE {} ROOM {} MOTION {} HEAR {} BATTERY {}",
                r.see_word, r.light_word, r.scratch[2], r.scratch[5], r.scratch[6]
            );
            if let Ok(mut s) = stream_lock.lock() {
                let _ = writeln!(s, "{}", scratch_jit_command(&r.scratch));
                thread::sleep(Duration::from_millis(200));
                let _ = writeln!(s, "{}", say_cmd);
            }
            if speak_enabled {
                speak(&say_cmd[4..], &voice);
            }
            push_creature_frame(&stream_lock, CREATURE_FRAME);
            continue;
        }

        if goal == "mirror" {
            println!("[MIRROR] Patching 60FPS SENSE_MIRROR_FRAME into Ring 0...");
            if let Ok(mut s) = stream_lock.lock() {
                let _ = writeln!(s, "{}", SENSE_MIRROR_FRAME);
                thread::sleep(Duration::from_millis(400));
                let out = drain_socket(&mut s);
                println!("{}", out);
            }
            continue;
        }

        if goal == "hud" || goal == "live" || goal == "live hud" {
            println!("[HUD] Patching non-destructive SENSE_HUD_FRAME into Ring 0...");
            if let Ok(mut s) = stream_lock.lock() {
                let _ = writeln!(s, "{}", SENSE_HUD_FRAME);
                thread::sleep(Duration::from_millis(300));
                let out = drain_socket(&mut s);
                println!("{}", out);
            }
            continue;
        }

        if goal == "creature" {
            println!("[CREATURE] scratch reset (scratch[7]=1); no creature face installed (face removal).");
            if let Ok(mut s) = stream_lock.lock() {
                let _ = writeln!(s, "{}", CREATURE_FRAME);
                thread::sleep(Duration::from_millis(400));
                let out = drain_socket(&mut s);
                println!("{}", out);
            }
            continue;
        }

        if goal == "wave" || goal == "hand wave" {
            if STIG_LABEL.load(Ordering::Relaxed) == 0 {
                println!("[WAVE] suppressed: no ring-0 owner in frame");
                continue;
            }
            let r = glance_ram(true, true);
            println!("[WAVE] Sensing room: MOTION={} HEAR={}...", r.scratch[2], r.scratch[5]);
            let prompt = format!(
                "George just waved at the organism (senses: motion={}, hear={}, see={}). React with a short first-person spoken answer to the wave. Reply with ONE: say <UPPERCASE ANSWER>",
                r.scratch[2], r.scratch[5], r.scratch[1]
            );
            let t0 = Instant::now();
            let ans = ask_ollama(&current_model, &prompt, SYSTEM_PROMPT)
                .unwrap_or_else(|| "say I SEE YOU WAVING GEORGE".into());
            let dt = t0.elapsed().as_secs_f64();
            println!("[WAVE] Talk-back answered in {:.2}s -> {}", dt, ans);

            if let Ok(mut s) = stream_lock.lock() {
                let _ = writeln!(s, "{}", ans);
                thread::sleep(Duration::from_millis(300));
                let out = drain_socket(&mut s);
                println!("{}", out);
            }
            if speak_enabled && ans.starts_with("say ") {
                speak(&ans[4..], &voice);
            }
            push_creature_frame(&stream_lock, CREATURE_FRAME);
            continue;
        }

        // `/model` and `/models` (Ollama-style) — view/switch the active cortex.
        if goal_lower == "/models" || goal_lower == "models" || goal_lower == "model list" || goal_lower == "list models" {
            println!("[BRIDGE] Cortex: {}", current_model);
            let models = list_ollama_models();
            if models.is_empty() {
                println!("[BRIDGE] No Ollama models reachable at 127.0.0.1:11434");
            } else {
                println!("[BRIDGE] Ollama models ({}):", models.len());
                for m in &models { println!("  {}", m); }
            }
            continue;
        }
        if goal_lower == "/model" || goal_lower == "model" {
            println!("[BRIDGE] Cortex: {}", current_model);
            println!("[BRIDGE] usage: /model <name> | /models to list | model huihui -> huihui-qwen-27b:latest | model lfm/omni -> lfm3-omni:latest");
            continue;
        }

        if goal.starts_with("switch cortex to ") || goal.starts_with("change cortex to ") || goal.starts_with("model ") || goal.starts_with("/model ") {
            let target = if goal.starts_with("model ") {
                goal[6..].trim()
            } else if goal.starts_with("/model ") {
                goal[7..].trim()
            } else {
                goal.split("to ").nth(1).unwrap_or("").trim()
            };
            if !target.is_empty() {
                current_model = if target.contains("lfm") || target.contains("omni") {
                    "lfm3-omni:latest".into()
                } else if target.contains("huihui") || target.contains("27b") {
                    "huihui-qwen-27b:latest".into()
                } else if target.contains("bonsai") {
                    "eriktonon/bonsai-2-uncensored:9b".into()
                } else {
                    target.into()
                };
                *CURRENT_CORTEX.lock().unwrap() = current_model.clone();
                println!("[BRIDGE] Cortex switched to: {}", current_model);
                let say_cmd = format!("say SWITCHING CORTEX TO {}", current_model.to_uppercase());
                if let Ok(mut s) = stream_lock.lock() {
                    let _ = writeln!(s, "{}", say_cmd);
                }
                if speak_enabled {
                    speak(&say_cmd[4..], &voice);
                }
                push_creature_frame(&stream_lock, CREATURE_FRAME);
                continue;
            }
        }

        // Direct shell commands
        if goal.starts_with("say ") || goal.starts_with("jit ") || goal.starts_with("patch ")
            || goal.starts_with("save ") || goal.starts_with("exec ") || goal == "ls"
            || goal == "reset" || goal == "cube" || goal == "demo"
            || goal == "afteregypt" || goal == "horeb" || goal == "god"
        {
            let (ok, reason) = exorcist_validate(goal);
            if !ok {
                println!("[EXORCIST] Rejected: {}", reason);
                continue;
            }
            if let Ok(mut s) = stream_lock.lock() {
                let _ = writeln!(s, "{}", goal);
                thread::sleep(Duration::from_millis(300));
                let out = drain_socket(&mut s);
                println!("{}", out);
            }
            if speak_enabled && goal.starts_with("say ") {
                speak(&goal[4..], &voice);
            }
            if goal.starts_with("say ") {
                // `say` clears the frame hook in Ring-0; re-install the living creature frame.
                push_creature_frame(&stream_lock, CREATURE_FRAME);
            }
            continue;
        }

        // Training-free fact capture (no LLM)
        let lower = goal.to_lowercase();
        let mut captured_name: Option<String> = None;
        for prefix in ["my name is ", "call me ", "i am ", "i'm "] {
            if lower.starts_with(prefix) {
                captured_name = Some(goal[prefix.len()..].trim().to_string());
                break;
            }
        }
        if let Some(name) = captured_name {
            let up = name.to_uppercase();
            {
                let mut _og = OWNER.lock().unwrap(); let owner = _og.as_mut().unwrap();
                owner.set(name.as_bytes());
            }
            // set OWNER_KNOWN in raw state
            {
                let mut _rg = RAW_STATE.lock().unwrap(); let raw = _rg.as_mut().unwrap();
                raw.owner_known = 1;
            }
            // store edit record for "who am i" / "what is my name"
            let mut rec = EditRecord::empty();
            rec.active = true;
            rec.trigger_hash = hash_token_ascii(b"who am i");
            rec.required_mask = STAT_OWNER_KNOWN;
            let txt = format!("say HELLO {} I LOCKED YOUR NAME IN MY REFLEX TABLE", up);
            let b = txt.as_bytes();
            rec.action_say[..b.len().min(EDIT_SAY_CAP)].copy_from_slice(&b[..b.len().min(EDIT_SAY_CAP)]);
            rec.action_say_len = b.len().min(EDIT_SAY_CAP) as u8;
            let mut _eog = EDIT_OVERLAY.lock().unwrap(); let ov = _eog.as_mut().unwrap();
            ov.insert(rec);
            // also "what is my name"
            let mut rec2 = EditRecord::empty();
            rec2.active = true;
            rec2.trigger_hash = hash_token_ascii(b"what is my name");
            rec2.required_mask = STAT_OWNER_KNOWN;
            let txt2 = format!("say YOUR NAME IS {}", up);
            let b2 = txt2.as_bytes();
            rec2.action_say[..b2.len().min(EDIT_SAY_CAP)].copy_from_slice(&b2[..b2.len().min(EDIT_SAY_CAP)]);
            rec2.action_say_len = b2.len().min(EDIT_SAY_CAP) as u8;
            let mut _eog2 = EDIT_OVERLAY.lock().unwrap(); let ov2 = _eog2.as_mut().unwrap();
            ov2.insert(rec2);
            println!("[REFLEX] Captured owner name: {}", up);
            let cmd = format!("say HELLO {} I LOCKED YOUR NAME IN MY REFLEX TABLE", up);
            if let Ok(mut s) = stream_lock.lock() {
                let _ = writeln!(s, "{}", cmd);
            }
            if speak_enabled { speak(&cmd[4..], &voice); }
            push_creature_frame(&stream_lock, CREATURE_FRAME);
            continue;
        }

        // Reflex scoring before Ollama (UNKNOWN_THRESHOLD=50)
        let goal_key = hash_token_ascii(goal.as_bytes());
        let st = current_masked_state();
        let score = {
            let mut _eog = EDIT_OVERLAY.lock().unwrap();
            let mut _wog = WT.lock().unwrap();
            let ov = _eog.as_mut().unwrap();
            let wt = _wog.as_mut().unwrap();
            score_input_reflex(goal.as_bytes(), st.mask, &st, ov, wt)
        };

        if !score.delegate_to_cortex && score.score >= UNKNOWN_THRESHOLD {
            let say_len = score.say_len as usize;
            let hr_len = score.hr_len as usize;
            let say_txt = String::from_utf8_lossy(&score.say[..say_len]).to_string();
            let hr_txt = String::from_utf8_lossy(&score.hr[..hr_len]).to_string();
            println!("[REFLEX score={} ch={}] {}", score.score, score.channel, say_txt);
            if !say_txt.is_empty() {
                if let Ok(mut s) = stream_lock.lock() { let _ = writeln!(s, "{}", say_txt); }
                if speak_enabled && say_txt.starts_with("say ") { speak(&say_txt[4..], &voice); }
                // `say` clears the frame hook in Ring-0; re-install the living creature frame.
                push_creature_frame(&stream_lock, CREATURE_FRAME);
                continue;
            }
            if !hr_txt.is_empty() {
                if let Ok(mut s) = stream_lock.lock() { let _ = writeln!(s, "{}", hr_txt); }
                continue;
            }
        } else {
            // Hesitation cue before slow Cortex. NOTE: `say` clears canvas + frame in
            // sealed Ring-0, so signal a "thinking" mouth via SCRATCH[7] only (no `say THINKING`).
            if let Ok(mut s) = stream_lock.lock() { let _ = writeln!(s, "jit host(9,7,2,0);0"); }
        }

        // Natural Language programming via Cortex
        // Nugget 1: pinned static SYSTEM_PROMPT + quantized minute time + /no_think + max_tokens
        let minute = now_millis() / 60000;
        let wall_time = Command::new("date")
            .args(["+%I:%M:%S %p"])
            .stdin(Stdio::null())
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_else(|| "??:??:??".to_string());
        let situation = format!("Current time={} | Time minute={} | Ear enabled={}", wall_time, minute, EAR_ENABLED.load(Ordering::Relaxed));
        let mut mem_context = String::new();
        for m in mem_recall(&format!("{} {}", goal, LAST_HUMAN_UTTERANCE.lock().unwrap().as_str()), 6) {
            mem_context.push_str(&m);
            mem_context.push('\n');
        }
        let user_prompt = if mem_context.is_empty() {
            format!("Situation: {}\nGoal: {}", situation, goal)
        } else {
            format!("Situation: {}\n{}\nGoal: {}", situation, mem_context, goal)
        };
        let t0 = Instant::now();

        // Nugget 2: Shallow-Draft (bonsai) -> Exorcist-Verify -> Deep fallback (qwen-27b)
        let mut final_cmd: Option<String> = None;
        CORTEX_BUSY.store(true, Ordering::Relaxed);
        let draft_model = if current_model.contains("bonsai") { current_model.clone() } else { "eriktonon/bonsai-2-uncensored:9b".into() };
        if DRAFT_ENABLED.load(Ordering::Relaxed) && !current_model.contains("bonsai") {
            println!("[DRAFT] Shallow draft via {}...", draft_model);
            if let Some(draft) = ask_ollama(&draft_model, &user_prompt, SYSTEM_PROMPT) {
                let (ok, _why) = exorcist_validate(&draft);
                if ok {
                    println!("[DRAFT] Exorcist PASS -> shallow reflex");
                    final_cmd = Some(draft);
                } else {
                    println!("[DRAFT] Exorcist REJECT shallow, escalating to deep cortex...");
                }
            } else {
                println!("[DRAFT] shallow timed out, escalating to deep cortex...");
            }
        }

        if final_cmd.is_none() {
            println!("[CORTEX] Deep thinking ({})...", current_model);
            if let Some(cmd) = ask_ollama(&current_model, &user_prompt, SYSTEM_PROMPT) {
                final_cmd = Some(cmd);
            } else {
                println!("[CORTEX] Model did not respond.");
            }
        }

        CORTEX_BUSY.store(false, Ordering::Relaxed);
        if let Some(cmd) = final_cmd {
            let dt = t0.elapsed().as_secs_f64();
            let mut clean_cmd = sanitize_llm_cmd(&cmd);
            clean_cmd = clean_cmd.trim().to_string();
            if clean_cmd.is_empty() {
                clean_cmd = "say I DID NOT UNDERSTAND".to_string();
            }
            if !clean_cmd.starts_with("say ") && !clean_cmd.starts_with("jit ") && !clean_cmd.starts_with("patch ") && !clean_cmd.starts_with("save ") {
                clean_cmd = format!("say {}", clean_cmd.replace('\n', " "));
            }
            println!("[CORTEX] ({:.2}s) -> {}", dt, clean_cmd);
            { let mut lc = LAST_CORTEX_ACTION.lock().unwrap(); *lc = clean_cmd.clone(); }
            write_awareness_ledger(&*LAST_SCRATCH.lock().unwrap(), "cortex");
            // Authorship: record which cortex proposed this code in the shared ledger.
            if clean_cmd.starts_with("save ") || clean_cmd.starts_with("patch ") {
                let slot = if clean_cmd.starts_with("save frame ") {
                    clean_cmd[11..].split_whitespace().next().unwrap_or("frame").to_string()
                } else if clean_cmd.starts_with("save ") {
                    clean_cmd[5..].split_whitespace().next().unwrap_or("skill").to_string()
                } else { "frame".to_string() };
                let author = format!("cortex:{}", current_model);
                let _ = append_mem_row("SKILL", &author, &slot, &clean_cmd, &slot, 1_048_576);
                println!("[MEMORY] SKILL author={} slot={}", author, slot);
            }
            let (ok, reason) = exorcist_validate(&clean_cmd);
            if !ok {
                println!("[EXORCIST] Pre-gate caught error: {}", reason);
                continue;
            }
            if let Ok(mut s) = stream_lock.lock() {
                let _ = writeln!(s, "{}", clean_cmd);
                thread::sleep(Duration::from_millis(400));
                let out = drain_socket(&mut s);
                println!("{}", out);
            }
            if speak_enabled && clean_cmd.starts_with("say ") {
                speak(&clean_cmd[4..], &voice);
            }
            // `say` clears the frame hook in Ring-0; re-install the living creature frame.
            if clean_cmd.starts_with("say ") {
                push_creature_frame(&stream_lock, CREATURE_FRAME);
            }
            // Nugget 3: auto-crystallize verified Deep->Spinal Channel 18 AUTO_CACHE
            let safe = !(cmd.starts_with("reboot") || cmd.starts_with("reset")
                        || cmd.contains("DEL:") || cmd.starts_with("del:"));
            if safe {
                let mut _wog = WT.lock().unwrap();
                if let Some(wt) = _wog.as_mut() {
                    wt.insert(CHANNEL_AUTO_CACHE, goal_key, st_mask(), &[], cmd.as_bytes());
                }
            }
        }
    }
}

fn st_mask() -> StatMask { STAT_MASK.load(Ordering::Relaxed) as StatMask }
