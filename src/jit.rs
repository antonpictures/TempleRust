//! HolyRust JIT: tiny expression/statement compiler -> x86-64 machine code.
//! JIT fn signature: extern "sysv64" fn(host_table: *const usize) -> i64
//! host_table[id] is a fn pointer called as extern "sysv64" fn(a0,a1,a2,a3)->i64

use crate::{console, serial, slogln};
use core::arch::asm;

const JIT_PAGE_BYTES: usize = 8192;

#[repr(align(4096))]
struct JitPage([u8; JIT_PAGE_BYTES]);
#[repr(align(4096))]
struct SkillPage([u8; 4096]);

static mut JIT_PAGE: JitPage = JitPage([0; JIT_PAGE_BYTES]);
static mut SKILL_PAGE: SkillPage = SkillPage([0; 4096]);
static mut JIT_READY: bool = false;
const SLOT_SIZE: usize = 2048;
const SLOT_ONEOFF: usize = 0;
const SLOT_FRAME: usize = 1;
const SLOT_CMD: usize = 2;
const SLOT_FRAME_B: usize = 3;
pub type JitEntry = extern "sysv64" fn(host_table: *const usize, tick: u64) -> i64;
pub const SKILL_COUNT: usize = 8;
const SKILL_SLOT_SIZE: usize = 512;
const SKILL_NAME_LEN: usize = 16;
static mut SKILL_NAMES: [[u8; SKILL_NAME_LEN]; SKILL_COUNT] = [[0; SKILL_NAME_LEN]; SKILL_COUNT];
static mut SKILL_LENS: [usize; SKILL_COUNT] = [0; SKILL_COUNT];
static mut SKILL_FRAME: [bool; SKILL_COUNT] = [false; SKILL_COUNT];

pub fn init(physical_memory_offset: u64) {
    unsafe {
        let virt = core::ptr::addr_of!(JIT_PAGE.0) as u64;
        let skill_virt = core::ptr::addr_of!(SKILL_PAGE.0) as u64;
        match make_executable(virt, physical_memory_offset)
            .and_then(|_| make_executable(virt + 4096, physical_memory_offset))
            .and_then(|_| make_executable(skill_virt, physical_memory_offset))
        {
            Ok(()) => { JIT_READY = true; slogln!("JIT pages ready: jit={:#x} (8KiB) skills={:#x}", virt, skill_virt); }
            Err(e) => { slogln!("JIT page NX clear failed: {}", e); }
        }
    }
}

pub fn is_ready() -> bool { unsafe { JIT_READY } }

fn compile_into(source: &str, base: *mut u8, max: usize) -> Result<usize, &'static str> {
    if !is_ready() { return Err("JIT not ready"); }
    let mut compiler = Compiler::new(source.as_bytes());
    let len = compiler.compile()?;
    if len > max { return Err("slot overflow"); }
    unsafe {
        core::ptr::write_bytes(base, 0, max);
        core::ptr::copy_nonoverlapping(compiler.code.as_ptr(), base, len);
    }
    Ok(len)
}

fn compile_to_slot(source: &str, slot: usize) -> Result<(*const u8, usize), &'static str> {
    if slot * SLOT_SIZE >= JIT_PAGE_BYTES { return Err("bad slot"); }
    let base = unsafe { (core::ptr::addr_of_mut!(JIT_PAGE.0) as *mut u8).add(slot * SLOT_SIZE) };
    let len = compile_into(source, base, SLOT_SIZE)?;
    Ok((base as *const u8, len))
}

pub fn compile_frame_slot(source: &str, avoid_ptr: *const ()) -> Option<(*const (), usize)> {
    let base_a = unsafe { (core::ptr::addr_of!(JIT_PAGE.0) as *const u8).add(SLOT_FRAME * SLOT_SIZE) as *const () };
    let slot = if avoid_ptr == base_a { SLOT_FRAME_B } else { SLOT_FRAME };
    compile_to_slot(source, slot).ok().map(|(p, l)| (p as *const (), l))
}

fn jit_err(e: &str) {
    console::puts("JIT error: "); console::puts(e); console::puts("\n");
    serial::puts("[JIT_ERR] "); serial::puts(e); serial::puts("\r\n");
}

fn dump_hex(ptr: *const u8, len: usize) {
    console::puts("JIT "); print_dec(len); console::puts(" bytes\n");
    serial::puts("JIT hex: ");
    for i in 0..len { unsafe { let b=*ptr.add(i); serial_put_hex_byte(b); serial::puts(" "); } }
    serial::puts("\r\n");
}

pub fn run(source: &str) {
    if !crate::stigmergy::mutation_lease_ok() {
        crate::serial::puts("[RING0_LEASE] DENIED pheromone_evaporated\r\n");
        return;
    }
    match compile_to_slot(source, SLOT_ONEOFF) {
        Ok((ptr,len)) => unsafe {
            dump_hex(ptr,len);
            let f: JitEntry = core::mem::transmute(ptr);
            let ret = f(host_table_ptr(), 0);
            console::puts("=> "); print_i64(ret); console::puts("\n");
            slogln!("jit ret={}", ret);
        },
        Err(e) => { jit_err(e); }
    }
}

