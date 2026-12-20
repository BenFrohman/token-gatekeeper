//! Stage 3 — Token-density circuit breaker.
//!
//! Estimates bytes-per-token with a deterministic heuristic (no tokenizer needed,
//! so it also runs inside WASM). Healthy English/code sits around 3.5–4 B/tok.
//! Below the threshold (default 1.8 B/tok) the raw payload is saved to disk and
//! replaced by a compact structural summary + path.

use crate::sink::BlobSink;
use crate::stage1_sniffer::human_size;

#[derive(Debug, Clone, Default)]
pub struct DensityReport {
    pub bytes: usize,
    pub chars: usize,
    pub est_tokens: f64,
    pub bytes_per_token: f64,
    pub non_ascii_ratio: f64,
    pub exotic_chars: usize,
    pub digit_punct_ratio: f64,
    pub max_line_len: usize,
    pub lines: usize,
}

fn is_combining(c: u32) -> bool {
    (0x0300..=0x036F).contains(&c)
        || (0x0483..=0x0489).contains(&c)
        || (0x0591..=0x05BD).contains(&c)
        || (0x0610..=0x061A).contains(&c)
        || (0x064B..=0x065F).contains(&c)
        || (0x1AB0..=0x1AFF).contains(&c)
        || (0x1DC0..=0x1DFF).contains(&c)
        || (0x20D0..=0x20FF).contains(&c)
        || (0xFE20..=0xFE2F).contains(&c)
}

/// Characters that BPE vocabularies almost never merge (byte-fallback territory).
fn is_exotic(c: u32) -> bool {
    (0x2800..=0x28FF).contains(&c)        // Braille patterns
        || (0xE000..=0xF8FF).contains(&c)  // Private Use Area
        || (0xF0000..=0x10FFFD).contains(&c) // Supplementary PUA
        || (0x1D400..=0x1D7FF).contains(&c) // Mathematical alphanumeric symbols
        || (0x2500..=0x257F).contains(&c)  // Box drawing
        || (0x2580..=0x259F).contains(&c)  // Block elements
        || (0x25A0..=0x25FF).contains(&c)  // Geometric shapes
        || c == 0x200D                     // ZWJ
        || c == 0x200B || c == 0x200C || c == 0xFEFF // zero-width space/non-joiner/BOM
        || (0x202A..=0x202E).contains(&c)  // bidi overrides
        || (0x2066..=0x2069).contains(&c)
        || (0xFE00..=0xFE0F).contains(&c)  // variation selectors
        || (0x1F3FB..=0x1F3FF).contains(&c) // emoji skin-tone modifiers
        || (0xE0020..=0xE007F).contains(&c) // tag characters
        || is_combining(c)
}

fn is_emoji(c: u32) -> bool {
    (0x1F000..=0x1FAFF).contains(&c) || (0x2600..=0x27BF).contains(&c) || (0x1F1E6..=0x1F1FF).contains(&c)
}

fn utf8_len_of(c: char) -> f64 {
    c.len_utf8() as f64
}

