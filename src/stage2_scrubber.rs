//! Stage 2 — Deterministic scrubber & blob externalizer.
//!
//! * strips ANSI CSI / OSC / simple escape sequences
//! * collapses `\r` progress-bar redraws to the final frame
//! * externalizes inline `data:*;base64,*` URIs, PEM blocks, notebook base64 image
//!   outputs and long hex blobs (>= 64 hex chars) to disk pointers
//! * default ignore rules for known token-sink files

use crate::sink::BlobSink;
use crate::stage1_sniffer::human_size;

#[derive(Debug, Default, Clone, PartialEq)]
pub struct ScrubStats {
    pub ansi_stripped: usize,
    pub cr_collapsed: usize,
    pub data_uris: usize,
    pub pem_blocks: usize,
    pub notebook_images: usize,
    pub hex_blobs: usize,
    /// Number of consecutive hex runs collapsed into one `hex-list` pointer.
    pub hex_lists: usize,
    pub externalized_bytes: usize,
}

impl ScrubStats {
    pub fn externalized_count(&self) -> usize {
        self.data_uris + self.pem_blocks + self.notebook_images + self.hex_blobs
    }
    pub fn changed(&self) -> bool {
        self.ansi_stripped > 0 || self.cr_collapsed > 0 || self.externalized_count() > 0
    }
}

/// Known token-sink path rules. Returns the matching rule, if any.
pub fn ignore_rule(path: &str) -> Option<&'static str> {
    let p = path.replace('\\', "/");
    let base = p.rsplit('/').next().unwrap_or(&p);
    for dir in ["node_modules", "dist"] {
        let needle = format!("/{}/", dir);
        if p.contains(&needle) || p.starts_with(&format!("{}/", dir)) {
            return Some(if dir == "node_modules" { "node_modules/" } else { "dist/" });
        }
    }
    if base.ends_with(".min.js") {
        return Some("*.min.js");
    }
    if base.ends_with(".min.css") {
        return Some("*.min.css");
    }
    if base.ends_with(".map") {
        return Some("*.map");
    }
    const NAMES: &[&str] = &[
        "package-lock.json",
        "yarn.lock",
        "pnpm-lock.yaml",
        "Cargo.lock",
        "poetry.lock",
        "lake-manifest.json",
        "composer.lock",
        "Pipfile.lock",
        "uv.lock",
        "Gemfile.lock",
        "go.sum",
    ];
    NAMES.iter().copied().find(|n| *n == base)
}

pub fn ignored_stub(path: &str, rule: &str, data: &[u8]) -> String {
    format!(
        "[token-gatekeeper stage2: ignored known token sink ({})]\nfile: {}  size: {} ({} bytes)\nsha256: {}  (pass --no-ignore to process it anyway)\n",
        rule,
        path,
        human_size(data.len()),
        data.len(),
        crate::sha256::sha256_hex(data)
    )
}

fn is_hex(b: u8) -> bool {
    b.is_ascii_hexdigit()
}
fn is_b64(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'+' || b == b'/' || b == b'=' || b == b'-' || b == b'_'
}
fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Decode standard/URL-safe base64 (whitespace ignored). Returns None on invalid input.
pub fn b64_decode(s: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let mut buf = 0u32;
    let mut bits = 0u32;
    for &c in s {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            b'\n' | b'\r' | b' ' | b'\t' => continue,
            _ => return None,
        } as u32;
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
        }
    }
    Some(out)
}

fn ext_for_mime(mime: &str) -> &'static str {
    match mime {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/svg+xml" => "svg",
        "font/woff" | "application/font-woff" => "woff",
        "font/woff2" => "woff2",
        "font/ttf" | "application/x-font-ttf" => "ttf",
        "application/pdf" => "pdf",
        "application/json" => "json",
        "text/plain" => "txt",
        "application/wasm" => "wasm",
        _ => "bin",
    }
}

fn pointer(kind: &str, bytes: usize, path: &str) -> String {
    format!("[externalized: {}, {} -> {}]", kind, human_size(bytes), path)
}

