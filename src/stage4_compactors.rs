//! Stage 4 — Format-aware compactors.
//!
//! * HTML  -> clean text / DOM skeleton (scripts, styles, SVG, comments, tracking attrs removed)
//! * JSON  -> schema + top-level keys + array counts (OpenAPI-aware)
//! * logs  -> repeated lines deduplicated with repeat counts
//! * CSV   -> headers, row count, inferred column types, first 3 sample rows
//!
//! A compaction is only used when it actually shrinks the text.

use std::collections::BTreeMap;
use crate::stage1_sniffer::human_size;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Html,
    Json,
    Csv,
    Log,
}

impl Format {
    pub fn name(&self) -> &'static str {
        match self {
            Format::Html => "html",
            Format::Json => "json",
            Format::Csv => "csv",
            Format::Log => "log",
        }
    }
}

fn ext_of(filename: Option<&str>) -> String {
    filename
        .map(|f| f.rsplit('/').next().unwrap_or(f))
        .and_then(|b| b.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()))
        .unwrap_or_default()
}

/// Detect the content format from filename and content.
pub fn detect(s: &str, filename: Option<&str>) -> Option<Format> {
    let ext = ext_of(filename);
    let t = s.trim_start();
    let lower_head: String = t.chars().take(512).collect::<String>().to_ascii_lowercase();
    if matches!(ext.as_str(), "html" | "htm" | "xhtml")
        || lower_head.starts_with("<!doctype html")
        || lower_head.starts_with("<html")
    {
        return Some(Format::Html);
    }
    if matches!(ext.as_str(), "json" | "har" | "ipynb") || ((t.starts_with('{') || t.starts_with('[')) && parse_json(s).is_some()) {
        if parse_json(s).is_some() {
            return Some(Format::Json);
        }
    }
    if matches!(ext.as_str(), "csv" | "tsv") || (filename.is_none() && looks_like_csv(s)) {
        if looks_like_csv(s) {
            return Some(Format::Csv);
        }
    }
    if !matches!(ext.as_str(), "rs" | "py" | "js" | "ts" | "tsx" | "jsx" | "go" | "c" | "h" | "cpp" | "lean" | "md" | "txt" | "toml" | "yaml" | "yml" | "css" | "sh")
        && (matches!(ext.as_str(), "log" | "out" | "err") || looks_like_log(s))
    {
        return Some(Format::Log);
    }
    None
}

// ---------------------------------------------------------------- HTML ----

fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(p) = rest.find('&') {
        out.push_str(&rest[..p]);
        let tail = &rest[p..];
        if let Some(semi) = tail[..tail.len().min(12)].find(';') {
            let ent = &tail[1..semi];
            let rep: Option<String> = match ent {
                "amp" => Some("&".into()),
                "lt" => Some("<".into()),
                "gt" => Some(">".into()),
                "quot" => Some("\"".into()),
                "apos" | "#39" => Some("'".into()),
                "nbsp" => Some(" ".into()),
                "mdash" => Some("—".into()),
                "ndash" => Some("–".into()),
                "copy" => Some("©".into()),
                _ => {
                    if let Some(hex) = ent.strip_prefix("#x").or_else(|| ent.strip_prefix("#X")) {
                        u32::from_str_radix(hex, 16).ok().and_then(char::from_u32).map(|c| c.to_string())
                    } else if let Some(dec) = ent.strip_prefix('#') {
                        dec.parse::<u32>().ok().and_then(char::from_u32).map(|c| c.to_string())
                    } else {
                        None
                    }
                }
            };
            if let Some(r) = rep {
                out.push_str(&r);
                rest = &tail[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = &tail[1..];
    }
    out.push_str(rest);
    out
}

fn find_ci(hay: &str, needle_lower: &str, from: usize) -> Option<usize> {
    // ASCII case-insensitive search.
    let h = hay.as_bytes();
    let n = needle_lower.as_bytes();
    if n.is_empty() || h.len() < n.len() {
        return None;
    }
    let mut i = from;
    while i + n.len() <= h.len() {
        if h[i].to_ascii_lowercase() == n[0] && h[i..i + n.len()].iter().zip(n).all(|(a, b)| a.to_ascii_lowercase() == *b) {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Remove `<tag ...> ... </tag>` blocks (case-insensitive).
fn remove_blocks(s: &str, tag: &str) -> (String, usize) {
    let open = format!("<{}>", tag);
    let open_attr = format!("<{} ", tag);
    let close = format!("</{}", tag);
    let mut out = String::with_capacity(s.len());
    let mut pos = 0;
    let mut n = 0;
    loop {
        let a = find_ci(s, &open, pos);
        let b = find_ci(s, &open_attr, pos);
        let start = match (a, b) {
            (Some(x), Some(y)) => x.min(y),
            (Some(x), None) => x,
            (None, Some(y)) => y,
            (None, None) => break,
        };
        out.push_str(&s[pos..start]);
        let end = match find_ci(s, &close, start) {
            Some(c) => s[c..].find('>').map(|g| c + g + 1).unwrap_or(s.len()),
            None => s.len(),
        };
        pos = end;
        n += 1;
    }
    out.push_str(&s[pos.min(s.len())..]);
    (out, n)
}

fn is_tracking_attr(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.starts_with("data-")
        || n.starts_with("aria-")
        || n.starts_with("on")
        || matches!(n.as_str(), "style" | "class" | "id" | "nonce" | "integrity" | "crossorigin" | "loading" | "decoding" | "fetchpriority" | "tabindex" | "role" | "ping" | "srcset" | "sizes")
}

fn is_block_tag(t: &str) -> bool {
    matches!(
        t,
        "p" | "div" | "br" | "li" | "ul" | "ol" | "tr" | "table" | "section" | "article" | "header" | "footer"
            | "nav" | "main" | "aside" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "blockquote" | "pre" | "hr"
            | "title" | "figure" | "figcaption" | "details" | "summary" | "form" | "dl" | "dt" | "dd" | "body"
    )
}

/// Compact HTML into a text/DOM skeleton.
pub fn compact_html(s: &str) -> String {
    let mut t = s.to_string();
    let mut removed = Vec::new();
    for tag in ["script", "style", "svg", "noscript", "template", "iframe", "head-meta"] {
        if tag == "head-meta" {
            continue;
        }
        let (n, c) = remove_blocks(&t, tag);
        if c > 0 {
            removed.push(format!("{} {} block(s)", c, tag));
        }
        t = n;
    }
    // comments
    let mut no_comments = String::with_capacity(t.len());
    let mut rest = t.as_str();
    let mut comments = 0;
    while let Some(p) = rest.find("<!--") {
        no_comments.push_str(&rest[..p]);
        match rest[p + 4..].find("-->") {
            Some(e) => rest = &rest[p + 4 + e + 3..],
            None => {
                rest = "";
            }
        }
        comments += 1;
    }
    no_comments.push_str(rest);
    if comments > 0 {
        removed.push(format!("{} comment(s)", comments));
    }

    // Walk tags.
    let b = no_comments.as_bytes();
    let mut out = String::with_capacity(no_comments.len());
    let mut i = 0;
    let mut dropped_attrs = 0;
    let mut text_buf = String::new();
    let flush_text = |tb: &mut String, out: &mut String| {
        if tb.is_empty() {
            return;
        }
        let decoded = decode_entities(tb);
        let collapsed = decoded.split_whitespace().collect::<Vec<_>>().join(" ");
        if !collapsed.is_empty() {
            if !out.is_empty() && !out.ends_with('\n') && !out.ends_with(' ') {
                out.push(' ');
            }
            out.push_str(&collapsed);
        } else if decoded.contains(' ') && !out.ends_with(' ') && !out.ends_with('\n') && !out.is_empty() {
            out.push(' ');
        }
        tb.clear();
    };
    while i < b.len() {
        if b[i] == b'<' && i + 1 < b.len() && (b[i + 1].is_ascii_alphabetic() || b[i + 1] == b'/' || b[i + 1] == b'!') {
            flush_text(&mut text_buf, &mut out);
            // find end of tag, respecting quotes
            let mut j = i + 1;
            let mut q: Option<u8> = None;
            while j < b.len() {
                let c = b[j];
                match q {
                    Some(qq) if c == qq => q = None,
                    Some(_) => {}
                    None => {
                        if c == b'"' || c == b'\'' {
                            q = Some(c);
                        } else if c == b'>' {
                            break;
                        }
                    }
                }
                j += 1;
            }
            let tag_src = &no_comments[i + 1..j.min(no_comments.len())];
            let closing = tag_src.starts_with('/');
            let name: String = tag_src
                .trim_start_matches('/')
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
                .collect::<String>()
                .to_ascii_lowercase();
            if name == "meta" || name == "link" || name == "!doctype" || name.starts_with('!') {
                dropped_attrs += 1;
                i = j + 1;
                continue;
            }
            if is_block_tag(&name) {
                if !out.ends_with('\n') && !out.is_empty() {
                    out.push('\n');
                }
                if matches!(name.as_str(), "h1" | "h2" | "h3" | "h4" | "h5" | "h6") && !closing {
                    let level = name[1..].parse::<usize>().unwrap_or(1);
                    out.push_str(&"#".repeat(level));
                    out.push(' ');
                } else if name == "li" && !closing {
                    out.push_str("- ");
                }
            } else if matches!(name.as_str(), "a" | "img" | "td" | "th") {
                // keep semantic tags but only meaningful attributes
                if closing {
                    if name == "a" {
                        out.push_str("</a>");
                    } else if name == "td" || name == "th" {
                        out.push_str(" | ");
                    }
                } else {
                    let keep = extract_attrs(tag_src, if name == "a" { &["href"] } else if name == "img" { &["alt", "src"] } else { &[] }, &mut dropped_attrs);
                    if name == "td" || name == "th" {
                        // cell separator handled at close
                    } else {
                        out.push_str(&format!("<{}{}>", name, keep));
                    }
                }
            } else {
                // drop presentational wrappers (span, etc.) entirely
            }
            i = j + 1;
            continue;
        }
        let ch_len = utf8_len(b[i]);
        text_buf.push_str(&no_comments[i..(i + ch_len).min(no_comments.len())]);
        i += ch_len;
    }
    flush_text(&mut text_buf, &mut out);

    let mut lines: Vec<String> = Vec::new();
    for l in out.lines() {
        let l = l.trim();
        if l.is_empty() || l == "|" {
            continue;
        }
        if lines.last().map(|p| p == l).unwrap_or(false) {
            continue; // collapse immediately repeated boilerplate lines
        }
        lines.push(l.to_string());
    }
    let mut res = format!(
        "[token-gatekeeper stage4: html compacted -> text/DOM skeleton; removed: {}; dropped {} tag(s)/attribute(s)]\n",
        if removed.is_empty() { "none".to_string() } else { removed.join(", ") },
        dropped_attrs
    );
    res.push_str(&lines.join("\n"));
    res.push('\n');
    res
}

fn extract_attrs(tag_src: &str, keep: &[&str], dropped: &mut usize) -> String {
    let mut out = String::new();
    let b = tag_src.as_bytes();
    let mut i = 0;
    // skip tag name
    while i < b.len() && !b[i].is_ascii_whitespace() {
        i += 1;
    }
    while i < b.len() {
        while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'/') {
            i += 1;
        }
        let ns = i;
        while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'=' && b[i] != b'/' {
            i += 1;
        }
        if i == ns {
            break;
        }
        let name = &tag_src[ns..i];
        let mut value = "";
        let mut k = i;
        while k < b.len() && b[k].is_ascii_whitespace() {
            k += 1;
        }
        if k < b.len() && b[k] == b'=' {
            k += 1;
            while k < b.len() && b[k].is_ascii_whitespace() {
                k += 1;
            }
            if k < b.len() && (b[k] == b'"' || b[k] == b'\'') {
                let q = b[k];
                let vs = k + 1;
                let mut ve = vs;
                while ve < b.len() && b[ve] != q {
                    ve += 1;
                }
                value = &tag_src[vs..ve];
                i = (ve + 1).min(b.len());
            } else {
                let vs = k;
                let mut ve = vs;
                while ve < b.len() && !b[ve].is_ascii_whitespace() {
                    ve += 1;
                }
                value = &tag_src[vs..ve];
                i = ve;
            }
        }
        if keep.contains(&name.to_ascii_lowercase().as_str()) && value.len() <= 200 {
            out.push_str(&format!(" {}=\"{}\"", name, value));
        } else if is_tracking_attr(name) || !keep.contains(&name) {
            *dropped += 1;
        }
    }
    out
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

// ---------------------------------------------------------------- JSON ----

#[derive(Debug, Clone)]
pub enum Json {
    Null,
    Bool,
    Num,
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

struct P<'a> {
    b: &'a [u8],
    i: usize,
    depth: usize,
}

pub fn parse_json(s: &str) -> Option<Json> {
    let mut p = P { b: s.as_bytes(), i: 0, depth: 0 };
    p.ws();
    let v = p.value()?;
    p.ws();
    if p.i == p.b.len() {
        Some(v)
    } else {
        None
    }
}

impl<'a> P<'a> {
    fn ws(&mut self) {
        while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\t' | b'\n' | b'\r') {
            self.i += 1;
        }
    }
    fn value(&mut self) -> Option<Json> {
        if self.depth > 256 {
            return None;
        }
        let c = *self.b.get(self.i)?;
        match c {
            b'{' => {
                self.depth += 1;
                self.i += 1;
                let mut kv = Vec::new();
                self.ws();
                if self.b.get(self.i) == Some(&b'}') {
                    self.i += 1;
                    self.depth -= 1;
                    return Some(Json::Obj(kv));
                }
                loop {
                    self.ws();
                    let k = match self.value()? {
                        Json::Str(k) => k,
                        _ => return None,
                    };
                    self.ws();
                    if self.b.get(self.i) != Some(&b':') {
                        return None;
                    }
                    self.i += 1;
                    self.ws();
                    let v = self.value()?;
                    kv.push((k, v));
                    self.ws();
                    match self.b.get(self.i) {
                        Some(b',') => self.i += 1,
                        Some(b'}') => {
                            self.i += 1;
                            self.depth -= 1;
                            return Some(Json::Obj(kv));
                        }
                        _ => return None,
                    }
                }
            }
            b'[' => {
                self.depth += 1;
                self.i += 1;
                let mut vs = Vec::new();
                self.ws();
                if self.b.get(self.i) == Some(&b']') {
                    self.i += 1;
                    self.depth -= 1;
                    return Some(Json::Arr(vs));
                }
                loop {
                    self.ws();
                    vs.push(self.value()?);
                    self.ws();
                    match self.b.get(self.i) {
                        Some(b',') => self.i += 1,
                        Some(b']') => {
                            self.i += 1;
                            self.depth -= 1;
                            return Some(Json::Arr(vs));
                        }
                        _ => return None,
                    }
                }
            }
            b'"' => {
                self.i += 1;
                let mut out = String::new();
                loop {
                    let c = *self.b.get(self.i)?;
                    self.i += 1;
                    match c {
                        b'"' => return Some(Json::Str(out)),
                        b'\\' => {
                            let e = *self.b.get(self.i)?;
                            self.i += 1;
                            match e {
                                b'n' => out.push('\n'),
                                b't' => out.push('\t'),
                                b'r' => out.push('\r'),
                                b'u' => {
                                    let h = std::str::from_utf8(self.b.get(self.i..self.i + 4)?).ok()?;
                                    self.i += 4;
                                    let cp = u32::from_str_radix(h, 16).ok()?;
                                    out.push(char::from_u32(cp).unwrap_or('\u{FFFD}'));
                                }
                                o => out.push(o as char),
                            }
                        }
                        _ => {
                            let len = utf8_len(c);
                            let st = self.i - 1;
                            out.push_str(&String::from_utf8_lossy(self.b.get(st..st + len)?));
                            self.i = st + len;
                        }
                    }
                }
            }
            b't' => self.lit(b"true", Json::Bool),
            b'f' => self.lit(b"false", Json::Bool),
            b'n' => self.lit(b"null", Json::Null),
            b'-' | b'0'..=b'9' => {
                let st = self.i;
                self.i += 1;
                while self.i < self.b.len() && matches!(self.b[self.i], b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-') {
                    self.i += 1;
                }
                std::str::from_utf8(&self.b[st..self.i]).ok()?.parse::<f64>().ok()?;
                Some(Json::Num)
            }
            _ => None,
        }
    }
    fn lit(&mut self, lit: &[u8], v: Json) -> Option<Json> {
        if self.b[self.i..].starts_with(lit) {
            self.i += lit.len();
            Some(v)
        } else {
            None
        }
    }
}

fn type_name(v: &Json) -> String {
    match v {
        Json::Null => "null".into(),
        Json::Bool => "bool".into(),
        Json::Num => "number".into(),
        Json::Str(s) => {
            if s.len() > 80 {
                format!("string(len={})", s.len())
            } else {
                "string".into()
            }
        }
        Json::Arr(a) => format!("array[{}]", a.len()),
        Json::Obj(o) => format!("object{{{} keys}}", o.len()),
    }
}

/// Merge schema of array elements: union of object keys with counts.
fn array_schema(a: &[Json]) -> String {
    if a.is_empty() {
        return "empty".into();
    }
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    let mut keys: BTreeMap<String, (usize, BTreeMap<String, usize>)> = BTreeMap::new();
    for v in a {
        let k = match v {
            Json::Arr(_) => "array".to_string(),
            Json::Obj(_) => "object".to_string(),
            other => type_name(other),
        };
        *kinds.entry(k).or_default() += 1;
        if let Json::Obj(o) = v {
            for (kk, vv) in o {
                let e = keys.entry(kk.clone()).or_default();
                e.0 += 1;
                *e.1.entry(short_type(vv)).or_default() += 1;
            }
        }
    }
    let mut s = kinds.iter().map(|(k, n)| if *n == a.len() { k.clone() } else { format!("{}x{}", n, k) }).collect::<Vec<_>>().join("|");
    if !keys.is_empty() {
        let ks: Vec<String> = keys
            .iter()
            .take(30)
            .map(|(k, (n, types))| {
                let t = types.iter().max_by_key(|(_, c)| **c).map(|(t, _)| t.clone()).unwrap_or_default();
                if *n == a.len() {
                    format!("{}: {}", k, t)
                } else {
                    format!("{}?: {} ({}/{})", k, t, n, a.len())
                }
            })
            .collect();
        s.push_str(&format!(" of {{{}}}", ks.join(", ")));
        if keys.len() > 30 {
            s.push_str(&format!(" (+{} more keys)", keys.len() - 30));
        }
    }
    s
}

fn short_type(v: &Json) -> String {
    match v {
        Json::Null => "null".into(),
        Json::Bool => "bool".into(),
        Json::Num => "number".into(),
        Json::Str(_) => "string".into(),
        Json::Arr(a) => format!("array[{}]", a.len()),
        Json::Obj(o) => format!("object{{{} keys}}", o.len()),
    }
}

fn describe(v: &Json, depth: usize, out: &mut String, indent: usize) {
    let pad = "  ".repeat(indent);
    match v {
        Json::Obj(o) => {
            for (k, val) in o {
                match val {
                    Json::Obj(inner) if depth < 2 => {
                        out.push_str(&format!("{}{}: object{{{} keys}}\n", pad, k, inner.len()));
                        describe(val, depth + 1, out, indent + 1);
                    }
                    Json::Arr(a) => {
                        out.push_str(&format!("{}{}: array[{}] {}\n", pad, k, a.len(), array_schema(a)));
                    }
                    Json::Str(s) if s.len() <= 80 => {
                        out.push_str(&format!("{}{}: string = \"{}\"\n", pad, k, s.replace('\n', "\\n")));
                    }
                    other => out.push_str(&format!("{}{}: {}\n", pad, k, type_name(other))),
                }
            }
        }
        Json::Arr(a) => out.push_str(&format!("{}root: array[{}] {}\n", pad, a.len(), array_schema(a))),
        other => out.push_str(&format!("{}root: {}\n", pad, type_name(other))),
    }
}

pub fn compact_json(s: &str, raw_path: Option<&str>) -> Option<String> {
    let v = parse_json(s)?;
    let openapi = matches!(&v, Json::Obj(o) if o.iter().any(|(k, _)| k == "openapi" || k == "swagger") && o.iter().any(|(k, _)| k == "paths"));
    let mut out = format!(
        "[token-gatekeeper stage4: {} compacted -> schema summary{}]\n",
        if openapi { "openapi json" } else { "json" },
        raw_path.map(|p| format!("; full document -> {}", p)).unwrap_or_default()
    );
    if openapi {
        if let Json::Obj(o) = &v {
            for (k, val) in o {
                match (k.as_str(), val) {
                    ("paths", Json::Obj(paths)) => {
                        out.push_str(&format!("paths: {} paths\n", paths.len()));
                        for (p, item) in paths.iter().take(200) {
                            let methods = if let Json::Obj(m) = item {
                                m.iter().map(|(mm, _)| mm.to_ascii_uppercase()).collect::<Vec<_>>().join(",")
                            } else {
                                String::new()
                            };
                            out.push_str(&format!("  {} [{}]\n", p, methods));
                        }
                    }
                    ("components", Json::Obj(c)) => {
                        out.push_str("components:\n");
                        for (ck, cv) in c {
                            if let Json::Obj(items) = cv {
                                let names: Vec<&str> = items.iter().map(|(n, _)| n.as_str()).take(60).collect();
                                out.push_str(&format!("  {}: {} ({})\n", ck, items.len(), names.join(", ")));
                            }
                        }
                    }
                    (_, Json::Str(sv)) if sv.len() <= 80 => out.push_str(&format!("{}: \"{}\"\n", k, sv)),
                    (_, other) => out.push_str(&format!("{}: {}\n", k, type_name(other))),
                }
            }
            return Some(out);
        }
    }
    describe(&v, 0, &mut out, 0);
    Some(out)
}

// ------------------------------------------------------------ LOCKFILES ----

/// Lockfile kinds recognised by content shape (works without a filename).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockfileKind {
    Npm,
    Cargo,
    Poetry,
    Yarn,
    Pnpm,
    Lake,
}

impl LockfileKind {
    pub fn name(&self) -> &'static str {
        match self {
            LockfileKind::Npm => "npm package-lock / npm-shrinkwrap (JSON)",
            LockfileKind::Cargo => "Cargo.lock (TOML)",
            LockfileKind::Poetry => "poetry.lock (TOML)",
            LockfileKind::Yarn => "yarn.lock",
            LockfileKind::Pnpm => "pnpm-lock.yaml",
            LockfileKind::Lake => "Lean lake-manifest.json",
        }
    }
}

fn obj_get<'a>(o: &'a [(String, Json)], k: &str) -> Option<&'a Json> {
    o.iter().find(|(kk, _)| kk == k).map(|(_, v)| v)
}

