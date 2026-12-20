# X post drafts: token-gatekeeper

All numbers come from `benchmarks/results.json` (tiktoken 0.14.0, `o200k_base`; latency is the median of 21 full process runs). Nothing has been posted.

---

## Option A: single post, under 280 characters

```
I built token-gatekeeper: a 4-stage filter that strips token sinks before they reach an LLM's context.

On a 6-category torture test: 599,226 → 7,837 tokens (−98.7%).
Healthy Markdown/Rust: 0% change.

Rust CLI + 178 KB WASM. MIT.
```

---

## Option B: single long-form post (X Premium)

```
token-gatekeeper: a Pre-Context Token Gatekeeper

LLM context windows get filled with content that costs far more tokens than it is worth: minified bundles, lockfiles, source maps, base64 images, ANSI-coloured build logs, Braille/PUA Unicode, raw binaries read as text.

I built a small filter that sits between files, tool output and web fetches and the model. It runs four stages:

1. Sniffer: magic bytes, NUL bytes, invalid UTF-8 and entropy > 6.0 bits/byte. Binary and compressed payloads become a 3-line stub with type, size and SHA-256.
2. Scrubber: strips ANSI codes, collapses \r progress bars, and moves inline base64, PEM blocks, notebook images and long hex blobs to disk, leaving a pointer behind, and collapses a consecutive run of hashes into one pointer. Known sinks (*.min.js, *.map, lockfiles, node_modules/) are ignored by default.
3. Density circuit breaker: estimates bytes per token. Below 1.8 B/token, or for content made of extremely long lines, the raw payload is saved to disk and replaced by a structural summary.
4. Compactors: HTML becomes a text skeleton, JSON/OpenAPI becomes a schema summary, CSV becomes headers + types + 3 sample rows, logs get repeated lines collapsed with counts, and lockfiles are recognised by content even without a filename.

Measured on a reproducible 6-category torture test (tiktoken o200k_base):

• Byte-fallback Unicode (PUA, Braille, ZWJ emoji, Zalgo): 31,316 → 197 tokens (−99.4%)
• gzip archive read as text: 28,504 → 101 (−99.7%)
• .wasm binary: 5,007 → 102 (−98.0%)
• HTML with base64 PNG, PEM cert and 150-hash SHA-256 list: 17,837 → 184 (−99.0%)
• Notebook with plot output: 17,107 → 144 (−99.2%)
• Minified JS bundle: 16,381 → 97 (−99.4%)
• Source map: 33,719 → 98 (−99.7%)
• SVG path data: 47,231 → 174 (−99.6%)
• Bloated HTML DOM with __NEXT_DATA__: 32,623 → 3,981 (−87.8%)
• package-lock.json: 112,990 → 98 (−99.9%)
• 3,000-row float telemetry CSV: 180,024 → 306 (−99.8%)
• OpenAPI JSON: 62,015 → 1,008 (−98.4%)
• ANSI build log with progress bars and repeated errors: 14,472 → 1,347 (−90.7%)

Total: 599,226 → 7,837 tokens, a 98.7% reduction.

Healthy controls were untouched: Markdown 2,019 → 2,019 and Rust source 3,524 → 3,524, both byte-identical to the input.

Median latency was 0.67–21.0 ms per file, including process startup.

It is written in Rust with zero dependencies. It ships as a native CLI and as a 178 KB WebAssembly module with no imports, plus a dependency-free Node wrapper. MIT licensed.

CLI:   token-gatekeeper build.log
Pipe:  cargo build 2>&1 | token-gatekeeper --filename build.log
Node:  const gk = await loadGatekeeper(); gk.process(html, { filename: "page.html" })

A package-lock.json piped in without a filename (ignore rules off) drops from 112,990 to 114 tokens (−99.9%).

Code, tests and the benchmark: https://github.com/BenFrohman/token-gatekeeper
```

---

## Option C: 4-post thread (each post under 280 characters)

**1/4**
```
LLM context windows fill up with costly content: byte-fallback Unicode, binaries read as text, base64/PEM/hex blobs, minified JS and source maps, lockfiles and big CSVs, ANSI build logs.

I built a filter that catches these before they reach the model.
```

**2/4**
```
token-gatekeeper runs 4 stages:

1. Sniffer: binary/compressed input becomes a 3-line stub
2. Scrubber: removes ANSI/\r noise, moves base64/PEM/hex to disk, skips sink files
3. Density breaker: trips below 1.8 bytes/token
4. Compactors: HTML/JSON/CSV/logs become short summaries
```

**3/4**
```
Measured with tiktoken o200k_base on a reproducible 6-category torture test:

All 13 sink fixtures: 599,226 → 7,837 tokens (−98.7%)
Healthy Markdown and Rust: 0% change, byte-identical
Median latency: 0.67–21.0 ms per file

Full per-fixture table is in the README.
```

**4/4**
```
Written in Rust with zero dependencies, MIT licensed.

CLI: token-gatekeeper FILE, or pipe into it.
WASM: a 178 KB module with no imports, plus a dependency-free Node wrapper, and a WASI build.

The benchmark script and fixtures are included so anyone can rerun the numbers.
```
