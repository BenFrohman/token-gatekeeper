//! Integration tests: full pipeline across all 4 stages and all 6 token-sink categories,
//! plus false-positive checks on healthy text.

use std::process::Command;
use token_gatekeeper::sink::MemorySink;
use token_gatekeeper::stage2_scrubber as s2;
use token_gatekeeper::stage3_circuit_breaker as s3;
use token_gatekeeper::{process_bytes, process_bytes_with_sink, GatekeeperConfig};

fn cfg(name: Option<&str>) -> GatekeeperConfig {
    GatekeeperConfig { filename: name.map(|s| s.to_string()), ..Default::default() }
}

fn run(name: Option<&str>, data: &[u8]) -> token_gatekeeper::GatekeeperResult {
    let mut sink = MemorySink::default();
    process_bytes_with_sink(data, &cfg(name), &mut sink)
}

fn prose() -> String {
    "The gatekeeper sits between your tools and the model's context window. It keeps token sinks out of the prompt while healthy text passes through unchanged.\n".repeat(30)
}

// ---------------- Stage 1 ----------------

#[test]
fn stage1_gzip_and_wasm_magic() {
    let gz = [0x1f, 0x8b, 0x08, 0x00, 0x11, 0x22, 0x33, 0x44, 0x55];
    let r = run(Some("a.txt.gz"), &gz);
    assert_eq!(r.stats.action, "stage1");
    assert!(r.output.contains("type: gzip"));
    assert_eq!(r.output.lines().count(), 3);
    let wasm = b"\0asm\x01\0\0\0\x01\x05\x01\x60\0\0";
    let r = run(Some("m.wasm"), wasm);
    assert!(r.output.contains("type: wasm"));
    assert!(r.output.contains("sha256: "));
}

#[test]
fn stage1_null_invalid_utf8_entropy() {
    assert!(run(None, b"abc\0def").output.contains("NUL"));
    assert!(run(None, &[0xff, 0xfe, 0xfd, 0x41, 0x80, 0x81]).output.contains("invalid UTF-8"));
    // random-looking bytes with control characters and entropy > 6
    let data: Vec<u8> = (0..4096u32).map(|i| ((i.wrapping_mul(2654435761) >> 13) & 0xff) as u8).collect();
    let r = run(None, &data);
    assert_eq!(r.stats.action, "stage1");
}

// ---------------- Stage 2 ----------------

#[test]
fn stage2_ansi_and_progress() {
    let input = "\x1b[38;2;1;2;3mhello\x1b[0m\n 1%\r 50%\r100%\n";
    let r = run(Some("x.txt"), input.as_bytes());
    assert_eq!(r.output, "hello\n100%\n");
}

#[test]
fn stage2_externalizes_data_uri_pem_hex_notebook() {
    let b64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJ".repeat(4);
    let hex = "0123456789abcdef".repeat(4);
    let input = format!(
        "<img src=\"data:image/png;base64,{}\">\n-----BEGIN CERTIFICATE-----\nMIIB{}\n-----END CERTIFICATE-----\nsha {}\n{{\"image/png\": \"{}\"}}\n",
        b64, b64, hex, b64
    );
    let mut sink = MemorySink::default();
    let r = process_bytes_with_sink(input.as_bytes(), &cfg(Some("nb.ipynb")), &mut sink);
    assert!(r.output.contains("[externalized: data:image/png"), "{}", r.output);
    assert!(r.output.contains("[externalized: pem certificate"), "{}", r.output);
    assert!(r.output.contains("[externalized: hex 64 chars"), "{}", r.output);
    assert!(r.output.contains("[externalized: ipynb image/png"), "{}", r.output);
    assert!(!r.output.contains(&hex));
    assert!(sink.blobs.len() >= 3);
}

#[test]
fn stage2_ignore_rules() {
    for f in [
        "package-lock.json", "yarn.lock", "pnpm-lock.yaml", "Cargo.lock", "poetry.lock", "lake-manifest.json",
        "app.min.js", "bundle.js.map", "node_modules/a/b.js", "dist/main.js",
    ] {
        assert!(s2::ignore_rule(f).is_some(), "{}", f);
        let r = run(Some(f), prose().as_bytes());
        assert_eq!(r.stats.action, "ignore", "{}", f);
    }
    assert!(s2::ignore_rule("src/lib.rs").is_none());
    let mut c = cfg(Some("Cargo.lock"));
    c.apply_ignore_rules = false;
    let mut sink = MemorySink::default();
    let r = process_bytes_with_sink(prose().as_bytes(), &c, &mut sink);
    assert_eq!(r.stats.action, "passthrough");
}

// ---------------- Stage 3 ----------------

#[test]
fn stage3_unicode_byte_fallback_trips() {
    let mut s = String::new();
    for i in 0..300u32 {
        s.push(char::from_u32(0x2800 + i % 256).unwrap());
        s.push(char::from_u32(0xE000 + i % 1000).unwrap());
        s.push_str("\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}");
        s.push_str("e\u{301}\u{302}\u{303}\u{304}\u{305}");
    }
    let r = run(Some("unicode.txt"), s.as_bytes());
    assert_eq!(r.stats.action, "stage3");
    assert!(r.output.contains("circuit breaker tripped"));
    assert!(r.output.contains("raw payload saved ->"));
}