pub fn patch_frame(source: &str) {
    if !crate::stigmergy::mutation_lease_ok() {
        crate::serial::puts("[RING0_LEASE] DENIED pheromone_evaporated\r\n");
        return;
    }
    match compile_to_slot(source, SLOT_FRAME) {
        Ok((ptr,len)) => { dump_hex(ptr,len); crate::hooks::set_frame(ptr as *const ()); console::puts("ON_FRAME patched\n"); }
        Err(e) => { jit_err(e); }
    }
}

pub fn patch_cmd(source: &str) {
    if !crate::stigmergy::mutation_lease_ok() {
        crate::serial::puts("[RING0_LEASE] DENIED pheromone_evaporated\r\n");
        return;
    }
    match compile_to_slot(source, SLOT_CMD) {
        Ok((ptr,len)) => { dump_hex(ptr,len); crate::hooks::set_cmd(ptr as *const ()); console::puts("CUSTOM_CMD patched\n"); }
        Err(e) => { jit_err(e); }
    }
}

pub fn call_cmd(arg: i64) {
    if let Some(f) = crate::hooks::cmd() {
        let ret = f(host_table_ptr(), arg);
        console::puts("=> "); print_i64(ret); console::puts("\n");
    } else {
        console::puts("no custom cmd patched\n");
    }
}

// ---- named skill registry (persistent JIT slots) ----
fn name_eq(stored: &[u8; SKILL_NAME_LEN], name: &str) -> bool {
    let b = name.as_bytes();
    if b.is_empty() || b.len() > SKILL_NAME_LEN { return false; }
    let mut n = b.len();
    while n > 0 && stored[n-1] == 0 { n -= 1; }
    if n != b.len() { return false; }
    for i in 0..n { if stored[i] != b[i] { return false; } }
    true
}

fn skill_ptr(i: usize) -> *const u8 {
    unsafe { (core::ptr::addr_of!(SKILL_PAGE.0) as *const u8).add(i * SKILL_SLOT_SIZE) }
}

pub fn skill_save(name: &str, code: &str, frame_skill: bool) {
    if !crate::stigmergy::mutation_lease_ok() {
        crate::serial::puts("[RING0_LEASE] DENIED pheromone_evaporated\r\n");
        return;
    }
    let nb = name.as_bytes();
    if nb.is_empty() || nb.len() > SKILL_NAME_LEN { jit_err("bad skill name"); return; }
    let mut slot: Option<usize> = None;
    for i in 0..SKILL_COUNT { if unsafe { name_eq(&SKILL_NAMES[i], name) } { slot = Some(i); break; } }
    if slot.is_none() {
        for i in 0..SKILL_COUNT { if unsafe { SKILL_LENS[i] } == 0 { slot = Some(i); break; } }
    }
    let Some(i) = slot else { jit_err("skill slots full"); return; };
    let base = unsafe { (core::ptr::addr_of_mut!(SKILL_PAGE.0) as *mut u8).add(i * SKILL_SLOT_SIZE) };
    match compile_into(code, base, SKILL_SLOT_SIZE) {
        Ok(len) => {
            unsafe {
                SKILL_NAMES[i] = [0; SKILL_NAME_LEN];
                for k in 0..nb.len() { SKILL_NAMES[i][k] = nb[k]; }
                SKILL_LENS[i] = len;
                SKILL_FRAME[i] = frame_skill;
            }
            if frame_skill { crate::hooks::set_frame(skill_ptr(i) as *const ()); }
            console::puts("saved "); console::puts(name); console::puts(" ("); print_dec(len); console::puts(" bytes)\n");
            serial::puts("[SKILL] saved "); serial::puts(name); serial::puts(" bytes="); serial_put_dec(len); serial::puts("\r\n");
        }
        Err(e) => jit_err(e),
    }
}

fn serial_put_dec(mut n: usize) {
    if n == 0 { serial::puts("0"); return; }
    let mut buf=[0u8;20]; let mut i=20usize;
    while n>0 { i-=1; buf[i]=b'0'+(n%10) as u8; n/=10; }
    if let Ok(t)=core::str::from_utf8(&buf[i..20]) { serial::puts(t); }
}

pub fn skill_exec(name: &str) -> bool {
    for i in 0..SKILL_COUNT {
        if unsafe { name_eq(&SKILL_NAMES[i], name) } {
            let f: JitEntry = unsafe { core::mem::transmute(skill_ptr(i)) };
            let ret = f(host_table_ptr(), 0);
            console::puts("=> "); print_i64(ret); console::puts("\n");
            return true;
        }
    }
    false
}

/// Execute an already-compiled JIT slot entry with `arg`, returning `(cycles, ret)`.
pub fn run_entry_timed(ptr: *const (), arg: i64) -> (u64, i64) {
    unsafe {
        let f: JitEntry = core::mem::transmute(ptr);
        let ht = host_table_ptr();
        let t0 = crate::llama::rdtsc();
        let ret = f(ht, arg as u64);
        let t1 = crate::llama::rdtsc();
        (t1.wrapping_sub(t0), ret)
    }
}

/// Compile HolyRust source and run it once with `arg`, measuring wall cycles via rdtsc.
pub fn bench_source(src: &str, arg: i64) -> Option<(u64, i64)> {
    if !is_ready() { return None; }
    match compile_to_slot(src, SLOT_ONEOFF) {
        Ok((ptr, _len)) => unsafe {
            let f: JitEntry = core::mem::transmute(ptr);
            let ht = host_table_ptr();
            let t0 = crate::llama::rdtsc();
            let ret = f(ht, arg as u64);
            let t1 = crate::llama::rdtsc();
            Some((t1.wrapping_sub(t0), ret))
        },
        Err(_) => None,
    }
}

