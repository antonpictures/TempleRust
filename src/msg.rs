//! Minimal TempleOS-style message queue (fixed ring, no heap).
//! MSG_KEY_DOWN=1, MSG_MS_MOVE=2, MSG_MS_L_DOWN=3, MSG_MS_L_UP=4.

use crate::serial;

pub const MSG_KEY_DOWN: u32 = 1;
pub const MSG_MS_MOVE: u32 = 2;
pub const MSG_MS_L_DOWN: u32 = 3;
pub const MSG_MS_L_UP: u32 = 4;

const CAP: usize = 64;

#[derive(Clone, Copy)]
pub struct Msg { pub code: u32, pub a: i64, pub b: i64 }

static mut Q: [Msg; CAP] = [Msg { code: 0, a: 0, b: 0 }; CAP];
static mut HEAD: usize = 0;
static mut TAIL: usize = 0;
static mut LEN: usize = 0;

pub fn push(code: u32, a: i64, b: i64) {
    unsafe {
        if LEN == CAP {
            // drop oldest
            HEAD = (HEAD + 1) % CAP;
            LEN -= 1;
        }
        Q[TAIL] = Msg { code, a, b };
        TAIL = (TAIL + 1) % CAP;
        LEN += 1;
    }
}

pub fn pop() -> Option<Msg> {
    unsafe {
        if LEN == 0 { return None; }
        let m = Q[HEAD];
        HEAD = (HEAD + 1) % CAP;
        LEN -= 1;
        Some(m)
    }
}

/// Pop first message whose code matches mask (0 = any). Preserves order of others.
pub fn pop_match(mask: u32) -> Option<Msg> {
    unsafe {
        if LEN == 0 { return None; }
        let mut i = 0usize;
        let mut idx = HEAD;
        while i < LEN {
            let m = Q[idx];
            if mask == 0 || m.code == mask {
                // remove at idx by shifting subsequent elements toward HEAD
                let mut j = i;
                let mut cur = idx;
                while j + 1 < LEN {
                    let next = (cur + 1) % CAP;
                    Q[cur] = Q[next];
                    cur = next;
                    j += 1;
                }
                // moved tail back
                TAIL = if TAIL == 0 { CAP - 1 } else { TAIL - 1 };
                LEN -= 1;
                return Some(m);
            }
            idx = (idx + 1) % CAP;
            i += 1;
        }
        None
    }
}

pub fn len() -> usize { unsafe { LEN } }

pub fn clear() { unsafe { HEAD = 0; TAIL = 0; LEN = 0; } }

pub fn emit(m: Msg) {
    serial::puts("[MSG] code="); serial::put_hex(m.code as u64);
    serial::puts(" a="); serial::put_hex(m.a as u64);
    serial::puts(" b="); serial::put_hex(m.b as u64);
    serial::puts("\r\n");
}
