//! token-gatekeeper — Pre-Context Token Gatekeeper.
//!
//! A 4-stage ingestion filter that sits between tools/files/web fetches and an
//! LLM context window:
//!
//! 1. `stage1_sniffer` — magic bytes, NUL bytes, invalid UTF-8, Shannon entropy
//! 2. `stage2_scrubber` — ANSI/CR scrubbing, blob externalization, ignore rules
//! 3. `stage3_circuit_breaker` — token-density circuit breaker
//! 4. `stage4_compactors` — HTML / JSON / CSV / log compactors
//!
//! Also exposes a zero-dependency `#[no_mangle]` linear-memory ABI for WASM hosts
//! (see `pkg/gatekeeper.mjs`).

pub mod sha256;
pub mod sink;
pub mod stage1_sniffer;
pub mod stage2_scrubber;
pub mod stage3_circuit_breaker;
pub mod stage4_compactors;

use sink::{BlobSink, MemorySink};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone)]
pub struct GatekeeperConfig {
    /// Original file name/path, used for ignore rules and format detection.
    pub filename: Option<String>,
    /// Stage 1 entropy hard stop (bits/byte).
    pub entropy_threshold: f64,
    /// Stage 3 minimum bytes/token.
    pub density_threshold: f64,
    /// Apply default ignore rules for known token-sink files.
    pub apply_ignore_rules: bool,
    pub enable_stage4: bool,
}