pub fn skill_frame(name: &str) -> bool {
    for i in 0..SKILL_COUNT {
        if unsafe { name_eq(&SKILL_NAMES[i], name) && SKILL_FRAME[i] && SKILL_LENS[i] > 0 } {
            crate::hooks::set_frame(skill_ptr(i) as *const ());
            console::puts("frame skill active: "); console::puts(name); console::puts("\n");
            serial::puts("[SKILL] frame "); serial::puts(name); serial::puts("\r\n");
            return true;
        }
    }
    false
}

/// Write comma-separated learned skill names into buf; returns byte length.
pub fn skill_names_into(buf: &mut [u8]) -> usize {
    let mut n=0usize;
    for i in 0..SKILL_COUNT {
        if unsafe { SKILL_LENS[i] }==0 { continue; }
        if n>0 && n+1<buf.len() { buf[n]=b','; n+=1; }
        let nb=unsafe { SKILL_NAMES[i] };
        for &b in nb.iter() {
            if b==0 { break; }
            if n+1>=buf.len() { break; }
            buf[n]=b; n+=1;
        }
    }
    n
}

pub fn skill_list() {
    console::puts("learned skills:\n");
    serial::puts("[SKILLS] learned:\r\n");
    let mut any = false;
    for i in 0..SKILL_COUNT {
        let len = unsafe { SKILL_LENS[i] };
        if len == 0 { continue; }
        any = true;
        console::puts("  ");
        let name_bytes = unsafe { SKILL_NAMES[i] };
        let mut n=0; while n<SKILL_NAME_LEN && name_bytes[n]!=0 {n+=1;}
        if let Ok(t)=core::str::from_utf8(&name_bytes[..n]) { console::puts(t); }
        console::puts("  ");
        print_dec(len);
        console::puts("B");
        if unsafe { SKILL_FRAME[i] } { console::puts(" frame"); }
        console::puts("\n");
        serial::puts("[SKILLS] "); serial::puts(if let Ok(t)=core::str::from_utf8(&name_bytes[..n]){t}else{"?"}); serial::puts("\r\n");
    }
    if !any { console::puts("  (none)\n"); serial::puts("[SKILLS] none\r\n"); }
}

/// Native VLOOKUP over the named-skill database (SKILL_PAGE): find a row by
/// name and return its stored value (slot, size, frame flag and code).
pub fn skill_lookup(name: &str) {
    for i in 0..SKILL_COUNT {
        if unsafe { name_eq(&SKILL_NAMES[i], name) } && unsafe { SKILL_LENS[i] } > 0 {
            let len = unsafe { SKILL_LENS[i] };
            let code = unsafe { core::slice::from_raw_parts(skill_ptr(i), len) };
            console::puts("vlookup ");
            console::puts(name);
            console::puts(" -> slot=");
            print_dec(i);
            console::puts(" bytes=");
            print_dec(len);
            console::puts(if unsafe { SKILL_FRAME[i] } { " frame\n" } else { "\n" });
            if let Ok(t) = core::str::from_utf8(code) {
                console::puts("  ");
                console::puts(t);
                console::puts("\n");
            }
            serial::puts("[VLOOKUP] ");
            serial::puts(name);
            serial::puts(" slot=");
            serial::put_hex(i as u64);
            serial::puts(" bytes=");
            serial::put_hex(len as u64);
            serial::puts(" frame=");
            serial::put_hex(unsafe { SKILL_FRAME[i] } as u64);
            serial::puts("\r\n");
            return;
        }
    }
    console::puts("vlookup: not found\n");
    serial::puts("[VLOOKUP] not_found\r\n");
}

pub fn demo() {
    // HolyRust demo: XOR pattern via sys_plot host call.
    let src = "w=host(1,0,0,0); h=host(2,0,0,0); y=0; while(y<h){ x=0; while(x<w){ c=((x/8)^(y/8))&15; host(0,x,y,c); x=x+4; } y=y+4; } 0";
    run(src);
}

fn hex_byte(b: u8) {
    const H: &[u8;16]=b"0123456789abcdef";
    let s=[H[(b>>4) as usize], H[(b&15) as usize]];
    if let Ok(t)=core::str::from_utf8(&s){ console::puts(t); }
}
fn serial_put_hex_byte(b: u8) {
    const H: &[u8;16]=b"0123456789abcdef";
    let s=[H[(b>>4) as usize], H[(b&15) as usize]];
    if let Ok(t)=core::str::from_utf8(&s){ serial::puts(t); }
}
fn print_dec(mut n: usize) { let mut buf=[0u8;20]; let mut i=20; if n==0{console::puts("0");return;} while n>0 {i-=1; buf[i]=b'0'+(n%10) as u8; n/=10;} if let Ok(s)=core::str::from_utf8(&buf[i..20]){console::puts(s);} }
fn print_i64(n: i64) { if n<0 { console::puts("-"); print_dec((-n) as usize); } else { print_dec(n as usize); } }