/// Strip ANSI escape sequences. Returns (clean, count).
pub fn strip_ansi(s: &str) -> (String, usize) {
    if !s.as_bytes().contains(&0x1b) {
        return (s.to_string(), 0);
    }
    let b = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    let mut n = 0;
    while i < b.len() {
        if b[i] == 0x1b && i + 1 < b.len() {
            let c = b[i + 1];
            if c == b'[' {
                // CSI: ESC [ params (0x30-0x3f) intermediates (0x20-0x2f) final (0x40-0x7e)
                let mut j = i + 2;
                while j < b.len() && (0x20..=0x3f).contains(&b[j]) {
                    j += 1;
                }
                if j < b.len() && (0x40..=0x7e).contains(&b[j]) {
                    j += 1;
                }
                i = j;
                n += 1;
                continue;
            } else if c == b']' || c == b'P' || c == b'X' || c == b'^' || c == b'_' {
                // OSC/DCS/SOS/PM/APC: terminated by BEL or ST (ESC \)
                let mut j = i + 2;
                while j < b.len() {
                    if b[j] == 0x07 {
                        j += 1;
                        break;
                    }
                    if b[j] == 0x1b && j + 1 < b.len() && b[j + 1] == b'\\' {
                        j += 2;
                        break;
                    }
                    j += 1;
                }
                i = j;
                n += 1;
                continue;
            } else if (0x40..=0x5f).contains(&c) && c != b'[' {
                i += 2;
                n += 1;
                continue;
            } else if (0x20..=0x2f).contains(&c) {
                // e.g. ESC ( B charset selection
                let mut j = i + 1;
                while j < b.len() && (0x20..=0x2f).contains(&b[j]) {
                    j += 1;
                }
                if j < b.len() {
                    j += 1;
                }
                i = j;
                n += 1;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    (String::from_utf8_lossy(&out).into_owned(), n)
}

/// Collapse carriage-return progress redraws: within each line, keep only the text
/// after the last `\r` (CRLF line endings are normalised to LF).
pub fn collapse_cr(s: &str) -> (String, usize) {
    if !s.contains('\r') {
        return (s.to_string(), 0);
    }
    let mut out = String::with_capacity(s.len());
    let mut collapsed = 0;
    let bytes = s.as_bytes();
    let mut start = 0;
    let mut i = 0;
    while i <= bytes.len() {
        if i == bytes.len() || bytes[i] == b'\n' {
            let mut line = &s[start..i];
            let had_nl = i < bytes.len();
            if let Some(stripped) = line.strip_suffix('\r') {
                line = stripped; // CRLF
            }
            if line.contains('\r') {
                collapsed += line.matches('\r').count();
                line = line.rsplit('\r').next().unwrap_or("");
            }
            out.push_str(line);
            if had_nl {
                out.push('\n');
            }
            start = i + 1;
        }
        i += 1;
    }
    (out, collapsed)
}

/// Bytes allowed between members of a consecutive hex run: whitespace, ASCII
/// punctuation, and simple markup tags (`<li>`, `</li>`, `<code>`, ...).
fn skip_hex_separator(b: &[u8], mut k: usize) -> usize {
    while k < b.len() {
        let c = b[k];
        if c.is_ascii_whitespace() {
            k += 1;
        } else if c == b'<' {
            let mut e = k + 1;
            while e < b.len() && b[e] != b'>' && b[e] != b'<' && b[e] != b'\n' && e - k < 200 {
                e += 1;
            }
            if e < b.len() && b[e] == b'>' {
                k = e + 1;
            } else {
                k += 1;
            }
        } else if c.is_ascii_punctuation() {
            k += 1;
        } else {
            break;
        }
    }
    k
}

/// Starting from `j` (end of the first hex blob), extend over following hex blobs
/// (>= 64 hex chars each) separated only by separators. Returns (end of last blob, count including first).
fn hex_run_end(b: &[u8], j: usize) -> Option<(usize, usize)> {
    let mut count = 1;
    let mut end = j;
    loop {
        let k = skip_hex_separator(b, end);
        if k >= b.len() || !is_hex(b[k]) {
            break;
        }
        let mut e = k;
        while e < b.len() && is_hex(b[e]) {
            e += 1;
        }
        let bounded = e == b.len() || !is_word(b[e]);
        if !(bounded && e - k >= 64) {
            break;
        }
        count += 1;
        end = e;
    }
    Some((end, count))
}

/// Externalize embedded blobs. Operates on bytes-as-UTF8 text.
pub fn externalize(s: &str, sink: &mut dyn BlobSink, st: &mut ScrubStats) -> String {
    let b = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    let notebook = s.contains("\"image/png\"") || s.contains("\"image/jpeg\"");
    while i < b.len() {
        // --- data URI ---
        if b[i] == b'd' && b[i..].starts_with(b"data:") && (i == 0 || !is_word(b[i - 1])) {
            if let Some((end, mime, payload_start)) = parse_data_uri(b, i) {
                let payload = &b[payload_start..end];
                if payload.len() >= 64 {
                    let decoded = b64_decode(payload).unwrap_or_else(|| payload.to_vec());
                    let ext = ext_for_mime(&mime);
                    let path = sink.store(ext, &decoded);
                    st.data_uris += 1;
                    st.externalized_bytes += payload.len();
                    out.extend_from_slice(pointer(&format!("data:{}", mime), decoded.len(), &path).as_bytes());
                    i = end;
                    continue;
                }
            }
        }
        // --- PEM block ---
        if b[i] == b'-' && b[i..].starts_with(b"-----BEGIN ") && (i == 0 || b[i - 1] == b'\n') {
            if let Some(label_end) = find(b, i + 11, b"-----") {
                let label = String::from_utf8_lossy(&b[i + 11..label_end]).into_owned();
                let end_marker = format!("-----END {}-----", label);
                if let Some(e) = find(b, label_end, end_marker.as_bytes()) {
                    let end = e + end_marker.len();
                    let block = &b[i..end];
                    let path = sink.store("pem", block);
                    st.pem_blocks += 1;
                    st.externalized_bytes += block.len();
                    out.extend_from_slice(
                        pointer(&format!("pem {}", label.to_ascii_lowercase()), block.len(), &path).as_bytes(),
                    );
                    i = end;
                    continue;
                }
            }
        }
        // --- notebook base64 image output: "image/png": "<base64...>" ---
        if notebook && b[i] == b'"' && (b[i..].starts_with(b"\"image/png\"") || b[i..].starts_with(b"\"image/jpeg\"")) {
            let mime = if b[i..].starts_with(b"\"image/png\"") { "image/png" } else { "image/jpeg" };
            let mut j = i + mime.len() + 2;
            while j < b.len() && (b[j] as char).is_whitespace() {
                j += 1;
            }
            if j < b.len() && b[j] == b':' {
                j += 1;
                while j < b.len() && (b[j] as char).is_whitespace() {
                    j += 1;
                }
                if j < b.len() && b[j] == b'"' {
                    let ps = j + 1;
                    let mut pe = ps;
                    while pe < b.len() && (is_b64(b[pe]) || b[pe] == b'\\' || b[pe] == b'\n') {
                        pe += 1;
                    }
                    if pe < b.len() && b[pe] == b'"' && pe - ps >= 64 {
                        let cleaned: Vec<u8> = b[ps..pe].iter().copied().filter(|&c| is_b64(c)).collect();
                        let decoded = b64_decode(&cleaned).unwrap_or(cleaned);
                        let path = sink.store(ext_for_mime(mime), &decoded);
                        st.notebook_images += 1;
                        st.externalized_bytes += pe - ps;
                        out.extend_from_slice(&b[i..ps]);
                        out.extend_from_slice(pointer(&format!("ipynb {}", mime), decoded.len(), &path).as_bytes());
                        i = pe;
                        continue;
                    }
                }
            }
        }
        // --- long hex blob (>= 64 hex chars, bounded by non-word chars) ---
        if is_hex(b[i]) && (i == 0 || !is_word(b[i - 1])) {
            let mut j = i;
            while j < b.len() && is_hex(b[j]) {
                j += 1;
            }
            let bounded = j == b.len() || !is_word(b[j]);
            if bounded && j - i >= 64 {
                // --- consecutive run of >= 3 hex blobs separated only by whitespace/tags/punctuation ---
                if let Some((run_end, count)) = hex_run_end(b, j) {
                    if count >= 3 {
                        let span = &b[i..run_end];
                        let path = sink.store("hexlist", span);
                        st.hex_blobs += count;
                        st.hex_lists += 1;
                        st.externalized_bytes += span.len();
                        out.extend_from_slice(
                            pointer(&format!("hex-list ({} hashes)", count), span.len(), &path).as_bytes(),
                        );
                        i = run_end;
                        continue;
                    }
                }
                let blob = &b[i..j];
                let path = sink.store("hex", blob);
                st.hex_blobs += 1;
                st.externalized_bytes += blob.len();
                out.extend_from_slice(pointer(&format!("hex {} chars", j - i), blob.len(), &path).as_bytes());
                i = j;
                continue;
            }
            // copy the whole run to avoid rescanning
            out.extend_from_slice(&b[i..j]);
            i = j;
            continue;
        }
        // copy one UTF-8 char
        let len = utf8_len(b[i]);
        let end = (i + len).min(b.len());
        out.extend_from_slice(&b[i..end]);
        i = end;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn utf8_len(c: u8) -> usize {
    if c < 0x80 {
        1
    } else if c >> 5 == 0b110 {
        2
    } else if c >> 4 == 0b1110 {
        3
    } else if c >> 3 == 0b11110 {
        4
    } else {
        1
    }
}

fn find(hay: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    if from >= hay.len() {
        return None;
    }
    hay[from..].windows(needle.len()).position(|w| w == needle).map(|p| p + from)
}

/// Parse `data:[<mime>][;params];base64,<payload>`. Returns (end, mime, payload_start).
fn parse_data_uri(b: &[u8], i: usize) -> Option<(usize, String, usize)> {
    let mut j = i + 5;
    let hdr_start = j;
    while j < b.len() && b[j] != b',' && j - i < 200 {
        let c = b[j];
        if !(c.is_ascii_alphanumeric() || b"/+;=.:-_ ".contains(&c)) {
            return None;
        }
        j += 1;
    }
    if j >= b.len() || b[j] != b',' {
        return None;
    }
    let header = String::from_utf8_lossy(&b[hdr_start..j]).to_ascii_lowercase();
    if !header.split(';').any(|p| p.trim() == "base64") {
        return None;
    }
    let mime = header.split(';').next().unwrap_or("").trim().to_string();
    let mime = if mime.is_empty() { "text/plain".to_string() } else { mime };
    let ps = j + 1;
    let mut pe = ps;
    while pe < b.len() && is_b64(b[pe]) {
        pe += 1;
    }
    Some((pe, mime, ps))
}

/// Full stage 2.
pub fn scrub(s: &str, sink: &mut dyn BlobSink) -> (String, ScrubStats) {
    let mut st = ScrubStats::default();
    let (a, n) = strip_ansi(s);
    st.ansi_stripped = n;
    let (c, m) = collapse_cr(&a);
    st.cr_collapsed = m;
    let e = externalize(&c, sink, &mut st);
    (e, st)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sink::MemorySink;

    #[test]
    fn ansi_and_cr() {
        let (s, n) = strip_ansi("\x1b[38;2;255;0;0mred\x1b[0m \x1b]8;;http://x\x07link\x1b]8;;\x07");
        assert_eq!(s, "red link");
        assert_eq!(n, 4);
        let (c, k) = collapse_cr(" 10%\r 50%\r100% done\r\nnext\r\n");
        assert_eq!(c, "100% done\nnext\n");
        assert_eq!(k, 2);
    }

    #[test]
    fn base64_roundtrip() {
        assert_eq!(b64_decode(b"aGVsbG8gd29ybGQ=").unwrap(), b"hello world");
    }

    #[test]
    fn externalizes_blobs() {
        let mut sink = MemorySink::default();
        let png = "iVBORw0KGgoAAAANSUhEUg".repeat(6);
        let hex = "a".repeat(64);
        let input = format!(
            "img <img src=\"data:image/png;base64,{}\">\n-----BEGIN CERTIFICATE-----\nQUJD\n-----END CERTIFICATE-----\nhash {}\nshort deadbeef\n",
            png, hex
        );
        let (out, st) = scrub(&input, &mut sink);
        assert_eq!(st.data_uris, 1);
        assert_eq!(st.pem_blocks, 1);
        assert_eq!(st.hex_blobs, 1);
        assert!(out.contains("[externalized: data:image/png"));
        assert!(out.contains("[externalized: pem certificate"));
        assert!(out.contains("short deadbeef"));
        assert!(!out.contains(&hex));
    }

    #[test]
    fn batches_consecutive_hex_runs() {
        let mut sink = MemorySink::default();
        let h = |c: char| c.to_string().repeat(64);
        let input = format!(
            "<h2>digests</h2>
<pre>
{}
{}
{}
{}
</pre>
<p>single {}</p>\n<p>pair of digests below</p>
<ul>
<li>{}</li>
<li>{}</li>
</ul>
",
            h('a'), h('b'), h('c'), h('d'), h('e'), h('1'), h('2')
        );
        let (out, st) = scrub(&input, &mut sink);
        assert_eq!(st.hex_lists, 1);
        assert_eq!(st.hex_blobs, 4 + 1 + 2);
        assert_eq!(out.matches("[externalized: hex-list (4 hashes)").count(), 1);
        // isolated blob and a run of only 2 keep the per-blob pointer
        assert_eq!(out.matches("[externalized: hex 64 chars").count(), 3);
        assert!(!out.contains(&h('a')));
        assert!(out.contains("</pre>"));
    }

    #[test]
    fn batches_hex_runs_in_list_items() {
        let mut sink = MemorySink::default();
        let input: String = (0..5).map(|n| format!("<li><code>{:064x}</code></li>
", 0xabcdef01u64 + n)).collect();
        let (out, st) = scrub(&input, &mut sink);
        assert_eq!(st.hex_lists, 1);
        assert!(out.starts_with("<li><code>[externalized: hex-list (5 hashes)"), "{}", out);
        assert!(out.trim_end().ends_with("</li>"), "{}", out);
    }

    #[test]
    fn ignore_rules() {
        assert_eq!(ignore_rule("a/b/package-lock.json"), Some("package-lock.json"));
        assert_eq!(ignore_rule("Cargo.lock"), Some("Cargo.lock"));
        assert_eq!(ignore_rule("app.min.js"), Some("*.min.js"));
        assert_eq!(ignore_rule("x/bundle.js.map"), Some("*.map"));
        assert_eq!(ignore_rule("node_modules/x/index.js"), Some("node_modules/"));
        assert_eq!(ignore_rule("src/main.rs"), None);
    }
}