/// Detect a lockfile from its content alone.
pub fn detect_lockfile(s: &str) -> Option<(LockfileKind, usize)> {
    let t = s.trim_start();
    if t.starts_with('{') {
        if let Some(Json::Obj(o)) = parse_json(s) {
            if obj_get(&o, "packagesDir").is_some() {
                if let Some(Json::Arr(p)) = obj_get(&o, "packages") {
                    return Some((LockfileKind::Lake, p.len()));
                }
            }
            if obj_get(&o, "lockfileVersion").is_some() {
                if let Some(Json::Obj(p)) = obj_get(&o, "packages") {
                    // npm v2/v3: "" is the root project entry, not a dependency
                    let n = p.iter().filter(|(k, _)| !k.is_empty()).count();
                    return Some((LockfileKind::Npm, n));
                }
                if let Some(Json::Obj(d)) = obj_get(&o, "dependencies") {
                    return Some((LockfileKind::Npm, d.len()));
                }
            }
        }
        return None;
    }
    let lines: Vec<&str> = s.lines().collect();
    let pkg_tables = lines.iter().filter(|l| l.trim() == "[[package]]").count();
    if pkg_tables >= 1 {
        let versions = lines.iter().filter(|l| l.trim_start().starts_with("version =")).count();
        if versions >= 1 {
            let poetry = s.contains("[metadata]") && (s.contains("content-hash") || s.contains("lock-version"))
                || lines.iter().any(|l| l.trim() == "[metadata.files]");
            let cargo = lines.iter().any(|l| {
                let x = l.trim();
                x.starts_with("# This file is automatically @generated by Cargo") || x.starts_with("checksum =")
            }) || s.contains("source = \"registry+") || s.contains("source = \"git+");
            if poetry {
                return Some((LockfileKind::Poetry, pkg_tables));
            }
            if cargo {
                return Some((LockfileKind::Cargo, pkg_tables));
            }
        }
    }
    let head: Vec<&str> = lines.iter().copied().take(15).collect();
    if head.iter().any(|l| l.trim_start().starts_with("# yarn lockfile")) {
        let n = lines.iter().filter(|l| !l.starts_with(char::is_whitespace) && !l.starts_with('#') && l.trim_end().ends_with(':') && !l.trim().is_empty()).count();
        return Some((LockfileKind::Yarn, n));
    }
    if head.iter().any(|l| l.starts_with("lockfileVersion:")) {
        // pnpm: entries are indented keys under `packages:` / `snapshots:` ending in ':'
        let mut n = 0;
        let mut section = "";
        for l in &lines {
            if l.trim().is_empty() {
                continue;
            }
            if !l.starts_with(char::is_whitespace) {
                section = l.trim_end();
                continue;
            }
            if (section == "packages:" || (section == "snapshots:" && !lines.iter().any(|x| x.trim_end() == "packages:")))
                && l.starts_with("  ") && !l.starts_with("   ") && l.trim_end().ends_with(':')
            {
                n += 1;
            }
        }
        return Some((LockfileKind::Pnpm, n));
    }
    None
}

