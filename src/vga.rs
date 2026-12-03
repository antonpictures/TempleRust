//! Planar VGA 640x480 / 16 colors (mode 12h), port IO skeleton.
//! Phase 0: only the primitives. Phase 1 turns these into the shell painter.

use crate::serial::{inb, outb};

const SEQUENCER_INDEX: u16 = 0x3C4;
const SEQUENCER_DATA: u16 = 0x3C5;
const GRAPHICS_INDEX: u16 = 0x3CE;
const GRAPHICS_DATA: u16 = 0x3CF;
const PLANE_MASK: u16 = 0x3CD;
const VGA_MEMORY: usize = 0xA0000;

/// Select which of the four planar bitplanes CPU writes go to.
pub unsafe fn write_plane(plane: u8) {
    outb(SEQUENCER_INDEX, 2);
    outb(SEQUENCER_DATA, 1 << (plane & 3));
}

/// Select which plane CPU reads come from (map mask register).
pub unsafe fn read_plane(plane: u8) {
    outb(PLANE_MASK, plane & 3);
}

/// Switch to 640x480 16-color planar mode (BIOS VBE services live in Phase 1;
/// this is the raw CRTC/sequencer path for when we boot without a framebuffer).
pub unsafe fn set_mode_12h() {
    // Sequencer: reset, then 4-plane chained, 640-wide.
    outb(SEQUENCER_INDEX, 0);
    outb(SEQUENCER_DATA, 1); // synchronous reset
    outb(SEQUENCER_INDEX, 1);
    outb(SEQUENCER_DATA, 0); // no asynchronous reset
    outb(SEQUENCER_INDEX, 4);
    outb(SEQUENCER_DATA, 0x06); // 4 planes, not chained
    outb(SEQUENCER_INDEX, 5);
    outb(SEQUENCER_DATA, 0x02); // even/odd address
    // Graphics controller: 16-color planar graphics mode.
    outb(GRAPHICS_INDEX, 4);
    outb(GRAPHICS_DATA, 0); // read plane 0
    outb(GRAPHICS_INDEX, 5);
    outb(GRAPHICS_DATA, 0); // no odd/even, write mode 0
    outb(GRAPHICS_INDEX, 6);
    outb(GRAPHICS_DATA, 4); // graphics mode, 64K window at 0xA0000
}

/// Write one pixel in the selected plane. The bit mask isolates the pixel bit,
/// so a plane write cannot clobber its neighbours.
pub unsafe fn put_pixel(x: usize, y: usize, color: u8) {
    let address = VGA_MEMORY + y * 80 + x / 8;
    let bit = 1u8 << (7 - (x % 8));
    write_plane(color & 3); // color selects the plane
    outb(GRAPHICS_INDEX, 0x08);
    outb(GRAPHICS_DATA, bit); // bit mask
    let _latch = core::ptr::read_volatile(address as *const u8); // load the latch
    let plane_bit = (color >> 2) & 1; // bit within the plane
    core::ptr::write_volatile(address as *mut u8, if plane_bit != 0 { bit } else { 0 });
}
