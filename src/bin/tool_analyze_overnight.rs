//! Analyze overnight fly trace CSV.
//! Rust port of tools/analyze_overnight.py.

use std::collections::HashMap;
use std::fs;

pub fn analyze(path: &str) -> String {
    let text = match fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) => return format!("Error reading {}: {}", path, e),
    };
    let lines: Vec<&str> = text.lines().collect();
    if lines.is_empty() { return "No data".to_string(); }
    // parse header
    let header: Vec<&str> = lines[0].split(',').map(|s| s.trim()).collect();
    let idx = |name: &str| header.iter().position(|h| *h == name);
    let geti = |row: &[&str], name: &str| -> i64 {
        idx(name).and_then(|i| row.get(i)).and_then(|v| v.trim().parse().ok()).unwrap_or(0)
    };
    let mut rows: Vec<Vec<&str>> = Vec::new();
    for line in &lines[1..] {
        if line.trim().is_empty() { continue; }
        rows.push(line.split(',').collect());
    }
    if rows.is_empty() { return "No data".to_string(); }

    let mut out = String::new();
    out.push_str(&format!("Samples: {}\n", rows.len()));
    let ts0 = geti(&rows[0], "timestamp_ms");
    let ts1 = geti(&rows[rows.len()-1], "timestamp_ms");
    out.push_str(&format!("Duration: {:.2} hours\n", (ts1 - ts0) as f64 / 3600000.0));

    let positions: Vec<(i64, i64)> = rows.iter().map(|r| (geti(r, "x"), geti(r, "y"))).collect();
    let unique = {
        let mut s = std::collections::HashSet::new();
        for p in &positions { s.insert(*p); }
        s.len()
    };
    out.push_str(&format!("Unique positions: {} / {} ({:.1}% coverage)\n", unique, rows.len(), 100.0 * unique as f64 / rows.len() as f64));

    // mood distribution
    let mut moods: HashMap<i64, usize> = HashMap::new();
    for r in &rows { *moods.entry(geti(r, "mood")).or_insert(0) += 1; }
    let mood_names: HashMap<i64, &str> = [(0, "calm"), (1, "curious"), (2, "alert"), (3, "drowsy")].iter().cloned().collect();
    out.push_str(&format!("Mood distribution: {:?}\n", moods.iter().map(|(k, v)| (mood_names.get(k).unwrap_or(&"?"), v)).collect::<Vec<_>>()));

    let energies: Vec<i64> = rows.iter().map(|r| geti(r, "energy")).collect();
    out.push_str(&format!("Energy: min={} max={} mean={:.0}\n", energies.iter().min().unwrap_or(&0), energies.iter().max().unwrap_or(&0), energies.iter().sum::<i64>() as f64 / energies.len() as f64));

    let tscs: Vec<i64> = rows.iter().map(|r| geti(r, "tsc_delta")).collect();
    out.push_str(&format!("TSC delta: min={} max={} mean={:.0}\n", tscs.iter().min().unwrap_or(&0), tscs.iter().max().unwrap_or(&0), tscs.iter().sum::<i64>() as f64 / tscs.len() as f64));

    let crcs: Vec<i64> = rows.iter().map(|r| geti(r, "crc")).collect();
    let changes = (1..crcs.len()).filter(|&i| crcs[i] != crcs[i-1]).count();
    out.push_str(&format!("CRC changes: {} (non-determinism indicator)\n", changes));

    // path entropy
    let mut deltas: Vec<(i64, i64)> = Vec::new();
    for i in 1..positions.len() {
        deltas.push((positions[i].0 - positions[i-1].0, positions[i].1 - positions[i-1].1));
    }
    let mut delta_counts: HashMap<(i64, i64), usize> = HashMap::new();
    for d in &deltas { *delta_counts.entry(*d).or_insert(0) += 1; }
    let total = deltas.len() as f64;
    let mut entropy = 0.0;
    for count in delta_counts.values() {
        let p = *count as f64 / total;
        if p > 0.0 { entropy -= p * p.log2(); }
    }
    let max_ent = (delta_counts.len() as f64).log2();
    out.push_str(&format!("Path entropy: {:.2} bits (max={:.2})\n", entropy, max_ent));

    let motions: Vec<i64> = rows.iter().map(|r| geti(r, "motion")).collect();
    let nonzero = motions.iter().filter(|&m| *m > 0).count();
    out.push_str(&format!("Motion: min={} max={} mean={:.1} nonzero={}\n", motions.iter().min().unwrap_or(&0), motions.iter().max().unwrap_or(&0), motions.iter().sum::<i64>() as f64 / motions.len() as f64, nonzero));

    // territory cells
    let mut cells: HashMap<(i64, i64), usize> = HashMap::new();
    for (x, y) in &positions {
        *cells.entry((x / 50, y / 50)).or_insert(0) += 1;
    }
    let mut top: Vec<((i64, i64), usize)> = cells.iter().map(|(k, v)| (*k, *v)).collect();
    top.sort_by(|a, b| b.1.cmp(&a.1));
    out.push_str(&format!("Top 3 territories (50px cells): {:?}\n", top.iter().take(3).map(|((cx, cy), n)| (((cx * 50), (cy * 50)), n)).collect::<Vec<_>>()));

    // heatmap
    out.push_str("\nTerritory heatmap (50px cells, . = 0-2 visits, # = 3-9, @ = 10+):\n");
    let grid_w = 832 / 50 + 1;
    let grid_h = 712 / 50 + 1;
    let mut grid = vec![vec!['.'; grid_w]; grid_h];
    for ((cx, cy), n) in &cells {
        if *cy >= 0 && *cy < grid_h as i64 && *cx >= 0 && *cx < grid_w as i64 {
            if *n >= 10 { grid[*cy as usize][*cx as usize] = '@'; }
            else if *n >= 3 { grid[*cy as usize][*cx as usize] = '#'; }
        }
    }
    for row in &grid {
        out.push_str(&row.iter().collect::<String>());
        out.push('\n');
    }
    out
}

/// CLI entry point for the Python tool this module replaced.
/// Usage: tool_analyze_overnight <csv> [more.csv ...]
fn main() {
    let paths: Vec<String> = std::env::args().skip(1).collect();
    if paths.is_empty() {
        eprintln!("usage: tool_analyze_overnight <csv> [more.csv ...]");
        std::process::exit(2);
    }
    for p in paths {
        println!("{}", analyze(&p));
    }
}
