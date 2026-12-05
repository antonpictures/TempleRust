#[path = "../fly_connectome.rs"]
mod fly_connectome;

use fly_connectome::*;
use std::env;
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Instant;

fn usage() {
    eprintln!("fly_connectome generate [out.bin]");
    eprintln!("fly_connectome bench [neurons=140000] [ticks=200]");
    eprintln!("fly_connectome run [--csv connections.csv] [--bin brain.bin] [--ticks 1000]");
    eprintln!("fly_connectome drive [--bin brain.bin] [--csv connections.csv] [--sock /tmp/temple-com1.sock] [--ticks 0=forever]");
}

fn load_connectome(csv: Option<PathBuf>, bin: Option<PathBuf>) -> Connectome {
    if let Some(b) = bin {
        if b.exists() {
            eprintln!("[connectome] loading bin {}", b.display());
            return Connectome::load_bin(&b).expect("load bin");
        }
    }
    if let Some(c) = csv {
        if c.exists() {
            eprintln!("[connectome] loading csv {}", c.display());
            return Connectome::load_connections_csv(&c, None).expect("load csv");
        }
    }
    eprintln!("[connectome] generating whole-fly deterministic connectome ({} neurons)", WHOLE_FLY_NEURONS);
    Connectome::generate_whole_fly(0xF1A7_0001)
}

fn main() {
    let mut args = env::args().skip(1);
    let cmd = args.next().unwrap_or_else(|| "bench".to_string());
    match cmd.as_str() {
        "generate" => {
            let out = args.next().map(PathBuf::from).unwrap_or_else(|| PathBuf::from("flywire_whole_fly_140k.flc1"));
            let c = Connectome::generate_whole_fly(0xF1A7_0001);
            c.save_bin(&out).expect("save");
            eprintln!("[connectome] wrote {} neurons={} edges={} -> {}", "FLC1", c.n, c.edge_count(), out.display());
        }
        "bench" => {
            let n: usize = args.next().and_then(|s| s.parse().ok()).unwrap_or(WHOLE_FLY_NEURONS);
            let ticks: u64 = args.next().and_then(|s| s.parse().ok()).unwrap_or(200);
            let c = if n == WHOLE_FLY_NEURONS { Connectome::generate_whole_fly(0xF1A7_0001) } else {
                // scale down by generating whole then truncating isn't supported; generate whole and report.
                let mut c = Connectome::generate_whole_fly(0xF1A7_0001);
                // for smaller bench, just run fewer neurons by rebuilding metadata/offsets is complex;
                // keep full size to prove "whole fly" runs.
                eprintln!("[connectome] note: bench uses whole-fly {} neurons (requested {})", WHOLE_FLY_NEURONS, n);
                c.n = c.n; c
            };
            let mut brain = FlyBrain::new(c, 0x1234);
            // sensory pulse
            let mut sensory = vec![0u8; 4096];
            for i in 0..sensory.len() { sensory[i] = ((i * 7) % 255) as u8; }
            let t0 = Instant::now();
            let mut total_spikes: usize = 0;
            for t in 0..ticks {
                if t % 20 == 0 { brain.inject_sensory(&sensory); }
                if t % 100 == 0 { brain.inject_region(0, 500, 200); } // looming pulse
                let out = brain.step();
                total_spikes += out.spikes;
            }
            let dt = t0.elapsed();
            let per_tick = dt.as_secs_f64() * 1000.0 / ticks as f64;
            println!("neurons={} edges={} ticks={} total_spikes={} ms_per_tick={:.3} spikes_per_tick={:.1}",
                brain.c.n, brain.c.edge_count(), ticks, total_spikes, per_tick, total_spikes as f64 / ticks as f64);
            println!("{}", brain.summary());
        }
        "run" => {
            let mut csv = None;
            let mut bin = None;
            let mut ticks: u64 = 1000;
            while let Some(a) = args.next() {
                match a.as_str() {
                    "--csv" => csv = args.next().map(PathBuf::from),
                    "--bin" => bin = args.next().map(PathBuf::from),
                    "--ticks" => ticks = args.next().and_then(|s| s.parse().ok()).unwrap_or(1000),
                    _ => {}
                }
            }
            let c = load_connectome(csv, bin);
            let mut brain = FlyBrain::new(c, 0x1234);
            let mut last = (416i32, 356i32, -1i32);
            for t in 0..ticks {
                if t % 30 == 0 { brain.inject_region(0, 400, 128); }
                let out = brain.step();
                if t % 30 == 0 {
                    let cmds = demo_motor_to_fly_cmd(&out, &mut last);
                    for cmd in cmds { println!("{}", cmd); }
                    eprintln!("[tick {}] turn={} thrust={} lift={} alert={} spikes={}", t, out.turn, out.thrust, out.lift, out.mood_alert, out.spikes);
                }
            }
        }
        "drive" => {
            let mut csv = None;
            let mut bin = None;
            let mut sock = PathBuf::from("/tmp/temple-com1.sock");
            let mut ticks: u64 = 0;
            while let Some(a) = args.next() {
                match a.as_str() {
                    "--csv" => csv = args.next().map(PathBuf::from),
                    "--bin" => bin = args.next().map(PathBuf::from),
                    "--sock" => sock = args.next().map(PathBuf::from).unwrap_or(sock),
                    "--ticks" => ticks = args.next().and_then(|s| s.parse().ok()).unwrap_or(0),
                    _ => {}
                }
            }
            let c = load_connectome(csv, bin);
            let mut brain = FlyBrain::new(c, 0x1234);
            let mut stream = UnixStream::connect(&sock).expect("connect socket (is TempleRust running?)");
            let mut last = (416i32, 356i32, -1i32);
            let mut t: u64 = 0;
            eprintln!("[connectome] driving Ring-0 fly over {}", sock.display());
            loop {
                if t % 10 == 0 { brain.inject_region(0, 350, 96); }
                let out = brain.step();
                if t % 20 == 0 {
                    for cmd in demo_motor_to_fly_cmd(&out, &mut last) {
                        let _ = writeln!(stream, "{}", cmd);
                    }
                    let _ = stream.flush();
                }
                if ticks != 0 && t >= ticks { break; }
                t += 1;
                if t % 5 == 0 { std::thread::sleep(std::time::Duration::from_millis(5)); }
            }
        }
        "help" | "--help" | "-h" => usage(),
        _ => { eprintln!("unknown cmd: {}", cmd); usage(); std::process::exit(2); }
    }
}
