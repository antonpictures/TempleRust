//! fly_tools: directory-backed, on-demand tool registry for the cortex.
//!
//! Instead of stuffing every tool schema into the prompt, the model gets three
//! verbs: `list_tools`, `read_tool <name>`, `run_tool <name> [args]`. Tool docs
//! live as read-only markdown files under `fly_tools/tools/` (strict front
//! matter + body). Dispatch is keyed by an explicit Rust allowlist on `name` --
//! the `command:` field in a doc is informational and is NEVER executed.
//!
//! Host-side only, pure std. No shell, no python, no FUSE.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub const MAX_NAME: usize = 32;
pub const MAX_DOC_BYTES: usize = 16 * 1024;
pub const MAX_READ_BYTES: usize = 8 * 1024;
pub const MAX_RUN_BYTES: usize = 4 * 1024;
pub const MAX_CALLS_PER_TURN: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolKind {
    Host,
    Com1,
}

#[derive(Debug, Clone)]
pub struct ToolDoc {
    pub name: String,
    pub kind: ToolKind,
    pub summary: String,
    pub args: String,
    pub command: String,
    pub body: String,
}

pub struct ToolRegistry {
    root: PathBuf,
    cache: HashMap<PathBuf, (SystemTime, ToolDoc)>,
    pub log: Vec<String>,
    pub calls_this_turn: usize,
}

impl ToolRegistry {
    pub fn new(root: &Path) -> Self {
        ToolRegistry {
            root: root.to_path_buf(),
            cache: HashMap::new(),
            log: Vec::new(),
            calls_this_turn: 0,
        }
    }

    pub fn begin_turn(&mut self) {
        self.calls_this_turn = 0;
        self.log.clear();
    }

    pub fn drain_log(&mut self) -> Vec<String> {
        self.log.drain(..).collect()
    }

    /// Validate a tool name: lowercase, digits, underscore, 1..=32 chars.
    pub fn valid_name(name: &str) -> bool {
        !name.is_empty()
            && name.len() <= MAX_NAME
            && name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
    }

    /// Resolve `name` to a doc path strictly inside the tools root.
    fn resolve(&self, name: &str) -> Result<PathBuf, String> {
        if !Self::valid_name(name) {
            return Err(format!("invalid tool name: {:?}", name));
        }
        let tools_dir = self.root.join("tools");
        let root_canon = tools_dir
            .canonicalize()
            .map_err(|_| "fly_tools/tools directory missing".to_string())?;
        let candidate = tools_dir.join(format!("{}.md", name));
        let canon = candidate
            .canonicalize()
            .map_err(|_| format!("unknown tool: {}", name))?;
        if !canon.starts_with(&root_canon) {
            return Err(format!("tool path escapes root: {}", name));
        }
        Ok(canon)
    }

    fn load(&mut self, name: &str) -> Result<ToolDoc, String> {
        let path = self.resolve(name)?;
        let meta = fs::metadata(&path).map_err(|e| e.to_string())?;
        if meta.len() as usize > MAX_DOC_BYTES {
            return Err(format!("tool doc too large: {} bytes", meta.len()));
        }
        let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        if let Some((cached_mtime, doc)) = self.cache.get(&path) {
            if *cached_mtime == mtime {
                return Ok(doc.clone());
            }
        }
        let text = fs::read_to_string(&path).map_err(|e| e.to_string())?;
        let doc = parse_tool_doc(&text, name)?;
        self.cache.insert(path, (mtime, doc.clone()));
        Ok(doc)
    }

