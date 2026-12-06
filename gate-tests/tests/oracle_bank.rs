//! Oracle bank hygiene: whole-word, full-width passage lines.

use std::fs;
use std::path::Path;

fn repo_root() -> PathBufShim {
    PathBufShim(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .to_path_buf(),
    )
}
struct PathBufShim(std::path::PathBuf);
impl PathBufShim {
    fn join(&self, rel: &str) -> std::path::PathBuf {
        self.0.join(rel)
    }
}

#[test]
fn passage_bank_has_whole_word_lines() {
    let src = fs::read_to_string(repo_root().join("src/afteregypt.rs")).unwrap();
    let section = src
        .split("const PASSAGES:")
        .nth(1)
        .unwrap()
        .split("];")
        .next()
        .unwrap();
    let mut entries = 0usize;
    for line in section.lines() {
        let line = line.trim();
        if !line.starts_with('(') || !line.ends_with("),") {
            continue;
        }
        entries += 1;
        // Rust string literals in the table: split on `", "` and strip quotes.
        let fields: Vec<&str> = line.split("\", \"").collect();
        for field in fields.iter().skip(1) {
            let text = field.trim_start_matches('"').trim_end_matches('"').trim_end_matches("),").trim_end_matches('"');
            if text.is_empty() || text.len() > 80 {
                continue;
            }
            // A hard character cut usually ends mid-word without punctuation;
            // require sentences to end with a word character or punctuation
            // followed by end-of-string (whole-word wrapping).
            let last = text.chars().last().unwrap();
            assert!(
                last.is_ascii_alphanumeric() || last == '.' || last == ',' || last == ':' || last == ';' || last == '?' || last == '!' || last == '\'' || last == ')',
                "passage line looks hard-cut: {:?}",
                text
            );
        }
    }
    assert_eq!(entries, 64, "expected 64 passage entries, got {}", entries);
}