// ---- host table ----
// id 0: plot(x,y,color)  id 1: width()  id 2: height()  id 3: line(x0,y0,x1,y1 packed as a0,a1,a2,a3?)
// keep simple: 4 args max (a0,a1,a2,a3)
extern "sysv64" fn host_plot(x: i64, y: i64, color: i64, _d: i64) -> i64 { crate::console::plot(x as isize, y as isize, color as u8); 0 }
extern "sysv64" fn host_width(_a:i64,_b:i64,_c:i64,_d:i64)->i64 { crate::console::width() as i64 }
extern "sysv64" fn host_height(_a:i64,_b:i64,_c:i64,_d:i64)->i64 { crate::console::height() as i64 }
extern "sysv64" fn host_line(x0:i64,y0:i64,x1:i64,color:i64)->i64 { crate::console::plot_line(x0 as isize,y0 as isize,x1 as isize,color as u8); 0 } // simplified

const HOST_COUNT: usize = 13;
static mut HOST_TABLE: [usize; HOST_COUNT] = [0; HOST_COUNT];
static mut SCRATCH: [i64; 8] = [0; 8];

extern "sysv64" fn host_clear(_a:i64,_b:i64,_c:i64,_d:i64)->i64 { crate::console::clear_canvas(); 0 }
extern "sysv64" fn host_sin_q8(angle:i64,_b:i64,_c:i64,_d:i64)->i64 { sin_q8(angle as i32) as i64 }
extern "sysv64" fn host_cos_q8(angle:i64,_b:i64,_c:i64,_d:i64)->i64 { cos_q8(angle as i32) as i64 }
extern "sysv64" fn host_tick(_a:i64,_b:i64,_c:i64,_d:i64)->i64 { crate::shell::tick_count() as i64 }
extern "sysv64" fn host_scratch_get(idx:i64,_b:i64,_c:i64,_d:i64)->i64 { unsafe { SCRATCH[(idx as usize) & 7] } }
extern "sysv64" fn host_scratch_set(idx:i64,val:i64,_c:i64,_d:i64)->i64 { unsafe { SCRATCH[(idx as usize) & 7] = val; } val }
extern "sysv64" fn host_putc(ascii:i64,x:i64,y:i64,color:i64)->i64 { crate::console::draw_char_at(x as isize,y as isize,ascii as u8,color as u8); 0 }
extern "sysv64" fn host_stigmergy(chem:i64,cell:i64,_c:i64,_d:i64)->i64 { crate::stigmergy::query(chem as usize, cell as usize) as i64 }
extern "sysv64" fn host_temporal(what:i64,_b:i64,_c:i64,_d:i64)->i64 { crate::stigmergy::temporal(what as usize) }

pub fn reset_scratch() {
    unsafe { SCRATCH = [0; 8]; }
}

pub fn scratch_set_quiet(idx: usize, val: i64) {
    unsafe { SCRATCH[idx & 7] = val; }
}

pub fn scratch_get(idx: usize) -> i64 {
    unsafe { SCRATCH[idx & 7] }
}

pub fn scratch_is_zero() -> bool {
    unsafe {
        let mut i = 0usize;
        while i < 8 {
            if SCRATCH[i] != 0 { return false; }
            i += 1;
        }
        true
    }
}

/// Append the JIT-side portion of the kernel state fingerprint: `SCRATCH`,
/// named-skill registry, `SKILL_PAGE`, and persistent JIT slots 1..=3.
/// `SLOT_ONEOFF` (0..1024) is excluded because `bench` rewrites it every run.
pub fn append_state_bytes(buf: &mut [u8], n: &mut usize) {
    fn put(buf: &mut [u8], n: &mut usize, data: &[u8]) {
        let take = data.len().min(buf.len().saturating_sub(*n));
        if take > 0 {
            buf[*n..*n + take].copy_from_slice(&data[..take]);
            *n += take;
        }
    }
    unsafe {
        for i in 0..8 {
            put(buf, n, &SCRATCH[i].to_le_bytes());
        }
        for i in 0..SKILL_COUNT {
            put(buf, n, &SKILL_NAMES[i]);
            put(buf, n, &(SKILL_LENS[i] as u64).to_le_bytes());
            put(buf, n, &[if SKILL_FRAME[i] { 1 } else { 0 }]);
        }
        let skills = core::slice::from_raw_parts(core::ptr::addr_of!(SKILL_PAGE.0) as *const u8, 4096);
        put(buf, n, skills);
        let persistent = core::slice::from_raw_parts(
            (core::ptr::addr_of!(JIT_PAGE.0) as *const u8).add(SLOT_SIZE),
            JIT_PAGE_BYTES - SLOT_SIZE,
        );
        put(buf, n, persistent);
    }
}

fn sin_q8(angle: i32) -> i32 {
    // Q8.8 sine approx: angle in degrees scaled by 256? use 0..255 => 0..2pi
    let a = ((angle.rem_euclid(256)) as usize) & 255;
    SIN_Q8[a] as i32
}
fn cos_q8(angle: i32) -> i32 { sin_q8(angle + 64) }

