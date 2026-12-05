//! Web search summary — pure Rust port of tools/web_search.py.
//! Uses the free DuckDuckGo HTML endpoint via `curl` (no Python, no API key).
//!
//! Usage: web_search "query" [--json]

use std::process::Command;

#[derive(Clone, Debug, PartialEq)]
struct Result_ {
    title: String,
    body: String,
    url: String,
}

fn unescape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        o.push_str(&rest[..i]);
        rest = &rest[i..];
        if let Some(end) = rest.find(';') {
            let ent = &rest[1..end];
            let c = match ent {
                "amp" => Some('&'), "lt" => Some('<'), "gt" => Some('>'),
                "quot" => Some('"'), "#39" | "apos" => Some('\''),
                "nbsp" => Some(' '), _ => None,
            };
            if let Some(c) = c { o.push(c); }
            else { o.push('&'); o.push_str(ent); o.push(';'); }
            rest = &rest[end + 1..];
        } else {
            o.push('&');
            rest = &rest[1..];
        }
    }
    o.push_str(rest);
    strip_tags(&o).trim().to_string()
}

fn strip_tags(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    let mut inside = false;
    for c in s.chars() {
        if c == '<' { inside = true; continue; }
        if c == '>' { inside = false; continue; }
        if !inside { o.push(c); }
    }
    o.replace('\n', " ").split_whitespace().collect::<Vec<_>>().join(" ")
}

fn attr_after<'a>(s: &'a str, from: usize, key: &str) -> Option<(usize, String)> {
    let rel = s.get(from..)?;
    let i = rel.find(key)?;
    let rest = &rel[i + key.len()..];
    let q = rest.chars().next()?;
    if q != '"' && q != '\'' { return None; }
    let end = rest[1..].find(q)?;
    let val = rest[1..1 + end].to_string();
    Some((from + i + key.len() + end + 2, val))
}

fn between_tags(s: &str) -> String {
    if let Some(end) = s.find('<') { s[..end].to_string() } else { s.to_string() }
}

/// Parse DuckDuckGo HTML result blocks (up to max_results).
fn parse_results(html: &str, max_results: usize) -> Vec<Result_> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while out.len() < max_results {
        let Some(idx) = html[pos..].find("class=\"result__a\"") else { break; };
        let anchor = pos + idx;
        let Some((after_attr, href)) = attr_after(html, anchor, "href=") else {
            pos = anchor + 17;
            continue;
        };
        let Some(close) = html[after_attr..].find('>') else { break; };
        let text_start = after_attr + close + 1;
        let Some(end_a) = html[text_start..].find("</a>") else { break; };
        let title = unescape(&between_tags(&html[text_start..text_start + end_a]));

        let mut body = String::new();
        if let Some(snip) = html[text_start + end_a..].find("class=\"result__snippet\"") {
            let snip = text_start + end_a + snip;
            if let Some((after_snip, _)) = attr_after(html, snip, "class=") {
                if let Some(gt) = html[after_snip..].find('>') {
                    let bstart = after_snip + gt + 1;
                    if let Some(bend) = html[bstart..].find("</a>") {
                        body = unescape(&between_tags(&html[bstart..bstart + bend]));
                    }
                }
            }
        }
        out.push(Result_ { title, body, url: unescape(&href) });
        pos = text_start + end_a + 4;
    }
    out
}

fn search(query: &str, max_results: usize) -> Result<Vec<Result_>, String> {
    let url = format!("https://html.duckduckgo.com/html/?q={}", query.replace(' ', "+"));
    let out = Command::new("curl")
        .args(["-sSL", "--max-time", "15", "-A", "Mozilla/5.0", &url])
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!("curl exit {}", out.status));
    }
    let html = String::from_utf8_lossy(&out.stdout);
    Ok(parse_results(&html, max_results))
}

fn json_results(results: &[Result_]) -> String {
    let items: Vec<String> = results.iter().map(|r| {
        format!("{{\"title\": {}, \"body\": {}, \"url\": {}}}",
                json_quote(&r.title), json_quote(&r.body), json_quote(&r.url))
    }).collect();
    format!("[{}]", items.join(", "))
}

fn json_quote(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if c < ' ' => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn summarize(_query: &str, results: &[Result_]) -> String {
    if results.is_empty() { return format!("Search failed: no results"); }
    results.iter().map(|r| format!("{}: {}", r.title, r.body)).collect::<Vec<_>>().join(" | ")
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        println!("Usage: web_search <query> [--json]");
        std::process::exit(1);
    }
    let joined = args.join(" ");
    let as_json = joined.contains("--json");
    let query = joined.replace("--json", "").trim().to_string();
    match search(&query, 3) {
        Ok(results) => {
            if as_json { println!("{}", json_results(&results)); }
            else { println!("{}", summarize(&query, &results)); }
        }
        Err(e) => {
            if as_json { println!("[{{\"error\": {}}}]", json_quote(&e)); }
            else { println!("Search failed: {}", e); }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ddg_html() {
        let html = "<div class=\"result\">\
            <a rel=\"nofollow\" class=\"result__a\" href=\"//duckduckgo.com/l/?uddg=https%3A%2F%2Fexample.com\">Example &amp; Co</a>\
            <a class=\"result__snippet\">A &quot;snippet&quot; here</a></div>";
        let r = parse_results(html, 3);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].title, "Example & Co");
        assert_eq!(r[0].body, "A \"snippet\" here");
        assert!(r[0].url.contains("example.com"));
    }

    #[test]
    fn json_shape_and_summary() {
        let r = vec![Result_ { title: "T".into(), body: "B".into(), url: "U".into() }];
        assert_eq!(json_results(&r), "[{\"title\": \"T\", \"body\": \"B\", \"url\": \"U\"}]");
        assert_eq!(summarize("q", &r), "T: B");
        assert_eq!(summarize("q", &[]), "Search failed: no results");
        assert_eq!(unescape("a &amp; b"), "a & b");
    }
}
