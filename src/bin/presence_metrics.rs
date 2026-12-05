//! Turn a marked daemon log into a lab result — pure Rust port of
//! tools/presence_metrics.py. Read-only: never mutates the source log.
//!
//! Usage: presence_metrics <log> | presence_metrics --selftest

use std::collections::HashMap;

fn py_round(x: f64, digits: i32) -> f64 {
    let f = 10f64.powi(digits);
    let s = x * f;
    let fl = s.floor();
    let d = s - fl;
    let r = if d > 0.5 { fl + 1.0 } else if d < 0.5 { fl } else if (fl as i64) % 2 == 0 { fl } else { fl + 1.0 };
    r / f
}

fn fmt_f(v: f64) -> String {
    if v.fract() == 0.0 { format!("{:.1}", v) } else { format!("{}", v) }
}

fn quote(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            _ => o.push(c),
        }
    }
    o.push('"');
    o
}

#[derive(Clone, Debug)]
struct Row {
    trial: String,
    frames: i64,
    span_s: f64,
    frames_per_min: f64,
    labels: Vec<(String, i64)>,
    no_face: i64,
    lock_fraction: f64,
    d1_min: i64,
    d1_med: i64,
    d1_p95: i64,
    d1_max: i64,
    censored: i64,
    acquire: Option<i64>,
    longest_run: i64,
    absence: i64,
}

impl Row {
    fn json(&self, ind: usize) -> String {
        let p = " ".repeat(ind + 2);
        let end = " ".repeat(ind);
        let labels: Vec<String> = self.labels.iter()
            .map(|(k, v)| format!("{}{}: {}", " ".repeat(ind + 4), quote(k), v))
            .collect();
        let labels_json = if labels.is_empty() { "{}".into() } else {
            format!("{{\n{}\n{}}}", labels.join(",\n"), p)
        };
        let fields = vec![
            format!("{}\"trial\": {}", p, quote(&self.trial)),
            format!("{}\"frames\": {}", p, self.frames),
            format!("{}\"span_s\": {}", p, fmt_f(self.span_s)),
            format!("{}\"frames_per_min\": {}", p, fmt_f(self.frames_per_min)),
            format!("{}\"labels\": {}", p, labels_json),
            format!("{}\"no_face\": {}", p, self.no_face),
            format!("{}\"lock_fraction\": {}", p, fmt_f(self.lock_fraction)),
            format!("{}\"d1_min\": {}", p, self.d1_min),
            format!("{}\"d1_med\": {}", p, self.d1_med),
            format!("{}\"d1_p95\": {}", p, self.d1_p95),
            format!("{}\"d1_max\": {}", p, self.d1_max),
            format!("{}\"censored_hold_band\": {}", p, self.censored),
            format!("{}\"acquire_frames\": {}", p, self.acquire.map(|v| v.to_string()).unwrap_or_else(|| "null".into())),
            format!("{}\"longest_locked_run\": {}", p, self.longest_run),
            format!("{}\"absence_announcements\": {}", p, self.absence),
        ];
        format!("{{\n{}\n{}}}", fields.join(",\n"), end)
    }
    fn get(&self, col: &str) -> String {
        match col {
            "trial" => self.trial.clone(),
            "frames" => self.frames.to_string(),
            "frames_per_min" => fmt_f(self.frames_per_min),
            "labels" => format!("{{{}}}", self.labels.iter().map(|(k, v)| format!("'{}': {}", k, v)).collect::<Vec<_>>().join(", ")),
            "lock_fraction" => fmt_f(self.lock_fraction),
            "d1_min" => self.d1_min.to_string(),
            "d1_med" => self.d1_med.to_string(),
            "d1_p95" => self.d1_p95.to_string(),
            "censored_hold_band" => self.censored.to_string(),
            "acquire_frames" => self.acquire.map(|v| v.to_string()).unwrap_or_else(|| "None".into()),
            "longest_locked_run" => self.longest_run.to_string(),
            "absence_announcements" => self.absence.to_string(),
            _ => String::new(),
        }
    }
}

fn find_between<'a>(line: &'a str, prefix: &str) -> Option<&'a str> {
    line.find(prefix).map(|i| &line[i + prefix.len()..])
}

fn label_after(line: &str, key: &str) -> Option<String> {
    let rest = find_between(line, key)?;
    let end = rest.find(|c: char| !(c.is_ascii_uppercase() || c == '_')).unwrap_or(rest.len());
    if end == 0 { None } else { Some(rest[..end].to_string()) }
}

fn hex_after(line: &str, key: &str) -> Option<i64> {
    let rest = find_between(line, key)?;
    let digits: String = rest.chars().take_while(|c| c.is_ascii_hexdigit()).collect();
    if digits.is_empty() { None } else { i64::from_str_radix(&digits, 16).ok() }
}

fn ts_of(line: &str) -> Option<i64> {
    find_between(line, "ts=")?.chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().ok()
}

