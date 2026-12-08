//! Full-screen layout regressions: demos must not draw inside the old 640x480
//! / 832px right-pane geometry.

use std::fs;
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

#[test]
fn afteregypt_scales_to_full_canvas() {
    let src = fs::read_to_string(repo_root().join("src/afteregypt.rs")).unwrap();
    for forbidden in [
        "639",
        "629",
        "640 - px",
        "720 - py",
        "320 + i",
        "y < 680",
        "min(639)",
    ] {
        assert!(
            !src.contains(forbidden),
            "afteregypt still contains legacy bound {:?}",
            forbidden
        );
    }
    for required in [
        "let w = console::canvas_width() as isize;",
        "let bottom = console::canvas_bottom_px() as isize;",
        "line(0, y, w - 1, y,",
        "while y < bottom",
        "let cx = w / 2;",
    ] {
        assert!(
            src.contains(required),
            "afteregypt is missing full-canvas expression {:?}",
            required
        );
    }
}

#[test]
fn doodle_scales_to_full_canvas() {
    let src = fs::read_to_string(repo_root().join("src/doodle.rs")).unwrap();
    for forbidden in ["x < 630", "y < 700", "320 +", "640 -", "720 -", "< 628", "< 704"] {
        assert!(
            !src.contains(forbidden),
            "doodle still contains legacy bound {:?}",
            forbidden
        );
    }
    for required in [
        "let w = console::canvas_width() as isize;",
        "let bottom = console::canvas_bottom_px() as isize;",
        "while x < w - 10",
        "while y < bottom - 10",
        "let cx = w / 2;",
        "let cy = bottom / 2;",
    ] {
        assert!(
            src.contains(required),
            "doodle is missing full-canvas expression {:?}",
            required
        );
    }
}

#[test]
fn afteregypt_repaints_only_on_mutation() {
    let src = fs::read_to_string(repo_root().join("src/afteregypt.rs")).unwrap();
    assert!(src.contains("let mut dirty = true;"));
    assert!(src.contains("if dirty {\n            draw_desert(px, py, t);"));
    assert!(!src.contains("while llama::rdtsc().wrapping_sub(t0) < 30_000_000 {}"));
}

#[test]
fn shell_draw_clamps_to_full_canvas() {
    let src = fs::read_to_string(repo_root().join("src/shell.rs")).unwrap();
    assert!(!src.contains(".clamp(8, 824)"), "draw still clipped to the old pane");
    assert!(!src.contains(".clamp(8, 800)"), "draw text still clipped to the old pane");
    let gr = fs::read_to_string(repo_root().join("src/gr/mod.rs")).unwrap();
    assert!(gr.contains("width:1280,width_internal:1280"), "CDC still clips at 832");
    for required in [
        "crate::console::canvas_width().saturating_sub(8) as isize",
        ".clamp(1, 1240)",
        ".clamp(1, 670)",
        "crate::console::canvas_width().saturating_sub(24)",
        "crate::console::canvas_bottom_px().saturating_sub(20)",
    ] {
        assert!(src.contains(required), "shell.rs missing full-canvas clamp {:?}", required);
    }
}

#[test]
fn fly_reaches_full_canvas_width() {
    let src = fs::read_to_string(repo_root().join("src/fly.rs")).unwrap();
    assert!(src.contains("const X_MAX: i32 = 1272;"), "fly still clipped at the old 820 pane");
    assert!(!src.contains("const X_MAX: i32 = 820;"), "stale 820 fly bound");
}

#[test]
fn dock_repaints_only_when_a_field_changes() {
    let console = fs::read_to_string(repo_root().join("src/console.rs")).unwrap();
    for required in [
        "DOCK_INIT",
        "LAST_CLOCK",
        "LAST_LABEL",
        "LAST_ORACLE",
        "LAST_TOGGLE",
        "clear_dock_span",
        "if unsafe { !DOCK_INIT }",
        "if unsafe { LAST_CLOCK } != clock_buf",
        "if unsafe { LAST_LABEL } != label_buf",
        "if unsafe { LAST_ORACLE_N } != on",
        "if unsafe { LAST_TOGGLE } != toggle",
        "LAST_BODY",
        "crate::fly::interoception()",
        "E0000 F000 N000",
    ] {
        assert!(console.contains(required), "console.rs missing dock field-diff {:?}", required);
    }
}

#[test]
fn heartbeat_is_gone_from_the_frame_loop() {
    let shell = fs::read_to_string(repo_root().join("src/shell.rs")).unwrap();
    assert!(!shell.contains("[HEARTBEAT]"), "heartbeat spam is back in the frame loop");
}

