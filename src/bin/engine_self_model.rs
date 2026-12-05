//! TempleRust SELF_MODEL ledger: JSONL event chain + snapshot.
//! Rust port of engine/self_model.py.
//!
//! The ledger is a hash chain: each event stores `event_hash` = SHA-256 of its
//! canonical JSON (sorted keys, compact separators, ASCII-escaped strings) and
//! `previous_event_hash` linking it to the prior line. Canonicalization matches
//! Python's `json.dumps(..., sort_keys=True, separators=(",", ":"))` so ledgers
//! written by either implementation verify on the other.

use std::fs;
use std::io::Write;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

// ---------------------------------------------------------------------------
// Canonical JSON (Python json.dumps compatible)
// ---------------------------------------------------------------------------

/// Serialize like Python's `json.dumps(v, sort_keys=True, separators=(",", ":"))`.
pub fn canonical_json(v: &serde_json::Value) -> String {
    let mut out = String::new();
    write_canonical(v, &mut out);
    out
}

fn write_canonical(v: &serde_json::Value, out: &mut String) {
    match v {
        serde_json::Value::Null => out.push_str("null"),
        serde_json::Value::Bool(true) => out.push_str("true"),
        serde_json::Value::Bool(false) => out.push_str("false"),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                out.push_str(&i.to_string());
            } else if let Some(u) = n.as_u64() {
                out.push_str(&u.to_string());
            } else if let Some(f) = n.as_f64() {
                out.push_str(&py_float_repr(f));
            } else {
                out.push_str(&n.to_string());
            }
        }
        serde_json::Value::String(s) => py_escape_string(s, out),
        serde_json::Value::Array(a) => {
            out.push('[');
            for (i, item) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canonical(item, out);
            }
            out.push(']');
        }
        serde_json::Value::Object(o) => {
            let mut keys: Vec<&String> = o.keys().collect();
            keys.sort();
            out.push('{');
            for (i, k) in keys.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                py_escape_string(k, out);
                out.push(':');
                write_canonical(&o[*k], out);
            }
            out.push('}');
        }
    }
}

/// Python `json.dumps(ensure_ascii=True)` string escaping.
fn py_escape_string(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c if (c as u32) < 0x7f => out.push(c),
            c => {
                let cp = c as u32;
                if cp <= 0xFFFF {
                    out.push_str(&format!("\\u{:04x}", cp));
                } else {
                    let v = cp - 0x10000;
                    out.push_str(&format!("\\u{:04x}\\u{:04x}", 0xD800 + (v >> 10), 0xDC00 + (v & 0x3FF)));
                }
            }
        }
    }
    out.push('"');
}

/// Python `repr(float)` formatting for finite values (shortest round-trip,
/// scientific notation when exp < -4 or exp >= 16, `e±NN` exponent form).
fn py_float_repr(f: f64) -> String {
    if f.is_nan() {
        return "NaN".to_string();
    }
    if f.is_infinite() {
        return if f > 0.0 { "Infinity".to_string() } else { "-Infinity".to_string() };
    }
    let neg = f.is_sign_negative();
    // Rust's LowerExp gives shortest round-trip digits: "d[.ddd]e<exp>".
    let sci = format!("{:e}", f.abs());
    let (mantissa, exp_str) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp_str.parse().unwrap_or(0);
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let digits = digits.trim_end_matches('0');
    let digits = if digits.is_empty() { "0" } else { digits };
    let sign = if neg { "-" } else { "" };

    let body = if exp < -4 || exp >= 16 {
        let mut s = String::new();
        s.push_str(&digits[..1]);
        if digits.len() > 1 {
            s.push('.');
            s.push_str(&digits[1..]);
        }
        s.push('e');
        s.push(if exp < 0 { '-' } else { '+' });
        s.push_str(&format!("{:02}", exp.abs()));
        s
    } else if exp >= 0 {
        let point = (exp + 1) as usize;
        let mut s = String::new();
        if digits.len() > point {
            s.push_str(&digits[..point]);
            s.push('.');
            s.push_str(&digits[point..]);
        } else {
            s.push_str(digits);
            for _ in 0..(point - digits.len()) {
                s.push('0');
            }
            s.push_str(".0");
        }
        s
    } else {
        let mut s = String::from("0.");
        for _ in 0..(-exp - 1) {
            s.push('0');
        }
        s.push_str(digits);
        s
    };
    format!("{}{}", sign, body)
}