fn mark_of(line: &str) -> Option<String> {
    let rest = find_between(line, "#MARK")?.trim_start();
    let name: String = rest.chars().take_while(|c| !c.is_whitespace()).collect();
    if name.is_empty() { None } else { Some(name) }
}

fn face_dist(line: &str) -> Option<(String, i64)> {
    let label = label_after(line, "face label=")?;
    let rest = find_between(line, "dist=0x")?;
    let digits: String = rest.chars().take_while(|c| c.is_ascii_hexdigit()).collect();
    if digits.is_empty() { return None; }
    Some((label, i64::from_str_radix(&digits, 16).unwrap_or(0)))
}

fn no_face_label(line: &str) -> Option<String> {
    let label = label_after(line, "face label=")?;
    if line.contains("no_face") { Some(label) } else { None }
}

fn bind_ts(lines: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(lines.len());
    for (i, line) in lines.iter().enumerate() {
        if ts_of(line).is_some() { out.push(line.clone()); continue; }
        let is_record = face_dist(line).is_some() || no_face_label(line).is_some()
            || line.contains("verdict=") || line.contains("voice slot=");
        if is_record {
            let mut found = None;
            for nxt in lines.iter().skip(i + 1).take(3) {
                if let Some(ts) = ts_of(nxt) { found = Some(ts); break; }
            }
            if let Some(ts) = found {
                out.push(format!("{} ts={}", line.trim_end(), ts));
            } else {
                out.push(line.clone());
            }
            continue;
        }
        out.push(line.clone());
    }
    out
}

fn percentile(sorted: &[i64], pct: f64) -> i64 {
    if sorted.is_empty() { return 0; }
    let i = (pct * (sorted.len() - 1) as f64) as usize;
    sorted[i.min(sorted.len() - 1)]
}

fn median(sorted: &[i64]) -> i64 {
    if sorted.is_empty() { return 0; }
    let n = sorted.len();
    if n % 2 == 1 { sorted[n / 2] } else { (sorted[n / 2 - 1] + sorted[n / 2]) / 2 }
}

fn analyse_block(name: &str, lines: &[String]) -> Row {
    let lines = bind_ts(lines);
    let mut dists: Vec<i64> = Vec::new();
    let mut labels: Vec<(String, i64)> = Vec::new();
    let mut bump = |k: &str| {
        if let Some((_, v)) = labels.iter_mut().find(|(x, _)| x == k) { *v += 1; }
        else { labels.push((k.to_string(), 1)); }
    };
    let mut noface = 0i64;
    let mut locked = 0i64;
    let mut censored = 0i64;
    let mut absence = 0i64;
    let mut frames = 0i64;
    let mut first_owner: Option<i64> = None;
    let mut run = 0i64;
    let mut best = 0i64;
    let mut stamps: Vec<i64> = Vec::new();

    for line in &lines {
        if let Some(t) = ts_of(line) { stamps.push(t); }
        let up = line.to_uppercase();
        if up.contains("DON'T SEE YOU") || up.contains("NO_FACE_OWNER_LEFT") || up.contains("I DON.T SEE YOU") {
            absence += 1;
        }
        if let Some(l) = no_face_label(line) {
            bump(&l);
            noface += 1;
        }
        let Some((label, raw)) = face_dist(line) else { continue };
        frames += 1;
        bump(&label);
        dists.push(raw);
        if raw > 2200 && raw <= 2600 { censored += 1; }
        let is_locked = hex_after(line, "lock=0x").map(|v| v & 1 == 1).unwrap_or(false);
        if is_locked {
            locked += 1;
            run += 1;
            best = best.max(run);
        } else {
            run = 0;
        }
        if label == "OWNER" && first_owner.is_none() { first_owner = Some(frames); }
    }

    let span = if stamps.len() >= 2 {
        let lo = *stamps.iter().min().unwrap();
        let hi = *stamps.iter().max().unwrap();
        (hi - lo) as f64 / 1000.0
    } else {
        frames as f64 * 3.0
    };
    let mut sorted = dists.clone();
    sorted.sort_unstable();
    Row {
        trial: name.to_string(),
        frames,
        span_s: py_round(span, 1),
        frames_per_min: if span > 0.0 { py_round(frames as f64 * 60.0 / span, 1) } else { 0.0 },
        labels,
        no_face: noface,
        lock_fraction: if frames > 0 { py_round(locked as f64 / frames as f64, 3) } else { 0.0 },
        d1_min: *sorted.first().unwrap_or(&0),
        d1_med: median(&sorted),
        d1_p95: percentile(&sorted, 0.95),
        d1_max: *sorted.last().unwrap_or(&0),
        censored,
        acquire: first_owner,
        longest_run: best,
        absence,
    }
}

