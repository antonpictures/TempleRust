//! Atomic kernel hook table for live hot-patching.

use core::sync::atomic::{AtomicPtr, Ordering};

pub type FrameHook = extern "sysv64" fn(host_table: *const usize, tick: u64) -> i64;
pub type CmdHook = extern "sysv64" fn(host_table: *const usize, arg: i64) -> i64;

static ON_FRAME: AtomicPtr<()> = AtomicPtr::new(core::ptr::null_mut());
static CUSTOM_CMD: AtomicPtr<()> = AtomicPtr::new(core::ptr::null_mut());

pub fn set_frame(ptr: *const ()) { ON_FRAME.store(ptr as *mut (), Ordering::SeqCst); }
pub fn clear_frame() { ON_FRAME.store(core::ptr::null_mut(), Ordering::SeqCst); }
pub fn frame() -> Option<FrameHook> {
    let p = ON_FRAME.load(Ordering::SeqCst);
    if p.is_null() { None } else { Some(unsafe { core::mem::transmute(p) }) }
}

pub fn set_cmd(ptr: *const ()) { CUSTOM_CMD.store(ptr as *mut (), Ordering::SeqCst); }
pub fn clear_cmd() { CUSTOM_CMD.store(core::ptr::null_mut(), Ordering::SeqCst); }
pub fn cmd() -> Option<CmdHook> {
    let p = CUSTOM_CMD.load(Ordering::SeqCst);
    if p.is_null() { None } else { Some(unsafe { core::mem::transmute(p) }) }
}

pub fn raw_ptrs() -> (usize, usize) {
    (
        ON_FRAME.load(Ordering::SeqCst) as usize,
        CUSTOM_CMD.load(Ordering::SeqCst) as usize,
    )
}

pub fn reset_all() { clear_frame(); clear_cmd(); }
