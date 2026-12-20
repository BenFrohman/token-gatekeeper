//! Stage 1 — Magic-byte & entropy sniffer.
//!
//! Hard stop before tokenization: compressed, binary, database, executable and
//! WASM payloads are replaced by a 3-line metadata stub (type, size, SHA-256, entropy).

use crate::sha256::sha256_hex;

#[derive(Debug, Clone, PartialEq)]
pub struct SniffResult {
    pub kind: &'static str,
    pub reason: &'static str,
    pub size: usize,
    pub sha256: String,
    pub entropy: f64,
}

/// Shannon entropy in bits per byte (0.0 ..= 8.0).
pub fn shannon_entropy(data: &[u8]) -> f64 {
    if data.is_empty() {
        return 0.0;
    }
    let mut counts = [0usize; 256];
    for &b in data {
        counts[b as usize] += 1;
    }
    let n = data.len() as f64;
    let mut h = 0.0;
    for &c in counts.iter() {
        if c > 0 {
            let p = c as f64 / n;
            h -= p * p.log2();
        }
    }
    h
}

fn starts(data: &[u8], magic: &[u8]) -> bool {
    data.len() >= magic.len() && &data[..magic.len()] == magic
}

/// Detect a known binary container from its leading magic bytes.
pub fn magic_type(d: &[u8]) -> Option<&'static str> {
    const SIGS: &[(&[u8], &str)] = &[
        (&[0x1f, 0x8b], "gzip"),
        (&[0x28, 0xb5, 0x2f, 0xfd], "zstd"),
        (&[0x04, 0x22, 0x4d, 0x18], "lz4"),
        (b"BZh", "bzip2"),
        (&[0xfd, b'7', b'z', b'X', b'Z', 0x00], "xz"),
        (&[0x37, 0x7a, 0xbc, 0xaf, 0x27, 0x1c], "7z"),
        (&[0x50, 0x4b, 0x03, 0x04], "zip"),
        (&[0x50, 0x4b, 0x05, 0x06], "zip"),
        (&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a], "png"),
        (&[0xff, 0xd8, 0xff], "jpeg"),
        (b"GIF87a", "gif"),
        (b"GIF89a", "gif"),
        (b"%PDF-", "pdf"),
        (&[0x00, b'a', b's', b'm'], "wasm"),
        (b"SQLite format 3\0", "sqlite"),
        (&[0x7f, b'E', b'L', b'F'], "elf"),
        (b"PAR1", "parquet"),
        (b"\x93NUMPY", "npy"),
        (b"OggS", "ogg"),
        (b"fLaC", "flac"),
        (b"ID3", "mp3"),
        (&[0xca, 0xfe, 0xba, 0xbe], "java-class/mach-o-fat"),
    ];
    for (m, name) in SIGS {
        if starts(d, m) {
            return Some(name);
        }
    }
    if starts(d, b"RIFF") && d.len() >= 12 && &d[8..12] == b"WEBP" {
        return Some("webp");
    }
    if d.len() >= 12 && &d[4..8] == b"ftyp" {
        return Some("mp4/iso-bmff");
    }
    if d.len() >= 262 && &d[257..262] == b"ustar" {
        return Some("tar");
    }
    if d.len() >= 4 && d[0] == 0x03 && d[1] == 0xf3 && (d[2] == 0x0d || d[2] == 0x0c) {
        return Some("pyc");
    }
    None
}

/// Fraction of bytes that are printable ASCII, common whitespace, or UTF-8 non-ASCII.
pub fn text_like_ratio(data: &[u8]) -> f64 {
    if data.is_empty() {
        return 1.0;
    }
    let ok = data.iter().filter(|&&b| matches!(b, b'\n' | b'\r' | b'\t' | 0x20..=0x7e | 0x80..=0xff)).count();
    ok as f64 / data.len() as f64
}

/// Run stage 1. `entropy_threshold` is the hard-stop entropy (default 6.0 bits/byte),
/// only applied to inputs of at least 256 bytes (tiny inputs have unstable entropy).
pub fn sniff(data: &[u8], entropy_threshold: f64) -> Option<SniffResult> {
    let entropy = shannon_entropy(data);
    let mk = |kind: &'static str, reason: &'static str| {
        Some(SniffResult { kind, reason, size: data.len(), sha256: sha256_hex(data), entropy })
    };
    if let Some(kind) = magic_type(data) {
        return mk(kind, "magic-bytes");
    }
    if data.contains(&0) {
        return mk("binary (NUL bytes)", "null-byte");
    }
    if let Err(e) = std::str::from_utf8(data) {
        // Tolerate only a truncated multi-byte sequence at the very end of the buffer.
        let truncated_tail = e.error_len().is_none() && data.len() - e.valid_up_to() <= 3;
        if !truncated_tail {
            return mk("binary (invalid UTF-8)", "invalid-utf8");
        }
    }
    // Entropy hard stop applies to non-text-like payloads only. Text dominated by
    // base64/hex blobs is valid, printable UTF-8 and is handled by stage 2 instead.
    if data.len() >= 256 && entropy > entropy_threshold && text_like_ratio(data) < 0.95 {
        return mk("high-entropy data", "entropy");
    }
    None
}

/// Human-readable size.
pub fn human_size(n: usize) -> String {
    if n < 1024 {
        format!("{} B", n)
    } else if n < 1024 * 1024 {
        format!("{:.1} KB", n as f64 / 1024.0)
    } else {
        format!("{:.1} MB", n as f64 / (1024.0 * 1024.0))
    }
}

pub fn stub(r: &SniffResult, filename: Option<&str>) -> String {
    let name = filename.map(|f| format!(" file={}", f)).unwrap_or_default();
    format!(
        concat!("[token-gatekeeper stage1: binary/compressed payload withheld from context]\n", "type: {} ({}){}  size: {} ({} bytes)\n", "sha256: {}  entropy: {:.2} bits/byte\n"),
        r.kind, r.reason, name, human_size(r.size), r.size, r.sha256, r.entropy
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detects_magic() {
        assert_eq!(magic_type(&[0x1f, 0x8b, 8, 0]), Some("gzip"));
        assert_eq!(magic_type(&[0, b'a', b's', b'm', 1, 0, 0, 0]), Some("wasm"));
        assert_eq!(magic_type(b"%PDF-1.7"), Some("pdf"));
        assert_eq!(magic_type(b"SQLite format 3\0abc"), Some("sqlite"));
        assert_eq!(magic_type(&[0x7f, b'E', b'L', b'F']), Some("elf"));
        assert_eq!(magic_type(b"hello world"), None);
    }
    #[test]
    fn entropy_bounds() {
        assert!(shannon_entropy(&[7u8; 100]) < 0.001);
        let all: Vec<u8> = (0..=255u8).cycle().take(4096).collect();
        assert!((shannon_entropy(&all) - 8.0).abs() < 1e-9);
    }
    #[test]
    fn text_passes_binary_stops() {
        let text = "The quick brown fox jumps over the lazy dog.\n".repeat(40);
        assert!(sniff(text.as_bytes(), 6.0).is_none());
        assert!(sniff(b"abc\0def", 6.0).is_some());
        assert_eq!(sniff(&[0xff, 0xfe, 0x41, 0xc3, 0x28, 0xa0, 0xa1], 6.0).unwrap().reason, "invalid-utf8");
    }
}