/// Python truthiness for the values used as `event_id` defaults.
fn py_truthy(v: &serde_json::Value) -> bool {
    match v {
        serde_json::Value::Null => false,
        serde_json::Value::Bool(b) => *b,
        serde_json::Value::Number(n) => n.as_f64().map(|f| f != 0.0).unwrap_or(false),
        serde_json::Value::String(s) => !s.is_empty(),
        serde_json::Value::Array(a) => !a.is_empty(),
        serde_json::Value::Object(o) => !o.is_empty(),
    }
}

// ---------------------------------------------------------------------------
// Ledger
// ---------------------------------------------------------------------------

fn sha256_hex(s: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(s.as_bytes());
    let d = h.finalize();
    let mut out = String::with_capacity(64);
    for b in d.iter() {
        out.push_str(&format!("{:02x}", b));
    }
    out
}

/// Hash of an event excluding its `event_hash` field.
pub fn event_hash(ev: &serde_json::Value) -> String {
    let mut e = ev.clone();
    if let serde_json::Value::Object(m) = &mut e {
        m.remove("event_hash");
    }
    sha256_hex(&canonical_json(&e))
}

fn now_ns() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos()
}

/// Append an event, linking it to the previous event hash in the ledger.
pub fn append_event(path: &Path, ev: serde_json::Value) -> std::io::Result<serde_json::Value> {
    let prev = if path.exists() {
        let text = fs::read_to_string(path)?;
        let mut prev = None;
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(line) {
                prev = v.get("event_hash").cloned();
            }
        }
        prev
    } else {
        None
    };
    let mut out = match ev {
        serde_json::Value::Object(m) => m,
        _ => {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "event must be a JSON object",
            ))
        }
    };
    out.remove("event_hash");
    let has_id = out.get("event_id").map(py_truthy).unwrap_or(false);
    if !has_id {
        out.insert("event_id".to_string(), serde_json::json!(format!("{}", now_ns())));
    }
    if !out.contains_key("previous_event_hash") {
        out.insert("previous_event_hash".to_string(), prev.unwrap_or(serde_json::Value::Null));
    }
    let hash = sha256_hex(&canonical_json(&serde_json::Value::Object(out.clone())));
    out.insert("event_hash".to_string(), serde_json::json!(hash));
    let out = serde_json::Value::Object(out);

    let line = canonical_json(&out);
    let mut f = fs::OpenOptions::new().create(true).append(true).open(path)?;
    f.write_all(line.as_bytes())?;
    f.write_all(b"\n")?;
    Ok(out)
}

/// Verify the whole ledger from genesis: parent links and hashes.
pub fn chain_ok(path: &Path) -> bool {
    let Ok(text) = fs::read_to_string(path) else { return false };
    let mut prev = serde_json::Value::Null;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(ev) = serde_json::from_str::<serde_json::Value>(line) else { return false };
        let stored = ev.get("event_hash").cloned().unwrap_or(serde_json::Value::Null);
        if stored.is_null() {
            return false;
        }
        let parent = ev.get("previous_event_hash").cloned().unwrap_or(serde_json::Value::Null);
        if parent != prev {
            return false;
        }
        if stored != serde_json::json!(event_hash(&ev)) {
            return false;
        }
        prev = stored;
    }
    true
}

// ---------------------------------------------------------------------------
// Snapshot
// ---------------------------------------------------------------------------

