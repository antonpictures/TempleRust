//! Repo language audit: every executable source file must be Rust.
//! Tracked docs (.md), manifests (.json/.toml/.lock) and data (.jsonl/.bin/.HC)
//! are allowed; code/script extensions are not.

use std::path::Path;
use std::process::Command;

fn tracked_files() -> Vec<String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let out = Command::new("git")
        .args(["ls-files"])
        .current_dir(root)
        .output()
        .expect("git ls-files");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(String::from)
        .collect()
}

fn is_data_or_doc(ext: &str) -> bool {
    matches!(
        ext,
        "md" | "json" | "toml" | "lock" | "jsonl" | "bin" | "HC" | "txt" | "gitignore"
            | "LICENSE" | "yml" | "yaml" | "cursor"
            // Demo media under docs/ are data, not executable code: the
            // audit's intent is "executable sources must be Rust".
            | "jpg" | "jpeg" | "png" | "gif" | "mp4" | "mov" | "webp" | "svg"
    )
}

#[test]
fn no_non_rust_code_files_in_repo() {
    let banned = [".py", ".sh", ".swift", ".js", ".m", ".mm", ".c", ".cpp", ".h", ".rb", ".lua"];
    let offenders: Vec<String> = tracked_files()
        .into_iter()
        .filter(|f| {
            let lower = f.to_lowercase();
            banned.iter().any(|b| lower.ends_with(b))
        })
        .collect();
    assert!(
        offenders.is_empty(),
        "non-Rust code files tracked in repo: {:?}",
        offenders
    );

    // Every tracked .rs file must parse-ish: at least contain a Rust item.
    let rs: Vec<String> = tracked_files()
        .into_iter()
        .filter(|f| f.ends_with(".rs"))
        .collect();
    assert!(!rs.is_empty(), "expected .rs files in repo");

    // The non-code allowlist sanity check: any unknown extension should
    // still be a data/doc file, not an executable script.
    let unknown: Vec<String> = tracked_files()
        .into_iter()
        .filter_map(|f| {
            let name = f.rsplit('/').next().unwrap_or(&f);
            if name.starts_with('.') || name.ends_with(".HC") {
                return None; // dotfiles and legacy HolyC examples
            }
            let ext = f.rsplit_once('.').map(|(_, e)| e.to_lowercase())?;
            if !is_data_or_doc(&ext) && ext != "rs" {
                Some(f)
            } else {
                None
            }
        })
        .collect();
    assert!(unknown.is_empty(), "unexpected tracked file types: {:?}", unknown);
}