#[rustfmt::skip]
static SIN_Q8: [i16; 256] = [
    0,6,13,19,25,31,38,44,50,56,62,68,74,80,86,92,98,104,109,115,121,126,132,137,142,147,152,157,162,167,172,177,
    181,185,190,194,198,202,206,209,213,216,220,223,226,229,231,234,237,239,241,243,245,247,248,250,251,252,253,254,255,255,256,256,
    256,256,256,255,255,254,253,252,251,250,248,247,245,243,241,239,237,234,231,229,226,223,220,216,213,209,206,202,198,194,190,185,
    181,177,172,167,162,157,152,147,142,137,132,126,121,115,109,104,98,92,86,80,74,68,62,56,50,44,38,31,25,19,13,6,
    0,-6,-13,-19,-25,-31,-38,-44,-50,-56,-62,-68,-74,-80,-86,-92,-98,-104,-109,-115,-121,-126,-132,-137,-142,-147,-152,-157,-162,-167,-172,-177,
    -181,-185,-190,-194,-198,-202,-206,-209,-213,-216,-220,-223,-226,-229,-231,-234,-237,-239,-241,-243,-245,-247,-248,-250,-251,-252,-253,-254,-255,-255,-256,-256,
    -256,-256,-256,-255,-255,-254,-253,-252,-251,-250,-248,-247,-245,-243,-241,-239,-237,-234,-231,-229,-226,-223,-220,-216,-213,-209,-206,-202,-198,-194,-190,-185,
    -181,-177,-172,-167,-162,-157,-152,-147,-142,-137,-132,-126,-121,-115,-109,-104,-98,-92,-86,-80,-74,-68,-62,-56,-50,-44,-38,-31,-25,-19,-13,-6,
];

pub fn host_table() -> *const usize { host_table_ptr() }
fn host_table_ptr() -> *const usize {
    unsafe {
        HOST_TABLE[0] = host_plot as *const () as usize;
        HOST_TABLE[1] = host_width as *const () as usize;
        HOST_TABLE[2] = host_height as *const () as usize;
        HOST_TABLE[3] = host_line as *const () as usize;
        HOST_TABLE[4] = host_clear as *const () as usize;
        HOST_TABLE[5] = host_sin_q8 as *const () as usize;
        HOST_TABLE[6] = host_cos_q8 as *const () as usize;
        HOST_TABLE[7] = host_tick as *const () as usize;
        HOST_TABLE[8] = host_scratch_get as *const () as usize;
        HOST_TABLE[9] = host_scratch_set as *const () as usize;
        HOST_TABLE[10] = host_putc as *const () as usize;
        HOST_TABLE[11] = host_stigmergy as *const () as usize;
        HOST_TABLE[12] = host_temporal as *const () as usize;
        core::ptr::addr_of!(HOST_TABLE) as *const usize
    }
}

// ---- page table walk: clear NX on JIT page ----
fn make_executable(virt: u64, phys_off: u64) -> Result<(), &'static str> {
    unsafe {
        let cr3: u64;
        asm!("mov {}, cr3", out(reg) cr3, options(nostack, preserves_flags));
        let p4 = ((cr3 & !0xfff) + phys_off) as *mut u64;
        let p4e = pte(p4, (virt >> 39) & 0x1ff)?;
        let p3 = ((p4e & !0xfff) + phys_off) as *mut u64;
        let p3e = pte(p3, (virt >> 30) & 0x1ff)?;
        if p3e & (1<<7) != 0 { clear_nx(p3, (virt>>30)&0x1ff)?; asm!("invlpg [{}]", in(reg) virt as usize, options(nostack, preserves_flags)); return Ok(()); }
        let p2 = ((p3e & !0xfff) + phys_off) as *mut u64;
        let p2e = pte(p2, (virt >> 21) & 0x1ff)?;
        if p2e & (1<<7) != 0 { clear_nx(p2, (virt>>21)&0x1ff)?; asm!("invlpg [{}]", in(reg) virt as usize, options(nostack, preserves_flags)); return Ok(()); }
        let p1 = ((p2e & !0xfff) + phys_off) as *mut u64;
        clear_nx(p1, (virt >> 12) & 0x1ff)?;
        asm!("invlpg [{}]", in(reg) virt as usize, options(nostack, preserves_flags));
        Ok(())
    }
}
unsafe fn pte(table: *mut u64, idx: u64) -> Result<u64, &'static str> {
    let e = *table.add(idx as usize);
    if e & 1 == 0 { Err("page not present") } else { Ok(e) }
}
unsafe fn clear_nx(table: *mut u64, idx: u64) -> Result<(), &'static str> {
    let e = table.add(idx as usize);
    let v = *e;
    if v & 1 == 0 { return Err("page not present"); }
    *e = v & !(1u64 << 63) | (1u64 << 1); // clear NX, set writable
    Ok(())
}

fn is_ident_cont(c: u8) -> bool { c.is_ascii_alphanumeric() || c==b'_' }

// ---- compiler ----
struct Compiler<'a> {
    src: &'a [u8],
    pos: usize,
    code: [u8; 4096],
    len: usize,
    vars: [Option<(u8,i32)>; 26],
    var_count: i32,
}