fn utc_now_iso() -> String {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        y,
        m,
        d,
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// Build the self-model snapshot document.
/// (The Python original takes an unused `path` argument; it is omitted here.)
pub fn build_snapshot(kernel_facts: &serde_json::Value, decisions: &[serde_json::Value]) -> serde_json::Value {
    let now = utc_now_iso();
    serde_json::json!({
        "schema_version": "templerust.self_model/v1",
        "kernel": kernel_facts,
        "connection": {
            "transport": "serial",
            "port_label": "COM1",
            "baud_rate": 115200,
            "last_seen_at": now,
            "last_valid_sequence": null,
            "invalid_frame_count": 0,
            "timeout_count": 0,
        },
        "capabilities": [],
        "skills": [],
        "experiments": decisions,
        "latest_event_hash": null,
        "updated_at": now,
    })
}

// ---------------------------------------------------------------------------
// Tests: expected values generated by the Python original.
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> serde_json::Value {
        serde_json::from_str(s).unwrap()
    }

    #[test]
    fn canonical_matches_python() {
        assert_eq!(
            canonical_json(&v(r#"{"kind":"experiment","step":1,"event_id":"e1"}"#)),
            r#"{"event_id":"e1","kind":"experiment","step":1}"#
        );
        assert_eq!(
            canonical_json(&v(r#"{"z":"\u00e9\u2603\ud834\udd1e","a":[1,2.5,true,null],"nested":{"b":-0.0,"c":1e-7,"d":1e20}}"#)),
            r#"{"a":[1,2.5,true,null],"nested":{"b":-0.0,"c":1e-07,"d":1e+20},"z":"\u00e9\u2603\ud834\udd1e"}"#
        );
        assert_eq!(
            canonical_json(&v(r#"{"ctrl":"line\nbreak\ttab\u0001end","q":"a\"b\\c","f":0.0001,"g":1e16,"h":123.0}"#)),
            r#"{"ctrl":"line\nbreak\ttab\u0001end","f":0.0001,"g":1e+16,"h":123.0,"q":"a\"b\\c"}"#
        );
    }

    #[test]
    fn event_hash_matches_python() {
        assert_eq!(
            event_hash(&v(r#"{"kind":"experiment","step":1,"event_id":"e1"}"#)),
            "fe7cf2e26f2be98d09a7dd677a653405e2a7451e10a1b2464b07643f4586ae07"
        );
        assert_eq!(
            event_hash(&v(r#"{"z":"\u00e9\u2603\ud834\udd1e","a":[1,2.5,true,null],"nested":{"b":-0.0,"c":1e-7,"d":1e20}}"#)),
            "f18403bd27f5c12f558f3126c2d5abe6a94447a1d784e2e4b831ce4c495ae388"
        );
        assert_eq!(
            event_hash(&v(r#"{"ctrl":"line\nbreak\ttab\u0001end","q":"a\"b\\c","f":0.0001,"g":1e16,"h":123.0}"#)),
            "1a514d56d1ad1f1372b69c22704c67236311c2c67c46326cc26f7d48b2d5a9c1"
        );
        assert_eq!(
            event_hash(&v(r#"{"event_id":"","previous_event_hash":null,"n":42}"#)),
            "bd028b5834220380fa3b6df691ecb9ba061edc650476573714ddc9f290330dca"
        );
    }

    #[test]
    fn chain_append_verify_tamper() {
        let dir = std::env::temp_dir().join(format!("templerust-chi-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("events.jsonl");

        let e1 = append_event(&path, v(r#"{"kind":"experiment","step":1,"event_id":"e1"}"#)).unwrap();
        let e2 = append_event(&path, v(r#"{"kind":"experiment","step":2,"event_id":"e2","note":"\u00e9"}"#)).unwrap();
        let e3 = append_event(&path, v(r#"{"kind":"decision","step":3,"event_id":"e3","score":0.0001}"#)).unwrap();
        assert!(e1.get("previous_event_hash").unwrap().is_null());
        assert_eq!(e2["previous_event_hash"], e1["event_hash"]);
        assert_eq!(e3["previous_event_hash"], e2["event_hash"]);
        assert!(chain_ok(&path));

        // Tamper with the second line's payload, keep its stored hash.
        let text = fs::read_to_string(&path).unwrap();
        let mut lines: Vec<String> = text.lines().map(|s| s.to_string()).collect();
        let mut ev: serde_json::Value = serde_json::from_str(&lines[1]).unwrap();
        ev["step"] = serde_json::json!(999);
        lines[1] = canonical_json(&ev);
        fs::write(&path, lines.join("\n") + "\n").unwrap();
        assert!(!chain_ok(&path));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn snapshot_shape() {
        let s = build_snapshot(&serde_json::json!({"arch": "x86_64"}), &[serde_json::json!({"id": 1})]);
        assert_eq!(s["schema_version"], "templerust.self_model/v1");
        assert_eq!(s["connection"]["port_label"], "COM1");
        assert_eq!(s["connection"]["baud_rate"], 115200);
        assert_eq!(s["experiments"][0]["id"], 1);
        let ts = s["updated_at"].as_str().unwrap();
        assert_eq!(ts.len(), 20);
        assert!(ts.ends_with('Z'));
    }
}
