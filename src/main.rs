//! token-gatekeeper CLI.

use std::io::{Read, Write};
use token_gatekeeper::sink::DirSink;
use token_gatekeeper::{process_bytes_with_sink, result_to_json, GatekeeperConfig, VERSION};

const HELP: &str = "token-gatekeeper — Pre-Context Token Gatekeeper

USAGE:
    token-gatekeeper [OPTIONS] [FILE]
    cat FILE | token-gatekeeper [OPTIONS]

Reads FILE (or stdin), runs the 4-stage filter, and writes the context-safe
output to stdout. Healthy text passes through byte-for-byte unchanged.

OPTIONS:
    -f, --filename NAME   Name to use for ignore rules / format detection (for stdin)
    -b, --blob-dir DIR    Where externalized blobs are written [default: .token-gatekeeper-blobs]
        --stats           Print processing stats to stderr
        --json            Emit a JSON envelope with stats and output
    -t, --threshold X     Stage 3 density threshold in bytes/token [default: 1.8]
        --entropy X       Stage 1 entropy hard stop in bits/byte [default: 6.0]
        --no-ignore       Do not apply default ignore rules for lockfiles, *.min.js, *.map, ...
        --no-compact      Disable stage 4 compactors
    -h, --help            Show this help
    -V, --version         Show version

EXIT CODES: 0 ok, 2 usage error, 3 I/O error
";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut cfg = GatekeeperConfig::default();
    let mut file: Option<String> = None;
    let mut blob_dir = ".token-gatekeeper-blobs".to_string();
    let mut stats = false;
    let mut json = false;
    let mut i = 0;
    let mut end_of_opts = false;
    while i < args.len() {
        let a = args[i].as_str();
        let next = |i: &mut usize| -> Option<String> {
            *i += 1;
            args.get(*i).cloned()
        };
        if end_of_opts || !a.starts_with('-') || a == "-" {
            if a == "-" {
                file = None;
            } else if file.is_none() {
                file = Some(a.to_string());
            } else {
                eprintln!("token-gatekeeper: unexpected extra argument '{}'", a);
                std::process::exit(2);
            }
        } else {
            match a {
                "--" => end_of_opts = true,
                "-h" | "--help" => {
                    print!("{}", HELP);
                    return;
                }
                "-V" | "--version" => {
                    println!("token-gatekeeper {}", VERSION);
                    return;
                }
                "-f" | "--filename" => cfg.filename = next(&mut i),
                "-b" | "--blob-dir" => {
                    if let Some(d) = next(&mut i) {
                        blob_dir = d;
                    }
                }
                "--stats" => stats = true,
                "--json" => json = true,
                "--no-ignore" => cfg.apply_ignore_rules = false,
                "--no-compact" => cfg.enable_stage4 = false,
                "-t" | "--threshold" => match next(&mut i).and_then(|v| v.parse::<f64>().ok()) {
                    Some(v) => cfg.density_threshold = v,
                    None => {
                        eprintln!("token-gatekeeper: --threshold needs a number");
                        std::process::exit(2);
                    }
                },
                "--entropy" => match next(&mut i).and_then(|v| v.parse::<f64>().ok()) {
                    Some(v) => cfg.entropy_threshold = v,
                    None => {
                        eprintln!("token-gatekeeper: --entropy needs a number");
                        std::process::exit(2);
                    }
                },
                _ => {
                    if let Some(v) = a.strip_prefix("--filename=") {
                        cfg.filename = Some(v.to_string());
                    } else if let Some(v) = a.strip_prefix("--blob-dir=") {
                        blob_dir = v.to_string();
                    } else if let Some(v) = a.strip_prefix("--threshold=").and_then(|v| v.parse::<f64>().ok()) {
                        cfg.density_threshold = v;
                    } else {
                        eprintln!("token-gatekeeper: unknown option '{}'\n\n{}", a, HELP);
                        std::process::exit(2);
                    }
                }
            }
        }
        i += 1;
    }

    let data = match &file {
        Some(p) => match std::fs::read(p) {
            Ok(d) => {
                if cfg.filename.is_none() {
                    cfg.filename = Some(p.clone());
                }
                d
            }
            Err(e) => {
                eprintln!("token-gatekeeper: cannot read {}: {}", p, e);
                std::process::exit(3);
            }
        },
        None => {
            let mut d = Vec::new();
            if let Err(e) = std::io::stdin().read_to_end(&mut d) {
                eprintln!("token-gatekeeper: cannot read stdin: {}", e);
                std::process::exit(3);
            }
            d
        }
    };

    let mut sink = DirSink::new(&blob_dir);
    let r = process_bytes_with_sink(&data, &cfg, &mut sink);
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    if json {
        let _ = writeln!(out, "{}", result_to_json(&r));
    } else {
        let _ = out.write_all(r.output.as_bytes());
    }
    let _ = out.flush();
    if stats {
        let s = &r.stats;
        eprintln!(
            "token-gatekeeper: action={} stages=[{}] in={} B out={} B byte_reduction={:.1}% entropy={:.2} est_density={:.2} B/tok blobs_written={}",
            s.action,
            s.stages_applied.join(", "),
            s.input_bytes,
            s.output_bytes,
            r.byte_reduction_pct(),
            s.entropy,
            s.est_bytes_per_token,
            sink.written.len()
        );
    }
}
