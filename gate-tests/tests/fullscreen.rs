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
