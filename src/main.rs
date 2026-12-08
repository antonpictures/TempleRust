#![no_std]
#![no_main]
#![allow(dead_code)]

mod console;
mod afteregypt;
mod audio;
mod blockdrop;
mod homeostasis;
mod mouse;
mod msg;
mod boot_greeting;
mod flapbat;
mod crypto;
mod doodle;
mod tictactoe;
mod font;
mod hooks;
mod idt;
mod jit;
mod keyboard;
mod llama;
mod llm;
mod llm_core;
mod llm_tables;
mod llm_tok;
mod llm_tok_data;
mod fractal;
mod pong;
mod presets;
mod recovery;
mod serial;
mod shell;
mod doldoc;
mod gr;
mod holyc;
mod slots;
mod telemetry;
mod varoom;
mod proto;
mod vga;
mod videopoker;
mod drivers;
mod fs;
mod rtc;
mod stigmergy;
mod trig;
mod cycles;
mod replay;
mod tinyllm;
mod fly;
mod paint;
mod creature;
mod time_diag;
mod templeos;

use bootloader_api::config::{BootloaderConfig, Mapping};
use bootloader_api::{entry_point, BootInfo};
use core::arch::asm;

/// Map physical memory so Phase 2 can clear the JIT page's NO_EXECUTE bit.
pub static BOOTLOADER_CONFIG: BootloaderConfig = {
    let mut config = BootloaderConfig::new_default();
    config.mappings.physical_memory = Some(Mapping::Dynamic);
    config.kernel_stack_size = 512 * 1024;
    config
};

entry_point!(kernel_main, config = &BOOTLOADER_CONFIG);

fn kernel_main(boot_info: &'static mut BootInfo) -> ! {
    serial::init();
    slogln!("=== TEMPLE RUST 0.5 / ring-0 / no floats ===");
    slogln!("kernel_addr={:#x}", boot_info.kernel_addr);

    // EFER.NXE stays enabled. Phase 2 clears NO_EXECUTE only on the JIT page
    // via the physical-memory mapping, avoiding #PF from reserved NX bits.

    let phys_off = match boot_info.physical_memory_offset.into_option() {
        Some(o) => o,
        None => { serial::puts("no physical_memory_offset\r\n"); halt_loop() }
    };
    slogln!("physical_memory_offset={:#x}", phys_off);

    let fb = boot_info.framebuffer.as_mut().expect("bootloader framebuffer required");
    let info = fb.info();
    slogln!("framebuffer {}x{} stride={} fmt={:?} bpp={}", info.width, info.height, info.stride, info.pixel_format, info.bytes_per_pixel);

    console::init(fb);
    console::clear_all();
    console::init_split();
    jit::init(phys_off);
    slots::init_boot_id();
    idt::init();
    idt::timer_init();
    crate::mouse::init();

    // Boot-time auto-recovery: if the last JIT frame crashed, roll back.
    let raw = recovery::read_all();
    serial::puts("[BOOT] recorder magic=");
    serial::put_hex(raw[0] as u64);
    serial::puts(" state=");
    serial::put_hex(raw[1] as u64);
    serial::puts(" vec=");
    serial::put_hex(raw[3] as u64);
    serial::puts("\r\n");
    if let Some((slot, vec, hash)) = recovery::check_recovery() {
        serial::puts("[RECOVERY] JIT fault vector=");
        serial::put_hex(vec as u64);
        serial::puts(" slot=");
        serial::put_hex(slot as u64);
        serial::puts(" hash=");
        serial::puts(core::str::from_utf8(&recovery::hex8(&hash)).unwrap_or("????????????????"));
        serial::puts("\r\n[RECOVERY] rolled back to known-good; system OK\r\n");
        serial::puts("[SCAR] BOOT auto-recovery fault; slot rolled back\r\n");
        hooks::reset_all();
        recovery::clear();
    }

    console::puts("TEMPLE RUST 0.6  ring-0 / TLMA3 / skills\n");
    console::puts("COM1 ready  |  cube/oracle/jit/patch/reset\n");
    console::puts("Type 'help'.\n\n");
    // Default boot frame = AI-generated greeting (baked HolyRust, compiled at boot).
    // Falls back to the native cube if compilation fails (e.g. a bad regeneration).
    match jit::compile_frame_slot(boot_greeting::BOOT_GREETING_SOURCE, core::ptr::null()) {
        Some((ptr, _len)) => {
            hooks::set_frame(ptr);
            serial::puts("[HOOK] ai_greeting (local-model generated)\r\n");
        }
        None => {
            hooks::set_frame(presets::cube_frame as *const ());
            serial::puts("[HOOK] cube_preset (greeting compile failed, fallback)\r\n");
        }
    }
    shell::run()
}

/// Clear EFER.NXE (bit 11) so the hand-rolled JIT page is executable in Phase 2.
/// Alternative: clear NO_EXECUTE on one PTE via the physical-memory mapping.
fn disable_nx() {
    const EFER: u32 = 0xC0000080;
    const NXE: u64 = 1 << 11;
    unsafe {
        let low: u32;
        let high: u32;
        asm!("rdmsr", in("ecx") EFER, out("eax") low, out("edx") high, options(nostack));
        let value = ((high as u64) << 32) | low as u64;
        let value = value & !NXE;
        asm!(
            "wrmsr",
            in("ecx") EFER,
            in("eax") value as u32,
            in("edx") (value >> 32) as u32,
            options(nostack),
        );
    }
}

fn halt_loop() -> ! {
    loop {
        unsafe { asm!("hlt", options(nostack)) };
    }
}

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    serial::puts("\r\n*** KERNEL PANIC ***\r\n");
    halt_loop()
}