#[test]
fn stage3_threshold_configurable() {
    let t = prose();
    let d = s3::analyze(&t);
    assert!(d.bytes_per_token > 3.0);
    let mut c = cfg(Some("a.md"));
    c.density_threshold = 10.0; // force trip
    let mut sink = MemorySink::default();
    let r = process_bytes_with_sink(t.as_bytes(), &c, &mut sink);
    assert_eq!(r.stats.action, "stage3");
}

#[test]
fn stage3_minified_single_line_trips_without_name() {
    let mut js = String::from("!function(e,t){");
    for i in 0..600 {
        js.push_str(&format!("var a{}=function(b,c){{return b?c.d({}):null}};", i % 50, i));
    }
    let r = run(None, js.as_bytes());
    assert!(r.stats.action == "stage3" || r.stats.action == "stage4", "{}", r.stats.action);
    assert!(r.output.len() < js.len() / 4);
}

// ---------------- Stage 4 ----------------

#[test]
fn stage4_html() {
    let mut html = String::from("<!DOCTYPE html><html><head><title>T</title><style>.a{color:red}</style><script>var x=1;</script></head><body><!-- c --><h1>Hello</h1>");
    for i in 0..40 {
        html.push_str(&format!("<div class=\"flex px-4 py-2 text-sm\" data-track=\"{}\"><p>Paragraph number {} with some readable text.</p></div>", i, i));
    }
    html.push_str("<svg><path d=\"M0 0 L1 1\"/></svg></body></html>");
    let r = run(Some("page.html"), html.as_bytes());
    assert_eq!(r.stats.action, "stage4");
    assert!(r.output.contains("# Hello"));
    assert!(r.output.contains("Paragraph number 3"));
    assert!(!r.output.contains("var x=1"));
    assert!(!r.output.contains("color:red"));
    assert!(!r.output.contains("data-track"));
    assert!(!r.output.contains("M0 0"));
}

#[test]
fn stage4_json_and_openapi() {
    let mut items = Vec::new();
    for i in 0..200 {
        items.push(format!("{{\"id\": {}, \"name\": \"item{}\", \"tags\": [\"a\", \"b\"], \"score\": 0.123456789}}", i, i));
    }
    let json = format!("{{\"name\": \"demo\", \"items\": [{}]}}", items.join(","));
    let r = run(Some("data.json"), json.as_bytes());
    assert_eq!(r.stats.action, "stage4");
    assert!(r.output.contains("items: array[200]"));
    assert!(r.output.contains("name: string = \"demo\""));

    let mut paths = Vec::new();
    for i in 0..50 {
        paths.push(format!("\"/things/{}\": {{\"get\": {{\"summary\": \"Get thing number {} with a fairly long description text\"}}, \"post\": {{\"summary\": \"Create thing {}\"}}}}", i, i, i));
    }
    let api = format!("{{\"openapi\": \"3.1.0\", \"info\": {{\"title\": \"T\", \"version\": \"1\"}}, \"paths\": {{{}}}}}", paths.join(","));
    let r = run(Some("openapi.json"), api.as_bytes());
    assert!(r.output.contains("openapi json compacted"));
    assert!(r.output.contains("paths: 50 paths"));
    assert!(r.output.contains("/things/7 [GET,POST]"));
}

#[test]
fn stage4_csv() {
    let mut csv = String::from("t,sensor,value\n");
    for i in 0..500 {
        csv.push_str(&format!("{} ,S1,{:.12}\n", i, i as f64 / 7.0));
    }
    let r = run(Some("telemetry.csv"), csv.as_bytes());
    assert_eq!(r.stats.action, "stage4");
    assert!(r.output.contains("rows: 500  columns: 3"));
    assert!(r.output.contains("value:float"));
    assert!(r.output.contains("sensor:string"));
}

#[test]
fn stage4_log_dedup() {
    let mut log = String::new();
    for i in 0..30 {
        log.push_str(&format!("\x1b[32m   Compiling\x1b[0m crate{} v0.1.0\n", i));
    }
    for _ in 0..100 {
        log.push_str("\x1b[31merror[E0308]\x1b[0m: mismatched types\n");
    }
    let r = run(Some("build.log"), log.as_bytes());
    assert_eq!(r.stats.action, "stage4");
    assert!(r.output.contains("error[E0308]: mismatched types  (x100)"), "{}", r.output);
    assert!(!r.output.contains('\x1b'));
}

// ---------------- Healthy text: zero distortion ----------------

#[test]
fn healthy_markdown_and_rust_pass_through_unchanged() {
    let md = prose();
    let r = run(Some("README.md"), md.as_bytes());
    assert_eq!(r.output, md);
    assert_eq!(r.stats.action, "passthrough");
    let mut rs = String::from("use std::fmt;\n\n");
    for i in 0..80 {
        rs.push_str(&format!("/// Adds {} to the input.\npub fn add_{}(x: i64) -> i64 {{\n    let y = x + {};\n    y\n}}\n\n", i, i, i));
    }
    let r = run(Some("src/lib.rs"), rs.as_bytes());
    assert_eq!(r.output, rs);
    let r = run(None, rs.as_bytes());
    assert_eq!(r.output, rs, "stdin without a filename must not be treated as a log");
}