fn analyse(text: &str) -> Vec<Row> {
    let mut blocks: Vec<(String, Vec<String>)> = Vec::new();
    let mut current: Vec<String> = Vec::new();
    let mut name = "PRE".to_string();
    for line in text.lines() {
        if let Some(m) = mark_of(line) {
            if !current.is_empty() { blocks.push((name, std::mem::take(&mut current))); }
            name = m;
        } else {
            current.push(line.to_string());
        }
    }
    if !current.is_empty() { blocks.push((name, current)); }
    blocks.iter().map(|(n, l)| analyse_block(n, l)).collect()
}

const SELFTEST: &str = "
        [STIGMERGY] face label=OWNER slot=0x0 dist=0x00000000000001d2 cell=0x67 lock=0x1 ts=1000
        #MARK T1-start ts=2000
        [STIGMERGY] face label=OWNER slot=0x0 dist=0x0000000000000368 cell=0x67 lock=0x1 ts=3000
        [STIGMERGY] face label=OWNER slot=0x0 dist=0x00000000000009c4 cell=0x68 lock=0x1 ts=6000
        [STIGMERGY] face label=STRANGER slot=0x0 dist=0x0000000000000c37 cell=0x68 lock=0x0
        holy> ts=9000
        [NOVELTY] NO_FACE_OWNER_LEFT -> say I DON'T SEE YOU GEORGE ts=9500
        #MARK T1-end ts=10000
        [STIGMERGY] face label=UNKNOWN no_face ts=11000
        ";

fn selftest() -> i32 {
    let rows = analyse(SELFTEST);
    let t1 = rows.iter().find(|r| r.trial == "T1-start").unwrap();
    let owner = t1.labels.iter().find(|(k, _)| k == "OWNER").map(|(_, v)| *v).unwrap_or(0);
    let stranger = t1.labels.iter().find(|(k, _)| k == "STRANGER").map(|(_, v)| *v).unwrap_or(0);
    let ok = t1.frames == 3 && owner == 2 && stranger == 1
        && t1.longest_run == 2 && t1.acquire == Some(1)
        && t1.censored == 1 && t1.absence == 1;
    let rows_json: Vec<String> = rows.iter().map(|r| format!("    {}", r.json(4))).collect();
    println!("{{\n  \"ok\": {},\n  \"rows\": [\n{}\n  ]\n}}", ok, rows_json.join(",\n"));
    if ok { 0 } else { 1 }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--selftest") {
        std::process::exit(selftest());
    }
    let Some(path) = args.get(1) else {
        eprintln!("usage: presence_metrics.py <log>  (or: --selftest)");
        std::process::exit(2);
    };
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(_) => { eprintln!("missing log: {}", path); std::process::exit(2); }
    };
    let rows = analyse(&text);
    let cols = ["trial", "frames", "frames_per_min", "labels", "lock_fraction",
                "d1_min", "d1_med", "d1_p95", "censored_hold_band",
                "acquire_frames", "longest_locked_run", "absence_announcements"];
    let mut widths: HashMap<&str, usize> = HashMap::new();
    for c in cols { widths.insert(c, c.len()); }
    for r in &rows {
        for c in cols {
            let w = r.get(c).len();
            widths.entry(c).and_modify(|e| *e = (*e).max(w));
        }
    }
    println!("{}", cols.iter().map(|c| format!("{:<width$}", c, width = widths[c])).collect::<Vec<_>>().join("  "));
    for r in &rows {
        println!("{}", cols.iter().map(|c| format!("{:<width$}", r.get(c), width = widths[c])).collect::<Vec<_>>().join("  "));
    }
    let rows_json: Vec<String> = rows.iter().map(|r| format!("    {}", r.json(4))).collect();
    println!("{{\n  \"log\": {},\n  \"trials\": [\n{}\n  ]\n}}", quote(path), rows_json.join(",\n"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selftest_fixture_matches_python() {
        let rows = analyse(SELFTEST);
        let t1 = rows.iter().find(|r| r.trial == "T1-start").unwrap();
        assert_eq!(t1.frames, 3);
        assert_eq!(t1.labels.iter().find(|(k, _)| k == "OWNER").unwrap().1, 2);
        assert_eq!(t1.labels.iter().find(|(k, _)| k == "STRANGER").unwrap().1, 1);
        assert_eq!(t1.longest_run, 2);
        assert_eq!(t1.acquire, Some(1));
        assert_eq!(t1.censored, 1);
        assert_eq!(t1.absence, 1);
    }

    #[test]
    fn parsing_helpers() {
        assert_eq!(face_dist("face label=OWNER dist=0x1d2 lock=0x1"), Some(("OWNER".into(), 466)));
        assert_eq!(ts_of("holy> ts=9000"), Some(9000));
        assert_eq!(mark_of("#MARK T1-start ts=2000"), Some("T1-start".into()));
        assert_eq!(hex_after("lock=0x1", "lock=0x"), Some(1));
        assert_eq!(percentile(&[1, 2, 3, 4], 0.95), 3);
        assert_eq!(median(&[1, 2, 3, 4]), 2);
    }
}