/// Estimate token count and density.
pub fn analyze(s: &str) -> DensityReport {
    let bytes = s.len();
    let mut r = DensityReport { bytes, ..Default::default() };
    if bytes == 0 {
        r.bytes_per_token = 4.0;
        return r;
    }
    let mut tokens = 0.0f64;
    let mut word_run = 0usize; // consecutive ASCII letters
    let mut digit_run = 0usize;
    let mut non_ascii_bytes = 0usize;
    let mut digit_punct = 0usize;
    let mut ascii_alnum_or_space = 0usize;
    let mut cur_line = 0usize;
    let mut lines = 1usize;
    let mut prev_was_letter = false;

    let flush_word = |run: &mut usize, tokens: &mut f64| {
        if *run > 0 {
            // BPE merges common words: ~4.3 letters per token on average.
            *tokens += (*run as f64 / 4.3).max(0.5).min(*run as f64);
            *run = 0;
        }
    };
    let flush_digits = |run: &mut usize, tokens: &mut f64| {
        if *run > 0 {
            // cl100k/o200k split digit runs into groups of up to 3.
            *tokens += (*run as f64 / 3.0).ceil();
            *run = 0;
        }
    };

    for c in s.chars() {
        r.chars += 1;
        let u = c as u32;
        if c == '\n' {
            lines += 1;
            r.max_line_len = r.max_line_len.max(cur_line);
            cur_line = 0;
        } else {
            cur_line += 1;
        }
        if c.is_ascii() {
            if c.is_ascii_alphabetic() {
                flush_digits(&mut digit_run, &mut tokens);
                // camelCase / identifier boundaries cost a little
                if c.is_ascii_uppercase() && prev_was_letter && word_run > 0 {
                    // no-op: keep run
                }
                word_run += 1;
                ascii_alnum_or_space += 1;
                prev_was_letter = true;
                continue;
            }
            prev_was_letter = false;
            flush_word(&mut word_run, &mut tokens);
            if c.is_ascii_digit() {
                digit_run += 1;
                digit_punct += 1;
                continue;
            }
            flush_digits(&mut digit_run, &mut tokens);
            if c == ' ' || c == '\n' || c == '\t' || c == '\r' {
                ascii_alnum_or_space += 1;
                tokens += 0.3;
            } else {
                digit_punct += 1;
                tokens += 0.8;
            }
            continue;
        }
        prev_was_letter = false;
        flush_word(&mut word_run, &mut tokens);
        flush_digits(&mut digit_run, &mut tokens);
        non_ascii_bytes += c.len_utf8();
        if is_exotic(u) {
            r.exotic_chars += 1;
            // byte-fallback: ~1 token per UTF-8 byte, often more for rare planes
            tokens += utf8_len_of(c).max(1.0) * if c.len_utf8() == 4 { 1.25 } else { 1.0 };
        } else if is_emoji(u) {
            tokens += 2.5;
        } else if u >= 0x2E80 {
            // CJK etc.: roughly 1 token per char
            tokens += 1.0;
        } else {
            // Latin-1 letters, common symbols
            tokens += 0.8;
        }
    }
    flush_word(&mut word_run, &mut tokens);
    flush_digits(&mut digit_run, &mut tokens);
    r.max_line_len = r.max_line_len.max(cur_line);
    r.lines = lines;

    // Extreme single-line length (minified bundles) destroys merges and line-based reading.
    if r.max_line_len > 1000 {
        let avg_line = bytes as f64 / lines as f64;
        if avg_line > 500.0 {
            tokens *= 1.25;
        }
    }
    // High digit/punctuation density degrades merges.
    let total = r.chars.max(1) as f64;
    r.digit_punct_ratio = digit_punct as f64 / total;
    if r.digit_punct_ratio > 0.35 {
        tokens *= 1.0 + (r.digit_punct_ratio - 0.35) * 1.5;
    }
    let _ = ascii_alnum_or_space;
    r.non_ascii_ratio = non_ascii_bytes as f64 / bytes as f64;
    r.est_tokens = tokens.max(1.0);
    r.bytes_per_token = bytes as f64 / r.est_tokens;
    r
}

fn classify(s: &str, r: &DensityReport) -> &'static str {
    if r.exotic_chars * 4 > r.chars {
        "byte-fallback unicode (PUA/Braille/combining/ZWJ/box-drawing)"
    } else if s.contains("mappings") && s.contains("\"sources\"") {
        "source map (VLQ mappings)"
    } else if r.max_line_len > 2000 && s.contains("<svg") {
        "SVG / vector path coordinate soup"
    } else if r.max_line_len > 2000 {
        "minified/bundled or single-line content"
    } else if r.digit_punct_ratio > 0.35 {
        "numeric/punctuation-dense data"
    } else if r.non_ascii_ratio > 0.5 {
        "non-ASCII heavy text"
    } else {
        "low token-density content"
    }
}

