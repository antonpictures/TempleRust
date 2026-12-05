// src/time_diag.rs — Pure no_std Rust live pixel diagnostic for LLM loop awareness.
// Paints failure states directly into the TempleOS framebuffer so drift/echo/miss
// are visible as pixels, not just log text. All inputs come from Ring-0 hardware
// (FRAME_TICK, fly tick, TSC-derived latency) plus bridge-supplied metrics.

use crate::console;
use crate::fly;
use crate::idt;

pub struct LoopDiagState {
    pub last_frame_tick: u64,
    pub last_fly_tick: u32,
    pub last_latency_ms: u32,
    pub last_skew_ms: i32,
    pub echo_faults: u32,
    pub miss_faults: u32,
    pub cycle_count: u32,
}

impl LoopDiagState {
    pub const fn new() -> Self {
        Self {
            last_frame_tick: 0,
            last_fly_tick: 0,
            last_latency_ms: 0,
            last_skew_ms: 0,
            echo_faults: 0,
            miss_faults: 0,
            cycle_count: 0,
        }
    }
}

static mut DIAG: LoopDiagState = LoopDiagState::new();

fn fill_rect(x0: i32, y0: i32, w: i32, h: i32, color: u8) {
    if w <= 0 || h <= 0 {
        return;
    }
    let mut dy = 0;
    while dy < h {
        let mut dx = 0;
        while dx < w {
            console::plot((x0 + dx) as isize, (y0 + dy) as isize, color);
            dx += 1;
        }
        dy += 1;
    }
}

/// Record one loop sample and paint live pixel indicators.
/// `put_px` is unused (kept for API compat); we write via console::plot.
pub fn record_and_paint(
    latency_ms: u32,
    skew_ms: i32,
    is_echo_or_stale: bool,
    is_draw_miss: bool,
    miss_x: i32,
    miss_y: i32,
) {
    unsafe {
        let now_frame = idt::FRAME_TICK.load(core::sync::atomic::Ordering::Relaxed);
        let (fly_x, fly_y) = fly::pos();
        let fly_t = fly::ticks();

        let df = now_frame.saturating_sub(DIAG.last_frame_tick);
        let dt = fly_t.wrapping_sub(DIAG.last_fly_tick);

        DIAG.cycle_count = DIAG.cycle_count.saturating_add(1);
        DIAG.last_latency_ms = latency_ms;
        DIAG.last_skew_ms = skew_ms;
        if is_echo_or_stale {
            DIAG.echo_faults = DIAG.echo_faults.saturating_add(1);
        }
        if is_draw_miss {
            DIAG.miss_faults = DIAG.miss_faults.saturating_add(1);
        }

        // Top-right live telemetry scope (x: 500..620, y: 12..68)
        let scope_x = 500;
        let scope_y = 12;
        fill_rect(scope_x, scope_y, 120, 56, 0);

        // 1. Frame tick delta bar (green if ticks advanced, red if frozen)
        let frame_bar_w = ((df.min(100)) as i32).max(2);
        let frame_color = if df == 0 { 4 } else { 2 };
        fill_rect(scope_x + 4, scope_y + 6, frame_bar_w, 8, frame_color);

        // 2. Fly tick delta bar (cyan if moving, yellow if stalled)
        let fly_bar_w = ((dt.min(100)) as i32).max(2);
        let fly_color = if dt == 0 { 14 } else { 3 };
        fill_rect(scope_x + 4, scope_y + 18, fly_bar_w, 8, fly_color);

        // 3. LLM turn latency bar (1px per 50ms, capped at 104px)
        let lat_w = ((latency_ms / 50) as i32).clamp(2, 104);
        let lat_color = if latency_ms > 4000 {
            4
        } else if latency_ms > 1500 {
            14
        } else {
            10
        };
        fill_rect(scope_x + 4, scope_y + 30, lat_w, 8, lat_color);

        // 4. Fault / awareness failure blocks (echo faults in magenta=5, draw/cmd misses in red=4)
        let echo_w = ((DIAG.echo_faults as i32) * 8).min(50);
        let miss_w = ((DIAG.miss_faults as i32) * 8).min(50);
        if echo_w > 0 {
            fill_rect(scope_x + 4, scope_y + 42, echo_w, 8, 5);
        }
        if miss_w > 0 {
            fill_rect(scope_x + 56, scope_y + 42, miss_w, 8, 4);
        }

        // If a drawing/command missed or was denied, mark a crosshair at (miss_x, miss_y)
        if is_draw_miss && miss_x >= 0 && miss_y >= 0 {
            let mut i = -6;
            while i <= 6 {
                console::plot((miss_x + i) as isize, miss_y as isize, 4);
                console::plot(miss_x as isize, (miss_y + i) as isize, 4);
                i += 1;
            }
        }

        // Drop a small diagnostic pixel stamp near fly position when skew exceeds 250ms
        if skew_ms.abs() > 250 {
            fill_rect(fly_x - 2, fly_y - 2, 5, 5, 14);
        }

        DIAG.last_frame_tick = now_frame;
        DIAG.last_fly_tick = fly_t;
    }
}
