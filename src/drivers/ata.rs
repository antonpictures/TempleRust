//! Bare-metal ATA PIO driver (x86_64 `in`/`out`), `#![no_std]`, no-alloc.
//! Primary master, ports 0x1F0..0x1F7, LBA28, READ SECTORS PIO (0x20), 512-byte sectors.
//! `mod drivers;` wired in `src/main.rs`. LBA28 **master `0xE0`**; **slave `0xF0`** helper added for QEMU second IDE drive. NOT claimed QEMU-tested.
#![no_std]

pub const ATA_PRIMARY_BASE: u16 = 0x1F0;
const ATA_DATA: u16 = ATA_PRIMARY_BASE;
const ATA_SECTOR_COUNT: u16 = ATA_PRIMARY_BASE + 2;
const ATA_LBA_LOW: u16 = ATA_PRIMARY_BASE + 3;
const ATA_LBA_MID: u16 = ATA_PRIMARY_BASE + 4;
const ATA_LBA_HIGH: u16 = ATA_PRIMARY_BASE + 5;
const ATA_DEVICE: u16 = ATA_PRIMARY_BASE + 6;
const ATA_COMMAND: u16 = ATA_PRIMARY_BASE + 7;
const ATA_STATUS: u16 = ATA_PRIMARY_BASE + 7;
const ATA_CMD_READ_SECTORS_PIO: u8 = 0x20;
const LBA_MASTER: u8 = 0xE0;
const LBA_SLAVE: u8 = 0xF0;
const STATUS_ERR: u8 = 0x01;
const STATUS_BSY: u8 = 0x80;
pub const SECTOR_SIZE: usize = 512;

pub struct Ata;

impl Ata {
    pub fn new() -> Self { Ata }

    fn read_status() -> u8 {
        let s: u8;
        unsafe { core::arch::asm!("in al, dx", out("al") s, in("dx") ATA_STATUS, options(nostack, preserves_flags)); }
        s
    }
    fn outb(port: u16, v: u8) { unsafe { core::arch::asm!("out dx, al", in("dx") port, in("al") v, options(nostack, preserves_flags)); } }
    fn inw(port: u16) -> u16 { let v: u16; unsafe { core::arch::asm!("in ax, dx", out("ax") v, in("dx") port, options(nostack, preserves_flags)); } v }

    fn wait_ready() -> Result<(), &'static str> {
        for _ in 0..1_000_000u32 {
            let s = Self::read_status();
            if s & STATUS_BSY == 0 && s & STATUS_ERR == 0 { return Ok(()); }
        }
        Err("ATA not ready")
    }

    /// Read `num_sectors` 512-byte sectors starting at absolute LBA `lba` into `out`.
    /// `out.len() >= num_sectors * 512`. LBA28 master. num_sectors 1..=256.
    pub fn read_sectors(&mut self, lba: u32, num_sectors: u16, out: &mut [u8]) -> Result<(), &'static str> {
        if num_sectors == 0 || num_sectors > 256 { return Err("num_sectors"); }
        if out.len() < num_sectors as usize * SECTOR_SIZE { return Err("buffer too small"); }
        Self::wait_ready()?;
        Self::outb(ATA_DEVICE, LBA_MASTER | ((lba >> 24) & 0x0F) as u8); // LBA28 + master
        Self::outb(ATA_SECTOR_COUNT, num_sectors as u8);
        Self::outb(ATA_LBA_LOW, (lba & 0xFF) as u8);
        Self::outb(ATA_LBA_MID, ((lba >> 8) & 0xFF) as u8);
        Self::outb(ATA_LBA_HIGH, ((lba >> 16) & 0xFF) as u8);
        Self::outb(ATA_COMMAND, ATA_CMD_READ_SECTORS_PIO);
        Self::wait_ready()?;
        let mut byte = 0usize;
        for _ in 0..num_sectors {
            for _ in 0..(SECTOR_SIZE / 2) {
                let w = Self::inw(ATA_DATA);
                out[byte] = (w & 0xFF) as u8;
                out[byte + 1] = (w >> 8) as u8;
                byte += 2;
            }
        }
        Ok(())
    }
}

impl Ata {
    /// Read sectors from LBA28 **slave** (`0xF0`), e.g. QEMU `-drive ... if=ide,index=1`.
    /// Keeps master `read_sectors` (`0xE0`). NOT claimed QEMU-tested. No silent.
    pub fn read_sectors_slave(&mut self, lba: u32, num_sectors: u16, out: &mut [u8]) -> Result<(), &'static str> {
        if num_sectors == 0 || num_sectors > 256 { return Err("num_sectors"); }
        if out.len() < num_sectors as usize * SECTOR_SIZE { return Err("buffer too small"); }
        Self::wait_ready()?;
        Self::outb(ATA_DEVICE, LBA_SLAVE | ((lba >> 24) & 0x0F) as u8); // LBA28 + slave
        Self::outb(ATA_SECTOR_COUNT, num_sectors as u8);
        Self::outb(ATA_LBA_LOW, (lba & 0xFF) as u8);
        Self::outb(ATA_LBA_MID, ((lba >> 8) & 0xFF) as u8);
        Self::outb(ATA_LBA_HIGH, ((lba >> 16) & 0xFF) as u8);
        Self::outb(ATA_COMMAND, ATA_CMD_READ_SECTORS_PIO);
        Self::wait_ready()?;
        let mut byte = 0usize;
        for _ in 0..num_sectors {
            for _ in 0..(SECTOR_SIZE / 2) {
                let w = Self::inw(ATA_DATA);
                out[byte] = (w & 0xFF) as u8;
                out[byte + 1] = (w >> 8) as u8;
                byte += 2;
            }
        }
        Ok(())
    }
}

impl crate::fs::redsea::BlockDevice for Ata {
    /// RedSea FS block read: one 512-byte sector at absolute LBA `clus`.
    /// (LBA28; PIO; BLK_SIZE bytes out; Err on failure — no silent.)
    /// Uses the SLAVE bus (0xF0) — the QEMU second IDE drive where TempleOS.ISO
    /// (RedSea) lives; matches the verified `atapeek` read path.
    fn read_sector(&mut self, clus: u64, out: &mut [u8; crate::fs::redsea::BLK_SIZE]) -> Result<(), &'static str> {
        self.read_sectors_slave(clus as u32, 1, out)
    }
}