impl<'a> Compiler<'a> {
    fn new(src: &'a [u8]) -> Self { Self { src, pos:0, code:[0;4096], len:0, vars:[None;26], var_count:0 } }
    fn compile(&mut self) -> Result<usize, &'static str> {
        self.emit_prologue();
        self.skip_ws();
        let mut last_was_expr = false;
        while self.pos < self.src.len() {
            last_was_expr = self.stmt()?;
            self.skip_ws();
        }
        if !last_was_expr {
            self.emit_u8(0x48)?; self.emit_u8(0x31)?; self.emit_u8(0xC0)?; // xor rax,rax
        }
        self.emit_epilogue();
        Ok(self.len)
    }
    fn emit_u8(&mut self, b: u8) -> Result<(), &'static str> { if self.len>=self.code.len(){return Err("code too large");} self.code[self.len]=b; self.len+=1; Ok(()) }
    fn emit_u32(&mut self, v: u32) -> Result<(), &'static str> { for b in v.to_le_bytes() { self.emit_u8(b)?; } Ok(()) }
    fn emit_i32(&mut self, v: i32) -> Result<(), &'static str> { for b in v.to_le_bytes() { self.emit_u8(b)?; } Ok(()) }
    fn emit_u64(&mut self, v: u64) -> Result<(), &'static str> { for b in v.to_le_bytes() { self.emit_u8(b)?; } Ok(()) }

    fn emit_prologue(&mut self) {
        let _ = self.emit_u8(0x55); // push rbp
        let _ = self.emit_u8(0x48); let _ = self.emit_u8(0x89); let _ = self.emit_u8(0xE5); // mov rbp,rsp
        let _ = self.emit_u8(0x48); let _ = self.emit_u8(0x81); let _ = self.emit_u8(0xEC); let _ = self.emit_u32(0x400); // sub rsp,0x400
        let _ = self.emit_u8(0x48); let _ = self.emit_u8(0x89); let _ = self.emit_u8(0xBD); let _ = self.emit_i32(-0x300); // mov [rbp-0x300],rdi (host_table)
        let _ = self.emit_u8(0x48); let _ = self.emit_u8(0x89); let _ = self.emit_u8(0xB5); let _ = self.emit_i32(-0x308); // mov [rbp-0x308],rsi (tick)
    }
    fn emit_epilogue(&mut self) {
        let _ = self.emit_u8(0x48); let _ = self.emit_u8(0x89); let _ = self.emit_u8(0xEC); // mov rsp,rbp
        let _ = self.emit_u8(0x5D); // pop rbp
        let _ = self.emit_u8(0xC3); // ret
    }

    fn skip_ws(&mut self) { while self.pos < self.src.len() { let c=self.src[self.pos]; if c==b' '||c==b'\n'||c==b'\r'||c==b'\t'||c==b';'{ self.pos+=1; } else { break; } } }
    fn peek(&self) -> u8 { if self.pos<self.src.len(){self.src[self.pos]} else {0} }
    fn eat(&mut self, c:u8)->bool { self.skip_ws(); if self.peek()==c { self.pos+=1; true } else { false } }
    fn starts(&self, s:&[u8])->bool { self.src[self.pos..].starts_with(s) }