#[test]
fn short_hex_and_normal_hashes_in_prose_are_kept() {
    let t = "commit 3f2a9c1 is fine, and so is uuid 123e4567-e89b-12d3-a456-426614174000.\n";
    let r = process_bytes(t.as_bytes(), &cfg(Some("notes.txt")));
    assert_eq!(r.output, t);
}

// ---------------- CLI ----------------

#[test]
fn cli_file_and_stdin() {
    let bin = env!("CARGO_BIN_EXE_token-gatekeeper");
    let dir = std::env::temp_dir().join(format!("gk-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("control.md");
    std::fs::write(&p, prose()).unwrap();
    let out = Command::new(bin).arg(&p).arg("--blob-dir").arg(dir.join("blobs")).output().unwrap();
    assert!(out.status.success());
    assert_eq!(String::from_utf8(out.stdout).unwrap(), prose());

    let mut child = Command::new(bin)
        .arg("--filename")
        .arg("Cargo.lock")
        .arg("--json")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    child.stdin.take().unwrap().write_all(prose().as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    let s = String::from_utf8(out.stdout).unwrap();
    assert!(s.contains("\"action\":\"ignore\""), "{}", s);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn lockfile_detected_by_content_without_filename() {
    let raw = std::fs::read("benchmarks/fixtures/package-lock.json").unwrap();
    let mut cfg = GatekeeperConfig::default();
    cfg.filename = None;
    cfg.apply_ignore_rules = false;
    let mut sink = MemorySink::default();
    let r = process_bytes_with_sink(&raw, &cfg, &mut sink);
    assert_eq!(r.stats.detail, "lockfile", "{}", r.output);
    assert!(r.output.contains("npm package-lock"), "{}", r.output);
    assert!(r.output.contains("packages: 700"), "{}", r.output);
    assert!(r.output.contains(&format!("sha256: {}", token_gatekeeper::sha256::sha256_hex(&raw))));
    assert!(r.output.lines().count() <= 5);
    assert!(r.output.len() * 100 < raw.len(), "expected >99% byte reduction");
}

#[test]
fn other_lockfile_shapes_detected_by_content() {
    use token_gatekeeper::stage4_compactors::{detect_lockfile, LockfileKind};
    let cargo = "# This file is automatically @generated by Cargo.\n# It is not intended for manual editing.\nversion = 3\n\n[[package]]\nname = \"a\"\nversion = \"1.0.0\"\nchecksum = \"abc\"\n\n[[package]]\nname = \"b\"\nversion = \"2.0.0\"\n";
    assert_eq!(detect_lockfile(cargo), Some((LockfileKind::Cargo, 2)));
    let poetry = "[[package]]\nname = \"a\"\nversion = \"1.0.0\"\ndescription = \"x\"\n\n[[package]]\nname = \"b\"\nversion = \"2\"\n\n[metadata]\nlock-version = \"2.0\"\ncontent-hash = \"ff\"\n";
    assert_eq!(detect_lockfile(poetry), Some((LockfileKind::Poetry, 2)));
    let yarn = "# THIS IS AN AUTOGENERATED FILE. DO NOT EDIT THIS FILE DIRECTLY.\n# yarn lockfile v1\n\n\na@^1.0.0:\n  version \"1.0.1\"\n\nb@^2.0.0, b@^2.1.0:\n  version \"2.1.0\"\n";
    assert_eq!(detect_lockfile(yarn), Some((LockfileKind::Yarn, 2)));
    let pnpm = "lockfileVersion: '9.0'\n\nimporters:\n\n  .:\n    dependencies: {}\n\npackages:\n\n  a@1.0.0:\n    resolution: {integrity: sha512-x}\n\n  b@2.0.0:\n    resolution: {integrity: sha512-y}\n";
    assert_eq!(detect_lockfile(pnpm), Some((LockfileKind::Pnpm, 2)));
    let lake = "{\"version\": \"1.1.0\", \"packagesDir\": \".lake/packages\", \"packages\": [{\"name\": \"mathlib\"}, {\"name\": \"aesop\"}, {\"name\": \"Cli\"}]}";
    assert_eq!(detect_lockfile(lake), Some((LockfileKind::Lake, 3)));
    assert_eq!(detect_lockfile("{\"name\": \"app\", \"dependencies\": {\"a\": \"1\"}}"), None);
    assert_eq!(detect_lockfile("# Notes\n\nsome text\n"), None);
}

#[test]
fn consecutive_hex_list_collapsed_in_pipeline() {
    let data = std::fs::read("benchmarks/fixtures/binary_in_text_report.html").unwrap();
    let r = process_bytes(&data, &GatekeeperConfig::default());
    assert!(r.output.contains("[externalized: hex-list (150 hashes)"), "{}", r.output);
    assert!(!r.output.contains("[externalized: hex 64 chars"));
}