/// Structural summary returned instead of the raw payload.
pub fn summary(s: &str, r: &DensityReport, path: &str, filename: Option<&str>) -> String {
    let name = filename.map(|f| format!(" file={}", f)).unwrap_or_default();
    let mut hist: Vec<(&str, usize)> = Vec::new();
    let mut ascii = 0;
    let mut braille = 0;
    let mut pua = 0;
    let mut combining = 0;
    let mut emoji = 0;
    let mut other = 0;
    for c in s.chars() {
        let u = c as u32;
        if c.is_ascii() {
            ascii += 1;
        } else if (0x2800..=0x28FF).contains(&u) {
            braille += 1;
        } else if (0xE000..=0xF8FF).contains(&u) || (0xF0000..=0x10FFFD).contains(&u) {
            pua += 1;
        } else if is_combining(u) {
            combining += 1;
        } else if is_emoji(u) || u == 0x200D {
            emoji += 1;
        } else {
            other += 1;
        }
    }
    for (k, v) in [("ascii", ascii), ("braille", braille), ("pua", pua), ("combining", combining), ("emoji/zwj", emoji), ("other-non-ascii", other)] {
        if v > 0 {
            hist.push((k, v));
        }
    }
    let hist_s = hist.iter().map(|(k, v)| format!("{}={}", k, v)).collect::<Vec<_>>().join(" ");
    // Short preview: only printable ASCII, capped.
    let preview: String = s.chars().filter(|c| c.is_ascii_graphic() || *c == ' ').take(80).collect();
    format!(
        "[token-gatekeeper stage3: token-density circuit breaker tripped]\nkind: {}{}  size: {} ({} bytes, {} chars, {} lines)\nestimated density: {:.2} B/token  non-ascii bytes: {:.0}%  max line: {}  chars: {}\nraw payload saved -> {}  (query it with rg/jq/python instead of reading it)\nascii preview: {}\n",
        classify(s, r),
        name,
        human_size(r.bytes),
        r.bytes,
        r.chars,
        r.lines,
        r.bytes_per_token,
        r.non_ascii_ratio * 100.0,
        r.max_line_len,
        hist_s,
        path,
        preview
    )
}

/// Run stage 3. Returns Some(summary) if tripped.
pub fn check(s: &str, threshold: f64, sink: &mut dyn BlobSink, filename: Option<&str>) -> (DensityReport, Option<String>) {
    let r = analyze(s);
    // Structural rule: a handful of extremely long lines (minified bundles, SVG path
    // soup, single-line JSON dumps) is unreadable line-by-line even at moderate density.
    let avg_line = r.bytes as f64 / r.lines.max(1) as f64;
    let long_line_sink = r.bytes >= 4096 && r.max_line_len > 5000 && avg_line > 2000.0;
    if r.bytes >= 64 && (r.bytes_per_token < threshold || long_line_sink) {
        let ext = filename.and_then(|f| f.rsplit('.').next()).filter(|e| e.len() <= 8 && !e.contains('/')).unwrap_or("txt");
        let path = sink.store(ext, s.as_bytes());
        let sum = summary(s, &r, &path, filename);
        (r, Some(sum))
    } else {
        (r, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sink::MemorySink;

    #[test]
    fn healthy_text_is_dense() {
        let t = "The gatekeeper sits between tools and the model's context window. It keeps token sinks out.\n".repeat(20);
        let r = analyze(&t);
        assert!(r.bytes_per_token > 3.0, "{}", r.bytes_per_token);
    }

    #[test]
    fn braille_pua_trips() {
        let t: String = (0..400).map(|i| char::from_u32(0x2800 + (i % 256)).unwrap()).collect();
        let mut sink = MemorySink::default();
        let (r, s) = check(&t, 1.8, &mut sink, Some("art.txt"));
        assert!(r.bytes_per_token < 1.8);
        assert!(s.unwrap().contains("circuit breaker tripped"));
    }
}
