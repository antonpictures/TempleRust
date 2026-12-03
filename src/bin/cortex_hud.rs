#![cfg(not(target_os = "none"))]
//! TempleRust Desktop Cortex HUD — Talking face + persistent subtitles.
//! Floats borderless on your desktop next to the QEMU window.
//! Speaks in lockstep with TempleRust Ring-0 and `say -v Reed`.

use eframe::egui;
use std::fs;
use std::time::{Duration, Instant};

const SUBTITLE_PATH: &str = "/tmp/temple_subtitle.txt";

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([460.0, 200.0])
            .with_always_on_top()
            .with_decorations(false)
            .with_transparent(true),
        ..Default::default()
    };

    eframe::run_native(
        "TempleRust Cortex HUD",
        options,
        Box::new(|_cc| Ok(Box::new(CortexHudApp::default()))),
    )
}

struct CortexHudApp {
    full_text: String,
    visible_chars: usize,
    last_tick: Instant,
    last_poll: Instant,
    last_speech_time: Instant,
    last_nonempty_time: Instant,
}

impl Default for CortexHudApp {
    fn default() -> Self {
        Self {
            full_text: "CORTEX ONLINE. RING-0 READY.".to_string(),
            visible_chars: 0,
            last_tick: Instant::now(),
            last_poll: Instant::now(),
            last_speech_time: Instant::now(),
            last_nonempty_time: Instant::now(),
        }
    }
}

impl eframe::App for CortexHudApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        egui::Color32::TRANSPARENT.to_normalized_gamma_f32()
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Poll bridge output file every 60ms
        if self.last_poll.elapsed() >= Duration::from_millis(60) {
            self.last_poll = Instant::now();
            if let Ok(text) = fs::read_to_string(SUBTITLE_PATH) {
                let trimmed = text.trim();
                if !trimmed.is_empty() && trimmed != self.full_text {
                    self.full_text = trimmed.to_string();
                    self.visible_chars = 0;
                    self.last_tick = Instant::now();
                    self.last_speech_time = Instant::now();
                    self.last_nonempty_time = Instant::now();
                }
                // Keep the last message on screen instead of clearing it.
                // Only reset after the file has been empty for a while.
                if trimmed.is_empty() && !self.full_text.is_empty() {
                    if self.last_nonempty_time.elapsed() >= Duration::from_secs(12) {
                        self.full_text.clear();
                        self.visible_chars = 0;
                    }
                } else if !trimmed.is_empty() {
                    self.last_nonempty_time = Instant::now();
                }
            }
        }

        let total_chars = self.full_text.chars().count();
        let is_speaking = self.visible_chars < total_chars;

        // Advance subtitle typewriter (~45ms per character matches `say -v Reed` speed)
        if is_speaking && self.last_tick.elapsed() >= Duration::from_millis(45) {
            self.visible_chars += 1;
            self.last_tick = Instant::now();
            self.last_speech_time = Instant::now();
        }

        // Repaint actively while speaking, or poll at 10 FPS when idle
        if is_speaking {
            ctx.request_repaint_after(Duration::from_millis(16));
        } else {
            ctx.request_repaint_after(Duration::from_millis(100));
        }

        // Current spoken character for lip-sync
        let current_char = self
            .full_text
            .chars()
            .nth(self.visible_chars.saturating_sub(1))
            .map(|c| c.to_ascii_uppercase());

        // Phoneme-based mouth shaping:
        let (mouth_open, mouth_h, mouth_w) = if is_speaking && self.visible_chars % 2 == 1 {
            match current_char {
                Some('A') | Some('E') | Some('I') => (true, 24.0, 48.0),
                Some('O') | Some('U') | Some('W') | Some('Q') => (true, 20.0, 24.0),
                Some(' ') => (false, 4.0, 40.0),
                _ => (true, 14.0, 44.0),
            }
        } else {
            (false, 4.0, 40.0)
        };

        // Ghost mode: only dim after 12s of inactivity, keep text readable (min 110 alpha)
        let idle_secs = self.last_speech_time.elapsed().as_secs_f32();
        let alpha = if is_speaking || idle_secs < 12.0 {
            235u8
        } else {
            let fade = ((idle_secs - 12.0) * 30.0).min(125.0) as u8;
            235u8.saturating_sub(fade).max(110)
        };

        let panel_frame = egui::Frame::none()
            .fill(egui::Color32::from_rgba_unmultiplied(8, 12, 20, alpha))
            .stroke(egui::Stroke::new(2.0_f32, egui::Color32::from_rgba_unmultiplied(80, 210, 255, alpha)))
            .rounding(6.0)
            .inner_margin(12.0);

        egui::CentralPanel::default().frame(panel_frame).show(ctx, |ui| {
            // Drag anywhere to reposition beside your QEMU window
            if ui.interact(ui.max_rect(), ui.id(), egui::Sense::drag()).dragged() {
                ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
            }

            ui.horizontal(|ui| {
                // --- 1. RING-0 STYLE VECTOR TALKING FACE ---
                let (rect, _) = ui.allocate_exact_size(egui::vec2(120.0, 120.0), egui::Sense::hover());
                let painter = ui.painter_at(rect);
                let c = rect.center();
                let cyan = egui::Color32::from_rgba_unmultiplied(80, 220, 255, alpha);
                let mouth_color = if mouth_open {
                    egui::Color32::from_rgba_unmultiplied(255, 85, 85, alpha) // Red on talk
                } else {
                    cyan
                };

                // Head box
                painter.rect_stroke(rect.shrink(6.0), 2.0, egui::Stroke::new(3.0_f32, cyan));

                // Cyan eyes (with subtle blink every 4s)
                let time_secs = ctx.input(|i| i.time);
                let is_blinking = (time_secs % 4.0) < 0.14;
                let eye_h = if is_blinking { 3.0 } else { 16.0 };

                painter.rect_filled(
                    egui::Rect::from_center_size(c + egui::vec2(-22.0, -20.0), egui::vec2(16.0, eye_h)),
                    0.0,
                    cyan,
                );
                painter.rect_filled(
                    egui::Rect::from_center_size(c + egui::vec2(22.0, -20.0), egui::vec2(16.0, eye_h)),
                    0.0,
                    cyan,
                );

                // Animated mouth
                painter.rect_filled(
                    egui::Rect::from_center_size(c + egui::vec2(0.0, 26.0), egui::vec2(mouth_w, mouth_h)),
                    0.0,
                    mouth_color,
                );

                ui.add_space(12.0);

                // --- 2. SUBTITLE BOX ---
                ui.vertical(|ui| {
                    ui.label(
                        egui::RichText::new("TEMPLERUST CORTEX")
                            .monospace()
                            .strong()
                            .color(egui::Color32::YELLOW),
                    );
                    ui.separator();

                    let shown: String = self.full_text.chars().take(self.visible_chars).collect();
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(shown)
                                .monospace()
                                .size(15.0)
                                .color(egui::Color32::WHITE),
                        )
                        .wrap(),
                    );
                });
            });
        });
    }
}