#[test]
fn reply_banners_clear_full_footprint_and_block_overprint() {
    // A wrapped reply runs far below the old fixed 240px clear, so rows of
    // the previous reply survived into the next banner. The footprint is
    // now tracked, and free-form draw-text ops cannot land in it.
    let console = fs::read_to_string(repo_root().join("src/console.rs")).unwrap();
    for required in [
        "static mut BANNER_BOTTOM: usize = TEXT_BAND_Y1;",
        "pub fn note_banner(bottom: usize)",
        "for y in TEXT_BAND_Y0..bottom",
        "pub fn text_blocked_by_banner(y: usize)",
        "fn banner_blocks_text(y: usize, bottom: usize, active: bool) -> bool",
    ] {
        assert!(console.contains(required), "console.rs missing banner tracking {:?}",
            required);
    }
    let shell = fs::read_to_string(repo_root().join("src/shell.rs")).unwrap();
    assert!(shell.contains("note_banner(row_y)"), "say handler must record its footprint");
    assert!(shell.contains("text_blocked_by_banner(y)"), "draw text must respect the banner zone");
    assert!(shell.contains("[DRAW] text rejected (band)"), "band-rejected draw text must be logged");
    assert!(shell.contains("y < crate::console::BODY_BAND_Y0"), "draw text must be confined to the body band");
    assert!(shell.contains("row_y + 16 <= crate::console::TEXT_BAND_Y1"),
        "say rows must be confined to the text band");
    assert!(shell.contains("BODY_BAND_Y0 as i32 + half"),
        "draw fractal must clamp its centre into the body band");
    let llm = fs::read_to_string(repo_root().join("src/llm.rs")).unwrap();
    assert!(llm.contains("note_banner(row_y)"), "llm banner must record its footprint");
    assert!(llm.contains("TEXT_BAND_Y1"), "llm banner must stay in the text band");
    let tiny = fs::read_to_string(repo_root().join("src/tinyllm.rs")).unwrap();
    assert!(tiny.contains("note_banner("), "think banner must record its footprint");
    assert!(tiny.contains("TEXT_BAND_Y1"), "think banner must stay in the text band");
    // The predicate itself: above the footprint is blocked, at/below is free,
    // and nothing is blocked without an active banner.
    assert!(console.contains("active && y < bottom"), "banner zone predicate missing");
}

#[test]
fn layout_bands_never_intersect() {
    let console = fs::read_to_string(repo_root().join("src/console.rs")).unwrap();
    let band = |name: &str| -> usize {
        let needle = format!("pub const {}: usize = ", name);
        let at = console.find(&needle).unwrap_or_else(|| panic!("{} missing", name)) + needle.len();
        console[at..].split(';').next().unwrap().trim().parse().unwrap()
    };
    let (h0, h1) = (band("HEAD_BAND_Y0"), band("HEAD_BAND_Y1"));
    let (t0, t1) = (band("TEXT_BAND_Y0"), band("TEXT_BAND_Y1"));
    let (b0, b1) = (band("BODY_BAND_Y0"), band("BODY_BAND_Y1"));
    assert_eq!((h0, h1), (8, 136));
    assert_eq!((t0, t1), (144, 300));
    assert_eq!((b0, b1), (308, 676));
    assert!(h1 <= t0 && t1 <= b0, "bands overlap: head {}..{} text {}..{} body {}..{}",
        h0, h1, t0, t1, b0, b1);
    // Babel panels inside the body band: disjoint with 8px gutters.
    let (l0, l1) = (band("BODY_L_X0"), band("BODY_L_X1"));
    let (c0, c1) = (band("BODY_C_X0"), band("BODY_C_X1"));
    let (r0, r1) = (band("BODY_R_X0"), band("BODY_R_X1"));
    assert_eq!((l0, l1), (8, 424));
    assert_eq!((c0, c1), (432, 840));
    assert_eq!((r0, r1), (848, 1272));
    assert!(l1 <= c0 && c1 <= r0, "panels overlap: L {}..{} C {}..{} R {}..{}",
        l0, l1, c0, c1, r0, r1);
    assert!(c0 - l1 >= 8 && r0 - c1 >= 8, "gutters must be at least 8px");
}

#[test]
fn drawer_close_clears_the_border_rows() {
    let console = fs::read_to_string(repo_root().join("src/console.rs")).unwrap();
    let start = console.find("fn clear_bottom_strips()").expect("clear_bottom_strips missing");
    let body = &console[start..start + 600];
    // The canvas border is painted at bottom-2/bottom-1; closing the drawer
    // must clear those rows or a cyan line survives across the desktop.
    assert!(body.contains(".saturating_sub(2)"), "clear_bottom_strips does not clear the border rows");
}