/// Crisp lockfile summary: type, package count, raw size, SHA-256, saved path.
pub fn lockfile_summary(kind: LockfileKind, packages: usize, raw: &[u8], raw_path: Option<&str>) -> String {
    let mut out = format!(
        "[token-gatekeeper stage4: lockfile detected by content -> {}]\npackages: {}\nsize: {} ({} bytes)\nsha256: {}\n",
        kind.name(),
        packages,
        human_size(raw.len()),
        raw.len(),
        crate::sha256::sha256_hex(raw)
    );
    if let Some(p) = raw_path {
        out.push_str(&format!("full lockfile -> {}\n", p));
    }
    out
}

// ----------------------------------------------------------------- CSV ----

fn split_csv_line(line: &str, sep: char) -> Vec<String> {
    let mut fields = Vec::new();
    let mut cur = String::new();
    let mut q = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if q {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    cur.push('"');
                    chars.next();
                } else {
                    q = false;
                }
            } else {
                cur.push(c);
            }
        } else if c == '"' {
            q = true;
        } else if c == sep {
            fields.push(cur.trim().to_string());
            cur = String::new();
        } else {
            cur.push(c);
        }
    }
    fields.push(cur.trim().to_string());
    fields
}

fn looks_like_csv(s: &str) -> bool {
    let lines: Vec<&str> = s.lines().filter(|l| !l.trim().is_empty()).take(50).collect();
    if lines.len() < 3 {
        return false;
    }
    for sep in [',', '\t'] {
        let n = split_csv_line(lines[0], sep).len();
        if n >= 2 && lines.iter().all(|l| split_csv_line(l, sep).len() == n) {
            return true;
        }
    }
    false
}