    fn stmt(&mut self) -> Result<bool, &'static str> {
        self.skip_ws();
        if self.pos >= self.src.len() { return Ok(false); }
        if self.starts(b"if") && !is_ident_cont(self.src.get(self.pos+2).copied().unwrap_or(0)) { self.stmt_if()?; return Ok(false); }
        if self.starts(b"while") && !is_ident_cont(self.src.get(self.pos+5).copied().unwrap_or(0)) { self.stmt_while()?; return Ok(false); }
        if self.starts(b"return") && !is_ident_cont(self.src.get(self.pos+6).copied().unwrap_or(0)) {
            self.pos += 6; self.expr()?; self.emit_epilogue(); return Ok(false);
        }
        if self.peek().is_ascii_lowercase() && !is_ident_cont(self.src.get(self.pos+1).copied().unwrap_or(0)) {
            let save = self.pos;
            let name = self.ident();
            self.skip_ws();
            if self.eat(b'=') && self.peek()!=b'=' {
                self.expr()?;
                let off = self.var_offset(name)?;
                self.emit_u8(0x48)?; self.emit_u8(0x89)?; self.emit_u8(0x85)?; self.emit_i32(-off)?; // mov [rbp-off],rax
                return Ok(false);
            }
            self.pos = save;
        }
        self.expr()?; Ok(true)
    }

    fn stmt_if(&mut self) -> Result<(), &'static str> {
        self.pos += 2; self.eat(b'('); self.expr()?; self.eat(b')');
        self.emit_u8(0x48)?; self.emit_u8(0x85)?; self.emit_u8(0xC0)?; // test rax,rax
        self.emit_u8(0x0F)?; self.emit_u8(0x84)?; let jz = self.len; self.emit_i32(0)?;
        self.block()?;
        self.skip_ws();
        if self.starts(b"else") && !is_ident_cont(self.src.get(self.pos+4).copied().unwrap_or(0)) {
            self.emit_u8(0xE9)?; let jmp = self.len; self.emit_i32(0)?;
            let else_t = self.len as i32; self.patch(jz, else_t - (jz as i32 + 4));
            self.pos += 4; self.block()?;
            let end = self.len as i32; self.patch(jmp, end - (jmp as i32 + 4));
        } else {
            let end = self.len as i32; self.patch(jz, end - (jz as i32 + 4));
        }
        Ok(())
    }

    fn stmt_while(&mut self) -> Result<(), &'static str> {
        self.pos += 5; let top = self.len as i32;
        self.eat(b'('); self.expr()?; self.eat(b')');
        self.emit_u8(0x48)?; self.emit_u8(0x85)?; self.emit_u8(0xC0)?;
        self.emit_u8(0x0F)?; self.emit_u8(0x84)?; let jz = self.len; self.emit_i32(0)?;
        self.block()?;
        self.emit_u8(0xE9)?; let rel = top - (self.len as i32 + 4); self.emit_i32(rel)?;
        let end = self.len as i32; self.patch(jz, end - (jz as i32 + 4));
        Ok(())
    }

    fn block(&mut self) -> Result<(), &'static str> {
        self.skip_ws();
        if self.eat(b'{') { self.skip_ws(); while !self.eat(b'}') { if self.pos>=self.src.len(){return Err("unclosed block");} self.stmt()?; self.skip_ws(); } }
        else { self.stmt()?; }
        Ok(())
    }
    fn patch(&mut self, at: usize, rel: i32) { let b=rel.to_le_bytes(); self.code[at..at+4].copy_from_slice(&b); }

    fn ident(&mut self) -> u8 { self.skip_ws(); let c=self.peek(); if c.is_ascii_lowercase(){self.pos+=1; c} else { b'a' } }
    fn var_offset(&mut self, name: u8) -> Result<i32, &'static str> {
        let idx = (name - b'a') as usize;
        if let Some((_, off)) = self.vars[idx] { return Ok(off); }
        self.var_count += 1;
        let off = 8 + self.var_count * 8;
        if off > 0x1F0 { return Err("too many vars"); }
        self.vars[idx] = Some((name, off));
        Ok(off)
    }

    fn expr(&mut self) -> Result<(), &'static str> { self.cmp() }
    fn cmp(&mut self) -> Result<(), &'static str> {
        self.add()?;
        loop {
            self.skip_ws();
            let op = if self.starts(b"==") { Some((b'=',2)) } else if self.starts(b"!=") { Some((b'!',2)) }
                else if self.starts(b"<=") { Some((b'l',2)) } else if self.starts(b">=") { Some((b'g',2)) }
                else if self.peek()==b'<' { Some((b'<',1)) } else if self.peek()==b'>' { Some((b'>',1)) } else { None };
            let Some((op,n)) = op else { break; };
            self.pos += n;
            self.emit_u8(0x50)?; self.add()?; // push lhs, eval rhs
            self.emit_u8(0x48)?; self.emit_u8(0x89)?; self.emit_u8(0xC1)?; // mov rcx,rax
            self.emit_u8(0x58)?; // pop rax
            self.emit_u8(0x48)?; self.emit_u8(0x39)?; self.emit_u8(0xC8)?; // cmp rax,rcx
            let (b1,b2) = match op { b'='=>(0x0F,0x94), b'!'=>(0x0F,0x95), b'<'=>(0x0F,0x9C), b'>'=>(0x0F,0x9F), b'l'=>(0x0F,0x9E), b'g'=>(0x0F,0x9D), _=>(0x0F,0x94) };
            self.emit_u8(b1)?; self.emit_u8(b2)?; self.emit_u8(0xC0)?; // setcc al
            self.emit_u8(0x48)?; self.emit_u8(0x0F)?; self.emit_u8(0xB6)?; self.emit_u8(0xC0)?; // movzx rax,al
        }
        Ok(())
    }
    fn add(&mut self) -> Result<(), &'static str> {
        self.mul()?;
        loop {
            self.skip_ws();
            let op = if self.peek()==b'+' {b'+'} else if self.peek()==b'-' {b'-'} else {0};
            if op==0 { break; } self.pos+=1;
            self.emit_u8(0x50)?; self.mul()?;
            self.emit_u8(0x48)?; self.emit_u8(0x89)?; self.emit_u8(0xC1)?; self.emit_u8(0x58)?;
            if op==b'+' { self.emit_u8(0x48)?; self.emit_u8(0x01)?; self.emit_u8(0xC8)?; }
            else { self.emit_u8(0x48)?; self.emit_u8(0x29)?; self.emit_u8(0xC8)?; }
        }
        Ok(())
    }
    fn mul(&mut self) -> Result<(), &'static str> {
        self.unary()?;
        loop {
            self.skip_ws();
            let op = match self.peek() { b'*'=>b'*', b'/'=>b'/', b'%'=>b'%', b'&'=>b'&', b'|'=>b'|', b'^'=>b'^', _=>0 };
            if op==0 { break; } self.pos+=1;
            self.emit_u8(0x50)?; self.unary()?;
            self.emit_u8(0x48)?; self.emit_u8(0x89)?; self.emit_u8(0xC1)?; self.emit_u8(0x58)?;
            match op {
                b'*' => { self.emit_u8(0x48)?; self.emit_u8(0x0F)?; self.emit_u8(0xAF)?; self.emit_u8(0xC1)?; }
                b'/' | b'%' => { self.emit_u8(0x48)?; self.emit_u8(0x99)?; self.emit_u8(0x48)?; self.emit_u8(0xF7)?; self.emit_u8(0xF9)?; if op==b'%' { self.emit_u8(0x48)?; self.emit_u8(0x89)?; self.emit_u8(0xD0)?; } }
                b'&' => { self.emit_u8(0x48)?; self.emit_u8(0x21)?; self.emit_u8(0xC8)?; }
                b'|' => { self.emit_u8(0x48)?; self.emit_u8(0x09)?; self.emit_u8(0xC8)?; }
                b'^' => { self.emit_u8(0x48)?; self.emit_u8(0x31)?; self.emit_u8(0xC8)?; }
                _ => {}
            }
        }
        Ok(())
    }
    fn unary(&mut self) -> Result<(), &'static str> {
        self.skip_ws();
        if self.eat(b'-') { self.unary()?; self.emit_u8(0x48)?; self.emit_u8(0xF7)?; self.emit_u8(0xD8)?; return Ok(()); }
        self.primary()
    }
    fn primary(&mut self) -> Result<(), &'static str> {
        self.skip_ws();
        if self.eat(b'(') { self.expr()?; self.eat(b')'); return Ok(()); }
        if self.peek().is_ascii_digit() {
            let mut v:i64=0;
            while self.peek().is_ascii_digit() { v = v.saturating_mul(10).saturating_add((self.peek()-b'0') as i64); self.pos+=1; }
            self.emit_u8(0x48)?; self.emit_u8(0xB8)?; self.emit_u64(v as u64)?; return Ok(());
        }
        if self.starts(b"arg") && !is_ident_cont(self.src.get(self.pos+3).copied().unwrap_or(0)) {
            self.pos += 3;
            self.emit_u8(0x48)?; self.emit_u8(0x8B)?; self.emit_u8(0x85)?; self.emit_i32(-0x308)?; // mov rax,[rbp-0x308]
            return Ok(());
        }
        if self.starts(b"host") && !is_ident_cont(self.src.get(self.pos+4).copied().unwrap_or(0)) {
            self.pos += 4; self.eat(b'(');
            // parse up to 5 args: id, a0, a1, a2, a3
            let mut argc = 0usize;
            let mut first = true;
            while !self.eat(b')') {
                if !first { self.eat(b','); }
                first = false;
                self.expr()?; // rax = arg
                self.emit_u8(0x50)?; // push
                argc += 1;
                if argc > 5 { return Err("host() max 5 args"); }
                self.skip_ws();
                if self.peek()==b',' { self.pos+=1; }
                if self.pos>=self.src.len() { return Err("unclosed host()"); }
            }
            // pad to 5 args with 0
            for _ in argc..5 { self.emit_u8(0x48)?; self.emit_u8(0x31)?; self.emit_u8(0xC0)?; self.emit_u8(0x50)?; } // xor rax,rax; push
            // pushed in order: id, a0, a1, a2, a3 -> pop gives r9=a3, rcx=a2, rdx=a1, rsi=a0, rdi=id
            self.emit_u8(0x41)?; self.emit_u8(0x59)?; // pop r9 (a3)
            self.emit_u8(0x59)?; // pop rcx (a2)
            self.emit_u8(0x5A)?; // pop rdx (a1)
            self.emit_u8(0x5E)?; // pop rsi (a0)
            self.emit_u8(0x5F)?; // pop rdi (id)
            // Unsigned bounds check: if (id as u64) >= HOST_COUNT { rax = 0; jmp done; }
            self.emit_u8(0x48)?; self.emit_u8(0x83)?; self.emit_u8(0xFF)?; self.emit_u8(HOST_COUNT as u8)?; // cmp rdi, 10
            self.emit_u8(0x72)?; self.emit_u8(0x05)?; // jb +5 (in_bounds)
            self.emit_u8(0x48)?; self.emit_u8(0x31)?; self.emit_u8(0xC0)?; // xor rax,rax
            self.emit_u8(0xEB)?; let jmp_end = self.len; self.emit_u8(0)?; // jmp end
            // in_bounds: call extern "sysv64" fn(a0=rdi, a1=rsi, a2=rdx, a3=rcx)
            self.emit_u8(0x49)?; self.emit_u8(0x89)?; self.emit_u8(0xF8)?; // mov r8,rdi (id)
            self.emit_u8(0x48)?; self.emit_u8(0x89)?; self.emit_u8(0xF7)?; // mov rdi,rsi (a0)
            self.emit_u8(0x48)?; self.emit_u8(0x89)?; self.emit_u8(0xD6)?; // mov rsi,rdx (a1)
            self.emit_u8(0x48)?; self.emit_u8(0x89)?; self.emit_u8(0xCA)?; // mov rdx,rcx (a2)
            self.emit_u8(0x4C)?; self.emit_u8(0x89)?; self.emit_u8(0xC9)?; // mov rcx,r9  (a3)
            self.emit_u8(0x48)?; self.emit_u8(0x8B)?; self.emit_u8(0x85)?; self.emit_i32(-0x300)?; // mov rax,[rbp-0x300]
            self.emit_u8(0x4A)?; self.emit_u8(0x8B)?; self.emit_u8(0x04)?; self.emit_u8(0xC0)?; // mov rax,[rax+r8*8]
            self.emit_u8(0xFF)?; self.emit_u8(0xD0)?; // call rax
            self.code[jmp_end] = (self.len - jmp_end - 1) as u8;
            return Ok(());
        }
        if self.peek().is_ascii_lowercase() && !is_ident_cont(self.src.get(self.pos+1).copied().unwrap_or(0)) {
            let name = self.ident();
            let off = self.var_offset(name)?;
            self.emit_u8(0x48)?; self.emit_u8(0x8B)?; self.emit_u8(0x85)?; self.emit_i32(-off)?; // mov rax,[rbp-off]
            return Ok(());
        }
        Err("unexpected token")
    }
}
