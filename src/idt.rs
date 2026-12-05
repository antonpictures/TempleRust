//! Minimal x86-64 IDT: catch #UD/#GP/#PF/#DF from bad JIT code, record the
//! fault vector in the CMOS flight recorder, then warm-reboot via port 0x64.

use core::arch::asm;
use core::sync::atomic::{AtomicU64, AtomicBool, Ordering};

#[derive(Clone, Copy)]
#[repr(C, packed)]
struct IdtEntry {
    offset_low: u16,
    selector: u16,
    flags: u8,
    offset_mid: u16,
    offset_high: u32,
    reserved: u32,
}

impl IdtEntry {
    const fn zero() -> Self {
        Self { offset_low: 0, selector: 0, flags: 0, offset_mid: 0, offset_high: 0, reserved: 0 }
    }
    fn gate(mut self, addr: u64) -> Self {
        self.offset_low = addr as u16;
        self.offset_mid = (addr >> 16) as u16;
        self.offset_high = (addr >> 32) as u32;
        self.selector = 0x08; // kernel code segment
        self.flags = 0x8E;    // present, DPL=0, 64-bit interrupt gate
        self
    }
}

static mut IDT: [IdtEntry; 256] = [IdtEntry::zero(); 256];

/// Hardware frame counter (60 Hz via PIT channel 0 / IRQ0).
pub static FRAME_TICK: AtomicU64 = AtomicU64::new(0);
/// Set by IRQ0; cleared by the main loop after processing.
pub static FRAME_READY: AtomicBool = AtomicBool::new(false);

extern "C" {
    fn isr_ud();
    fn isr_gp();
    fn isr_pf();
    fn isr_df();
    fn isr_timer();
}

core::arch::global_asm!(
    ".global isr_ud",
    ".global isr_gp",
    ".global isr_pf",
    ".global isr_df",
    ".global isr_timer",
    ".global fault_common",
    "isr_ud:", "push 6", "jmp fault_common",
    "isr_gp:", "push 13", "jmp fault_common",
    "isr_pf:", "push 14", "jmp fault_common",
    "isr_df:", "push 8", "jmp fault_common",
    "isr_timer:",
    "  push rax",
    "  push rdi",
    "  mov rdi, 1",
    "  call timer_handler",
    "  pop rdi",
    "  pop rax",
    "  iretq",
    "fault_common:",
    "  mov rdi, rsp",
    "  call fault_handler",
    "1: hlt",
    "  jmp 1b",
);

/// Called from asm with rdi = pointer to pushed vector number.
#[no_mangle]
extern "C" fn fault_handler(vec_ptr: *const u64) -> ! {
    let vec = unsafe { *vec_ptr } as u8;
    crate::recovery::record_fault(vec);
    crate::serial::puts("\r\n*** RING-0 FAULT *** vector=");
    crate::serial::put_hex(vec as u64);
    crate::serial::puts(" :: warm reboot\r\n");
    warm_reboot()
}

/// Pulse the keyboard controller reset line (0x64 = 0xFE).
fn warm_reboot() -> ! {
    unsafe {
        asm!("out 0x64, al", in("al") 0xFEu8, options(nostack));
        loop { asm!("hlt", options(nostack)); }
    }
}

/// Kick the IB700 watchdog (pet = 0x31 then 0x30).
pub fn kick_watchdog() {
    unsafe {
        asm!("out dx, al", in("dx") 0x443u16, in("al") 0x31u8, options(nostack));
        asm!("out dx, al", in("dx") 0x443u16, in("al") 0x30u8, options(nostack));
    }
}

/// Called from IRQ0 handler. Increments frame counter.
#[no_mangle]
extern "C" fn timer_handler(_dummy: u64) {
    FRAME_TICK.fetch_add(1, Ordering::Relaxed);
    FRAME_READY.store(true, Ordering::Relaxed);
    // Send EOI to master PIC
    unsafe { asm!("out 0x20, al", in("al") 0x20u8, options(nostack)); }
}

/// Program PIT channel 0 to 60 Hz and unmask IRQ0 in the PIC.
pub fn timer_init() {
    unsafe {
        // PIT channel 0, mode 3 (square wave), lo/hi byte
        let divisor: u16 = (1_193_182 / 60) as u16;
        asm!("out 0x43, al", in("al") 0x36u8, options(nostack));
        asm!("out 0x40, al", in("al") (divisor & 0xFF) as u8, options(nostack));
        asm!("out 0x40, al", in("al") ((divisor >> 8) & 0xFF) as u8, options(nostack));
        // Unmask IRQ0 in master PIC (clear bit 0)
        let mask = asm_inb(0x21);
        asm_outb(0x21, mask & !1);
    }
    crate::serial::puts("[TIMER] PIT 60Hz + IRQ0 unmasked\r\n");
}

#[inline(always)]
unsafe fn asm_inb(port: u16) -> u8 {
    let v: u8;
    asm!("in al, dx", in("dx") port, out("al") v, options(nostack, preserves_flags));
    v
}
#[inline(always)]
unsafe fn asm_outb(port: u16, v: u8) {
    asm!("out dx, al", in("dx") port, in("al") v, options(nostack, preserves_flags));
}

pub fn init() {
    unsafe {
        IDT[6] = IDT[6].gate(isr_ud as *const () as u64);
        IDT[13] = IDT[13].gate(isr_gp as *const () as u64);
        IDT[14] = IDT[14].gate(isr_pf as *const () as u64);
        IDT[8] = IDT[8].gate(isr_df as *const () as u64);
        // IRQ0 (timer) -> interrupt 32
        IDT[32] = IDT[32].gate(isr_timer as *const () as u64);
        let limit = (core::mem::size_of::<[IdtEntry; 256]>() - 1) as u16;
        let base = core::ptr::addr_of!(IDT) as u64;
        let mut desc: [u8; 10] = [0; 10];
        desc[0..2].copy_from_slice(&limit.to_le_bytes());
        desc[2..10].copy_from_slice(&base.to_le_bytes());
        asm!("lidt [{}]", in(reg) desc.as_ptr(), options(nostack));
    }
    crate::serial::puts("[IDT] fault handlers installed\r\n");
}

pub fn fault_count_hint() -> u8 {
    let b = crate::recovery::read_all();
    b[3]
}