fn infer(vals: &[&str]) -> &'static str {
    let mut int = true;
    let mut float = true;
    let mut boolean = true;
    let mut any = false;
    for v in vals {
        if v.is_empty() {
            continue;
        }
        any = true;
        if v.parse::<i64>().is_err() {
            int = false;
        }
        if v.parse::<f64>().is_err() {
            float = false;
        }
        if !matches!(v.to_ascii_lowercase().as_str(), "true" | "false") {
            boolean = false;
        }
    }
    if !any {
        "empty"
    } else if int {
        "int"
    } else if float {
        "float"
    } else if boolean {
        "bool"
    } else {
        "string"
    }
}

pub fn compact_csv(s: &str, raw_path: Option<&str>) -> String {
    let sep = if s.lines().next().map(|l| l.contains('\t') && !l.contains(',')).unwrap_or(false) { '\t' } else { ',' };
    let lines: Vec<&str> = s.lines().filter(|l| !l.trim().is_empty()).collect();
    let header = split_csv_line(lines.first().copied().unwrap_or(""), sep);
    let rows: Vec<Vec<String>> = lines.iter().skip(1).map(|l| split_csv_line(l, sep)).collect();
    let mut out = format!(
        "[token-gatekeeper stage4: csv compacted -> schema + sample{}]\nrows: {}  columns: {}\n",
        raw_path.map(|p| format!("; full table -> {}", p)).unwrap_or_default(),
        rows.len(),
        header.len()
    );
    out.push_str("columns:");
    for (i, h) in header.iter().enumerate() {
        let vals: Vec<&str> = rows.iter().filter_map(|r| r.get(i).map(|s| s.as_str())).collect();
        out.push_str(&format!(" {}:{}", h, infer(&vals)));
        if i + 1 < header.len() {
            out.push(',');
        }
    }
    out.push('\n');
    out.push_str(&format!("sample (first {} rows):\n{}\n", rows.len().min(3), header.join(",")));
    for r in rows.iter().take(3) {
        out.push_str(&r.join(","));
        out.push('\n');
    }
    out
}