impl Default for GatekeeperConfig {
    fn default() -> Self {
        GatekeeperConfig {
            filename: None,
            entropy_threshold: 6.0,
            density_threshold: 1.8,
            apply_ignore_rules: true,
            enable_stage4: true,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct GatekeeperStats {
    pub input_bytes: usize,
    pub output_bytes: usize,
    pub input_sha256: String,
    pub entropy: f64,
    pub est_bytes_per_token: f64,
    /// Stage that produced the final output: "passthrough", "ignore", "stage1", "stage2", "stage3", "stage4".
    pub action: String,
    pub stages_applied: Vec<String>,
    pub detail: String,
}

#[derive(Debug, Clone)]
pub struct GatekeeperResult {
    pub output: String,
    pub stats: GatekeeperStats,
}

impl GatekeeperResult {
    pub fn byte_reduction_pct(&self) -> f64 {
        if self.stats.input_bytes == 0 {
            0.0
        } else {
            100.0 * (1.0 - self.stats.output_bytes as f64 / self.stats.input_bytes as f64)
        }
    }
}

/// Run the full pipeline on raw bytes, storing externalized blobs in `sink`.
pub fn process_bytes_with_sink(data: &[u8], cfg: &GatekeeperConfig, sink: &mut dyn BlobSink) -> GatekeeperResult {
    let mut stats = GatekeeperStats {
        input_bytes: data.len(),
        input_sha256: sha256::sha256_hex(data),
        entropy: stage1_sniffer::shannon_entropy(data),
        ..Default::default()
    };
    let fname = cfg.filename.as_deref();

    // Stage 2 (path rules) first: known sinks are skipped without reading content semantics.
    if cfg.apply_ignore_rules {
        if let Some(f) = fname {
            if let Some(rule) = stage2_scrubber::ignore_rule(f) {
                let output = stage2_scrubber::ignored_stub(f, rule, data);
                stats.output_bytes = output.len();
                stats.action = "ignore".into();
                stats.stages_applied.push("stage2:ignore".into());
                stats.detail = rule.into();
                return GatekeeperResult { output, stats };
            }
        }
    }

    // Stage 1
    if let Some(r) = stage1_sniffer::sniff(data, cfg.entropy_threshold) {
        let output = stage1_sniffer::stub(&r, fname);
        stats.output_bytes = output.len();
        stats.action = "stage1".into();
        stats.stages_applied.push(format!("stage1:{}", r.reason));
        stats.detail = r.kind.into();
        return GatekeeperResult { output, stats };
    }

    let text = String::from_utf8_lossy(data).into_owned();

    // Stage 2 (content)
    let (scrubbed, sst) = stage2_scrubber::scrub(&text, sink);
    if sst.changed() {
        stats.stages_applied.push(format!(
            "stage2:scrub(ansi={}, cr={}, externalized={})",
            sst.ansi_stripped,
            sst.cr_collapsed,
            sst.externalized_count()
        ));
        stats.action = "stage2".into();
    }
    let mut current = scrubbed;

    // Stage 4 (content-based lockfile detection): lockfiles are summarised by shape
    // even when no filename is available (stdin) or ignore rules are disabled.
    if cfg.enable_stage4 && current.len() >= 512 {
        if let Some((kind, n)) = stage4_compactors::detect_lockfile(&text) {
            let raw_path = sink.store("lock", data);
            let summary = stage4_compactors::lockfile_summary(kind, n, data, Some(&raw_path));
            if (summary.len() as f64) < 0.8 * current.len() as f64 {
                stats.stages_applied.push("stage4:lockfile".into());
                stats.action = "stage4".into();
                stats.detail = "lockfile".into();
                stats.output_bytes = summary.len();
                return GatekeeperResult { output: summary, stats };
            }
        }
    }

    // Stage 4: compact only if the (scrubbed) content is still large-ish.
    if cfg.enable_stage4 && current.len() >= 512 {
        let raw_path_holder;
        let raw_path = if matches!(stage4_compactors::detect(&current, fname), Some(stage4_compactors::Format::Json) | Some(stage4_compactors::Format::Csv)) {
            let ext = fname.and_then(|f| f.rsplit('.').next()).unwrap_or("txt");
            raw_path_holder = sink.store(ext, text.as_bytes());
            Some(raw_path_holder.as_str())
        } else {
            None
        };
        if let Some((fmt, compacted)) = stage4_compactors::compact(&current, fname, raw_path) {
            // Only accept if it is a meaningful reduction (>= 20%).
            if (compacted.len() as f64) < 0.8 * current.len() as f64 {
                current = compacted;
                stats.stages_applied.push(format!("stage4:{}", fmt.name()));
                stats.action = "stage4".into();
                stats.detail = fmt.name().into();
            }
        }
    }

    // Stage 3
    let (dens, tripped) = stage3_circuit_breaker::check(&current, cfg.density_threshold, sink, fname);
    stats.est_bytes_per_token = dens.bytes_per_token;
    if let Some(sum) = tripped {
        current = sum;
        stats.stages_applied.push("stage3:density".into());
        stats.action = "stage3".into();
    }

    if stats.action.is_empty() {
        stats.action = "passthrough".into();
    }
    stats.output_bytes = current.len();
    GatekeeperResult { output: current, stats }
}

/// Run the full pipeline, keeping externalized blobs in memory (returned via the
/// WASM ABI or discarded).
pub fn process_bytes(data: &[u8], cfg: &GatekeeperConfig) -> GatekeeperResult {
    let mut sink = MemorySink::default();
    process_bytes_with_sink(data, cfg, &mut sink)
}

fn json_escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o
}

pub fn result_to_json(r: &GatekeeperResult) -> String {
    let s = &r.stats;
    format!(
        "{{\"version\":\"{}\",\"action\":\"{}\",\"stages\":[{}],\"detail\":\"{}\",\"input_bytes\":{},\"output_bytes\":{},\"byte_reduction_pct\":{:.2},\"input_sha256\":\"{}\",\"entropy_bits_per_byte\":{:.3},\"estimated_bytes_per_token\":{:.3},\"output\":\"{}\"}}",
        VERSION,
        s.action,
        s.stages_applied.iter().map(|x| format!("\"{}\"", json_escape(x))).collect::<Vec<_>>().join(","),
        json_escape(&s.detail),
        s.input_bytes,
        s.output_bytes,
        r.byte_reduction_pct(),
        s.input_sha256,
        s.entropy,
        s.est_bytes_per_token,
        json_escape(&r.output)
    )
}

// ------------------------------------------------------------ WASM ABI ----
//
// Linear-memory ABI (works on wasm32-unknown-unknown and in any host):
//   gk_alloc(len) -> ptr                 allocate an input buffer
//   gk_dealloc(ptr, len)                 free a buffer returned by gk_alloc
//   gk_process(ptr, len, name_ptr, name_len, flags, threshold_x100) -> out_len
//       flags bit0 = no-ignore, bit1 = disable stage4; threshold_x100 = 0 for default
//   gk_output_ptr() -> ptr               pointer to the UTF-8 output
//
// The host copies input bytes into gk_alloc'd memory, calls gk_process, then reads
// out_len bytes from gk_output_ptr().

thread_local! {
    static OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[no_mangle]
pub extern "C" fn gk_alloc(len: usize) -> *mut u8 {
    let mut v = Vec::<u8>::with_capacity(len.max(1));
    let p = v.as_mut_ptr();
    std::mem::forget(v);
    p
}

/// # Safety
/// `ptr`/`len` must come from `gk_alloc`.
#[no_mangle]
pub unsafe extern "C" fn gk_dealloc(ptr: *mut u8, len: usize) {
    if !ptr.is_null() {
        drop(Vec::from_raw_parts(ptr, 0, len.max(1)));
    }
}

/// # Safety
/// Pointers must reference valid memory of the given lengths.
#[no_mangle]
pub unsafe extern "C" fn gk_process(
    ptr: *const u8,
    len: usize,
    name_ptr: *const u8,
    name_len: usize,
    flags: u32,
    threshold_x100: u32,
) -> usize {
    let data = if ptr.is_null() || len == 0 { &[][..] } else { std::slice::from_raw_parts(ptr, len) };
    let mut cfg = GatekeeperConfig::default();
    if !name_ptr.is_null() && name_len > 0 {
        let n = std::slice::from_raw_parts(name_ptr, name_len);
        cfg.filename = Some(String::from_utf8_lossy(n).into_owned());
    }
    if flags & 1 != 0 {
        cfg.apply_ignore_rules = false;
    }
    if flags & 2 != 0 {
        cfg.enable_stage4 = false;
    }
    if threshold_x100 > 0 {
        cfg.density_threshold = threshold_x100 as f64 / 100.0;
    }
    let mut sink = sink::NullSink;
    let r = process_bytes_with_sink(data, &cfg, &mut sink);
    OUT.with(|o| {
        let mut o = o.borrow_mut();
        *o = r.output.into_bytes();
        o.len()
    })
}

#[no_mangle]
pub extern "C" fn gk_output_ptr() -> *const u8 {
    OUT.with(|o| o.borrow().as_ptr())
}

/// Same as `gk_process` but the output is the JSON stats envelope.
///
/// # Safety
/// Pointers must reference valid memory of the given lengths.
#[no_mangle]
pub unsafe extern "C" fn gk_process_json(
    ptr: *const u8,
    len: usize,
    name_ptr: *const u8,
    name_len: usize,
    flags: u32,
    threshold_x100: u32,
) -> usize {
    let data = if ptr.is_null() || len == 0 { &[][..] } else { std::slice::from_raw_parts(ptr, len) };
    let mut cfg = GatekeeperConfig::default();
    if !name_ptr.is_null() && name_len > 0 {
        cfg.filename = Some(String::from_utf8_lossy(std::slice::from_raw_parts(name_ptr, name_len)).into_owned());
    }
    if flags & 1 != 0 {
        cfg.apply_ignore_rules = false;
    }
    if flags & 2 != 0 {
        cfg.enable_stage4 = false;
    }
    if threshold_x100 > 0 {
        cfg.density_threshold = threshold_x100 as f64 / 100.0;
    }
    let mut sink = sink::NullSink;
    let r = process_bytes_with_sink(data, &cfg, &mut sink);
    let j = result_to_json(&r);
    OUT.with(|o| {
        let mut o = o.borrow_mut();
        *o = j.into_bytes();
        o.len()
    })
}