    /// `list_tools`: compact index, no bodies.
    pub fn list(&mut self) -> String {
        let tools_dir = self.root.join("tools");
        let mut out: Vec<(String, String)> = Vec::new();
        if let Ok(entries) = fs::read_dir(&tools_dir) {
            for e in entries.flatten() {
                let p = e.path();
                if p.extension().and_then(|x| x.to_str()) != Some("md") {
                    continue;
                }
                let Some(name) = p.file_stem().and_then(|x| x.to_str()) else { continue };
                if !Self::valid_name(name) {
                    continue;
                }
                if let Ok(doc) = self.load(name) {
                    out.push((doc.name, doc.summary));
                }
            }
        }
        out.sort();
        self.log.push(format!("[TOOLS] list n={}", out.len()));
        out.iter()
            .map(|(n, s)| format!("{} - {}", n, s))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// `read_tool <name>`: one doc body, capped.
    pub fn read(&mut self, name: &str) -> Result<String, String> {
        let doc = self.load(name)?;
        let text = format!(
            "TOOL {}\nkind: {}\nargs: {}\n\n{}",
            doc.name,
            match doc.kind {
                ToolKind::Host => "host",
                ToolKind::Com1 => "com1",
            },
            doc.args,
            doc.body
        );
        let capped = cap_text(&text, MAX_READ_BYTES);
        self.log.push(format!("[TOOLS] read name={} bytes={}", doc.name, capped.len()));
        Ok(capped)
    }

    /// `run_tool <name> [args]`: dispatch by allowlist. `host` handles host
    /// tools, `com1` sends a whitelisted shell command to Ring 0.
    pub fn run(
        &mut self,
        name: &str,
        args: &str,
        host: &mut dyn FnMut(&str, &str) -> Result<String, String>,
        com1: &mut dyn FnMut(&str) -> Result<String, String>,
    ) -> Result<String, String> {
        if self.calls_this_turn >= MAX_CALLS_PER_TURN {
            return Err("tool call budget exhausted for this turn".to_string());
        }
        let doc = self.load(name)?;
        let out = match doc.kind {
            ToolKind::Host => host(&doc.name, args)?,
            ToolKind::Com1 => {
                let cmd = build_com1_command(&doc.name, args)?;
                com1(&cmd)?
            }
        };
        let capped = cap_text(&out, MAX_RUN_BYTES);
        self.calls_this_turn += 1;
        self.log.push(format!(
            "[TOOLS] run name={} args_bytes={} out_bytes={}",
            doc.name,
            args.len(),
            capped.len()
        ));
        Ok(capped)
    }
}

/// Strict allowlist for model-reachable COM1 tools. Docs cannot widen this.
pub fn build_com1_command(name: &str, args: &str) -> Result<String, String> {
    let a = args.trim();
    match name {
        "fly_status" => {
            if !a.is_empty() {
                return Err("fly_status takes no arguments".to_string());
            }
            Ok("fly status".to_string())
        }
        "fly_sense" => {
            if !a.is_empty() {
                return Err("fly_sense takes no arguments".to_string());
            }
            Ok("fly sense".to_string())
        }
        "draw" => {
            if a.is_empty() || a.len() > 100 || a.contains('\n') || a.contains('\r') {
                return Err("draw needs a short single-line argument".to_string());
            }
            let cmd = format!("draw {}", a);
            let allowed = ["draw clear", "draw line ", "draw circle ", "draw rect ",
                           "draw fill ", "draw pixel ", "draw text "];
            if !allowed.iter().any(|p| cmd.starts_with(p)) {
                return Err("draw subcommand not allowed".to_string());
            }
            Ok(cmd)
        }
        _ => Err(format!("tool not allowed for run_tool: {}", name)),
    }
}

fn cap_text(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n...[truncated]", &s[..end])
}

/// Parse `---\nkey: value\n---\nbody` into a ToolDoc.
pub fn parse_tool_doc(text: &str, fallback_name: &str) -> Result<ToolDoc, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.lines();
    let first = lines.next().unwrap_or("");
    if first.trim() != "---" {
        return Err("missing front matter".to_string());
    }
    let mut meta: HashMap<String, String> = HashMap::new();
    let mut closed = false;
    for line in lines.by_ref() {
        if line.trim() == "---" {
            closed = true;
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            meta.insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    if !closed {
        return Err("unterminated front matter".to_string());
    }
    let body: String = lines.collect::<Vec<_>>().join("\n").trim().to_string();
    let name = meta.get("name").cloned().unwrap_or_else(|| fallback_name.to_string());
    if !ToolRegistry::valid_name(&name) {
        return Err(format!("invalid tool name in front matter: {:?}", name));
    }
    let kind = match meta.get("kind").map(|s| s.as_str()).unwrap_or("host") {
        "host" => ToolKind::Host,
        "com1" => ToolKind::Com1,
        other => return Err(format!("unknown tool kind: {}", other)),
    };
    Ok(ToolDoc {
        name,
        kind,
        summary: meta.get("summary").cloned().unwrap_or_default(),
        args: meta.get("args").cloned().unwrap_or_else(|| "none".to_string()),
        command: meta.get("command").cloned().unwrap_or_default(),
        body,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(name: &str, kind: &str, body: &str) -> String {
        format!(
            "---\nname: {}\nkind: {}\nsummary: test tool\nargs: none\ncommand: fly status\n---\n{}",
            name, kind, body
        )
    }

    fn temp_root(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "fly-tools-test-{}-{}",
            tag,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(p.join("tools")).unwrap();
        p
    }

    #[test]
    fn parses_front_matter() {
        let d = parse_tool_doc(&doc("fly_status", "com1", "Return fly status."), "x").unwrap();
        assert_eq!(d.name, "fly_status");
        assert_eq!(d.kind, ToolKind::Com1);
        assert_eq!(d.summary, "test tool");
        assert!(d.body.contains("Return fly status."));
    }

    #[test]
    fn rejects_bad_docs() {
        assert!(parse_tool_doc("no front matter", "x").is_err());
        assert!(parse_tool_doc("---\nname: x\n", "x").is_err());
        assert!(parse_tool_doc(&doc("Bad Name", "host", ""), "x").is_err());
        assert!(parse_tool_doc(&doc("ok", "shell", ""), "x").is_err());
    }

    #[test]
    fn name_validation_and_traversal() {
        assert!(ToolRegistry::valid_name("fly_status"));
        assert!(!ToolRegistry::valid_name("../etc/passwd"));
        assert!(!ToolRegistry::valid_name("Fly"));
        assert!(!ToolRegistry::valid_name("a/b"));
        assert!(!ToolRegistry::valid_name(""));
        assert!(!ToolRegistry::valid_name(&"a".repeat(33)));
    }

    #[test]
    fn resolve_blocks_escape() {
        let root = temp_root("escape");
        fs::write(root.join("tools/fly_status.md"), doc("fly_status", "com1", "")).unwrap();
        let reg = ToolRegistry::new(&root);
        assert!(reg.resolve("fly_status").is_ok());
        assert!(reg.resolve("../fly_status").is_err());
        assert!(reg.resolve("nonexistent").is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn run_allowlist() {
        assert_eq!(build_com1_command("fly_status", "").unwrap(), "fly status");
        assert_eq!(build_com1_command("fly_sense", "").unwrap(), "fly sense");
        assert_eq!(build_com1_command("draw", "circle 400 350 30 10").unwrap(), "draw circle 400 350 30 10");
        assert!(build_com1_command("draw", "patch frame x").is_err());
        assert!(build_com1_command("fly_status", "extra").is_err());
        assert!(build_com1_command("save", "x y").is_err());
        assert!(build_com1_command("evolve", "2").is_err());
        assert!(build_com1_command("mirror", "").is_err());
        assert!(build_com1_command("draw", "line 1 2 3 4\nfly off").is_err());
    }

    #[test]
    fn run_dispatches_and_caps() {
        let root = temp_root("run");
        fs::write(root.join("tools/fly_status.md"), doc("fly_status", "com1", "")).unwrap();
        fs::write(root.join("tools/web_search.md"), doc("web_search", "host", "")).unwrap();
        let mut reg = ToolRegistry::new(&root);
        let mut host = |name: &str, _args: &str| Ok(format!("host:{}", name));
        let mut com1 = |cmd: &str| {
            assert_eq!(cmd, "fly status");
            Ok("x".repeat(MAX_RUN_BYTES * 2))
        };
        let out = reg.run("fly_status", "", &mut host, &mut com1).unwrap();
        assert!(out.len() <= MAX_RUN_BYTES + 32);
        assert!(out.ends_with("[truncated]"));
        let out = reg.run("web_search", "q", &mut host, &mut com1).unwrap();
        assert_eq!(out, "host:web_search");
        reg.calls_this_turn = MAX_CALLS_PER_TURN;
        assert!(reg.run("fly_status", "", &mut host, &mut com1).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn list_and_read() {
        let root = temp_root("list");
        fs::write(root.join("tools/fly_status.md"), doc("fly_status", "com1", "status body")).unwrap();
        fs::write(root.join("tools/bad.md"), "not a tool").unwrap();
        let mut reg = ToolRegistry::new(&root);
        let l = reg.list();
        assert!(l.contains("fly_status"));
        assert!(!l.contains("status body"));
        let r = reg.read("fly_status").unwrap();
        assert!(r.contains("status body"));
        assert!(reg.read("missing").is_err());
        let _ = fs::remove_dir_all(&root);
    }
}