// ---------------------------------------------------------------- logs ----

fn looks_like_log(s: &str) -> bool {
    let lines: Vec<&str> = s.lines().take(2000).collect();
    if lines.len() < 8 {
        return false;
    }
    let kw = lines
        .iter()
        .filter(|l| {
            let t = l.trim_start();
            t.starts_with("error")
                || t.starts_with("warning")
                || t.starts_with("Compiling")
                || t.contains(" ERROR ")
                || t.contains(" WARN ")
                || t.contains("Traceback")
                || t.starts_with("info[")
                || t.contains("] Building")
                || t.starts_with("npm ")
        })
        .count();
    let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
    for l in &lines {
        *seen.entry(l.trim()).or_default() += 1;
    }
    let dup = lines.len() - seen.len();
    let _ = dup;
    // Require log vocabulary: repeated lines alone also occur in source code and prose tables.
    kw >= 3 && kw * 20 >= lines.len()
}

/// Deduplicate repeated lines (non-consecutive too), preserving first-seen order.
pub fn compact_log(s: &str) -> String {
    let mut order: Vec<&str> = Vec::new();
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    let mut blank = 0usize;
    for l in s.lines() {
        let t = l.trim_end();
        if t.trim().is_empty() {
            blank += 1;
            continue;
        }
        let e = counts.entry(t).or_insert(0);
        if *e == 0 {
            order.push(t);
        }
        *e += 1;
    }
    let total: usize = counts.values().sum();
    let mut out = format!(
        "[token-gatekeeper stage4: log compacted -> {} lines, {} unique, repeats collapsed]\n",
        total,
        order.len()
    );
    for l in order {
        let c = counts[l];
        if c > 1 {
            out.push_str(&format!("{}  (x{})\n", l, c));
        } else {
            out.push_str(l);
            out.push('\n');
        }
    }
    let _ = blank;
    out
}

/// Apply the detected compactor. Returns (format, compacted) if it shrinks the input.
pub fn compact(s: &str, filename: Option<&str>, raw_path: Option<&str>) -> Option<(Format, String)> {
    let f = detect(s, filename)?;
    let c = match f {
        Format::Html => compact_html(s),
        Format::Json => compact_json(s, raw_path)?,
        Format::Csv => compact_csv(s, raw_path),
        Format::Log => compact_log(s),
    };
    if c.len() < s.len() {
        Some((f, c))
    } else {
        None
    }
}
