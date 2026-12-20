# token-gatekeeper

Repository: https://github.com/BenFrohman/token-gatekeeper

**Pre-Context Token Gatekeeper**: a small, zero-dependency Rust filter that sits between files, tool output and web fetches and an LLM context window. It swaps token-sink content for short, structured stubs, and healthy text passes through byte-for-byte unchanged.

## The problem

BPE tokenizers pack ordinary English and clean source code at roughly 3.5–4 bytes per token. Some inputs break those merges and burn far more tokens than their information content justifies:

1. **Byte-fallback Unicode**: Private Use Area, Braille, math alphanumerics, box drawing, ZWJ emoji sequences, Zalgo combining stacks.
2. **Compressed or raw binary read as text**: `.gz`, `.zst`, `.zip`, `.wasm`, `.sqlite`, images, PDFs.
3. **Binary encoded as text**: inline base64 data URIs, PEM blocks, notebook plot outputs, long hex and SHA lists.
4. **Web and compiler bloat**: minified bundles, `.map` source maps, SVG path data, bloated DOM dumps with hydration blobs.
5. **Verbose structured data**: lockfiles, high-precision numeric CSVs, large OpenAPI/JSON documents.
6. **Terminal and build-log noise**: ANSI colour codes, `\r` progress bars, repeated compiler error cascades.

## The pipeline

| Stage | What it does | Output when it fires |
|---|---|---|
| 1. Magic-byte & entropy sniffer | Detects gzip, zstd, zip, PNG, JPEG, PDF, WASM, SQLite, ELF, tar and others, plus NUL bytes, invalid UTF-8, and Shannon entropy above 6.0 bits/byte on non-text payloads | 3-line stub: detected type, size, SHA-256, entropy |
| 2. Scrubber & blob externalizer | Strips ANSI CSI/OSC escapes, collapses `\r` progress redraws, writes inline `data:*;base64`, PEM, notebook `image/png` and hex blobs (≥ 64 chars) to disk, and collapses a consecutive run of 3 or more hex hashes (separated only by whitespace, tags or punctuation) into one `[externalized: hex-list (N hashes), ...]` pointer, and applies default ignore rules (`*.min.js`, `*.min.css`, `*.map`, `package-lock.json`, `yarn.lock`, `pnpm-lock.yaml`, `Cargo.lock`, `poetry.lock`, `lake-manifest.json`, `node_modules/`, `dist/`) | `[externalized: <kind>, <size> -> <path>]` pointers, or an ignore stub |
| 3. Token-density circuit breaker | Estimates bytes/token from character classes (exotic Unicode, digits and punctuation, line length). Trips below 1.8 B/token (configurable), or on ≥ 4 KB inputs made of extremely long lines (minified or single-line content) | Raw payload saved to disk, plus a structural summary and path |
| 4. Format-aware compactors | HTML becomes a text/DOM skeleton (scripts, styles, SVG, comments and tracking attributes removed). JSON and OpenAPI become a schema with keys and array counts. CSV becomes headers, row count, column types and 3 sample rows. Logs get repeated lines collapsed with `(xN)` counts. Lockfiles are recognised by content shape and become a 5-line summary | Compact summary; full JSON/CSV saved to disk and referenced |

Stage 4 only runs on content of at least 512 bytes and is kept only if it cuts at least 20%.

## Quickstart

Prebuilt artifacts are in [`pkg/`](pkg/). To build from source you need Rust 1.85 or newer:

```bash
cargo build --release            # -> target/release/token-gatekeeper
cargo rustc --release --target wasm32-unknown-unknown --lib --crate-type cdylib   # -> target/wasm32-unknown-unknown/release/token_gatekeeper.wasm
cargo build --release --target wasm32-wasip1                            # -> target/wasm32-wasip1/release/token-gatekeeper.wasm
cargo test                       # unit + integration tests
```

Use it on a file or through a pipe:

```bash
./pkg/token-gatekeeper build.log
cargo build 2>&1 | ./pkg/token-gatekeeper --filename build.log --stats
curl -s https://example.com | ./pkg/token-gatekeeper --filename page.html
./pkg/token-gatekeeper data.json --json          # JSON envelope with stats + output
./pkg/token-gatekeeper app.min.js --no-ignore    # process an ignored sink by content
```

Options: `--filename NAME`, `--blob-dir DIR` (default `.token-gatekeeper-blobs`), `--stats`, `--json`, `--threshold X` (stage 3 B/token, default 1.8), `--entropy X` (default 6.0), `--no-ignore`, `--no-compact`, `--help`, `--version`.

## WebAssembly

Two WASM builds ship in `pkg/`:

- `pkg/token_gatekeeper.wasm`: `wasm32-unknown-unknown` library with a plain linear-memory ABI and **zero imports**. Exports: `gk_alloc`, `gk_dealloc`, `gk_process`, `gk_process_json`, `gk_output_ptr`. Externalized blobs are referenced as content-addressed `blob://<hash>.<ext>` ids.
- `pkg/token-gatekeeper-wasi.wasm`: `wasm32-wasip1` build of the same CLI (stdin/stdout, args).

Node.js wrapper (no npm dependencies, Node ≥ 18):

```js
import { loadGatekeeper } from "./pkg/gatekeeper.mjs";
const gk = await loadGatekeeper();
const safe = gk.process(htmlString, { filename: "page.html" });
const stats = gk.processJson(htmlString, { filename: "page.html" });
```

```bash
node pkg/gatekeeper.mjs benchmarks/fixtures/page_dump.html
node pkg/test_wasm.mjs      # checks WASM output against the native binary on all fixtures
```

## Benchmark (verified)

Reproduce it with:

```bash
python3 benchmarks/make_fixtures.py
python3 benchmarks/run_benchmarks.py   # needs tiktoken
```

| Category | Fixture | Action | Bytes before | Bytes after | Tokens before | Tokens after | Token reduction | Median latency (ms) |
|---|---|---|---|---|---|---|---|---|
| 1 byte-fallback unicode | `unicode_byte_fallback.txt` | stage3 | 37,789 | 667 | 31,316 | 197 | 99.4% | 2.06 |
| 2 compressed/binary | `archive_payload.txt.gz` | stage1 | 37,075 | 303 | 28,504 | 101 | 99.7% | 1.05 |
| 2 compressed/binary | `module.wasm` | stage1 | 6,517 | 290 | 5,007 | 102 | 98.0% | 0.73 |
| 3 binary-in-text | `binary_in_text_report.html` | stage2 | 27,779 | 534 | 17,837 | 184 | 99.0% | 1.46 |
| 3 binary-in-text | `experiment7.ipynb` | stage4 | 25,420 | 494 | 17,107 | 144 | 99.2% | 2.00 |
| 4 web/compiler bloat | `vendor.bundle.min.js` | ignore | 48,840 | 281 | 16,381 | 97 | 99.4% | 1.10 |
| 4 web/compiler bloat | `vendor.bundle.min.js.map` | ignore | 50,926 | 282 | 33,719 | 98 | 99.7% | 1.17 |
| 4 web/compiler bloat | `illustration.svg` | stage3 | 85,058 | 558 | 47,231 | 174 | 99.6% | 3.18 |
| 4 web/compiler bloat | `page_dump.html` | stage4 | 105,639 | 20,541 | 32,623 | 3,981 | 87.8% | 4.53 |
| 5 structured data | `package-lock.json` | ignore | 276,375 | 289 | 112,990 | 98 | 99.9% | 3.44 |
| 5 structured data | `telemetry.csv` | stage4 | 389,192 | 828 | 180,024 | 306 | 99.8% | 13.00 |
| 5 structured data | `openapi.json` | stage4 | 325,494 | 2,747 | 62,015 | 1,008 | 98.4% | 20.47 |
| 6 terminal/build logs | `build.log` | stage4 | 29,832 | 4,871 | 14,472 | 1,347 | 90.7% | 1.31 |
| control (healthy) | `control_README.md` | passthrough | 12,360 | 12,360 | 2,019 | 2,019 | 0.0% | 0.98 |
| control (healthy) | `control_lib.rs` | passthrough | 11,953 | 11,953 | 3,524 | 3,524 | 0.0% | 0.94 |
| 4 web/compiler bloat [--no-ignore] | `vendor.bundle.min.js` | stage3 | 48,840 | 567 | 16,381 | 169 | 99.0% | 2.10 |
| 4 web/compiler bloat [--no-ignore] | `vendor.bundle.min.js.map` | stage4 | 50,926 | 316 | 33,719 | 90 | 99.7% | 5.39 |
| 5 structured data [--no-ignore] | `package-lock.json` | stage4 | 276,375 | 308 | 112,990 | 114 | 99.9% | 11.26 |

Aggregate over the 13 sink fixtures (default settings): 599,226 -> 7,837 tokens (98.7% reduction).

Tokenizer: tiktoken 0.14.0 / o200k_base. Latency: median wall-clock of a full process invocation (includes process startup), median of 21 runs.
Notes:
- "ignore" means the default filename ignore rules fired. The `[--no-ignore]` rows show content-based handling of the same files.
- Lockfiles are also detected by content (npm `package-lock.json`/`npm-shrinkwrap.json`, `Cargo.lock`, `poetry.lock`, `yarn.lock`, `pnpm-lock.yaml`, `lake-manifest.json`), so a lockfile piped over stdin or processed with `--no-ignore` becomes a 5-line summary (type, package count, size, SHA-256, saved path): 99.9% token reduction in the `[--no-ignore]` row.
- The controls were checked with `cmp`: the output is byte-identical to the input.
- Fixtures are synthetic but realistic, generated deterministically by `benchmarks/make_fixtures.py` (seed 20261219).

## Library

```rust
use token_gatekeeper::{process_bytes, GatekeeperConfig};
let r = process_bytes(bytes, &GatekeeperConfig { filename: Some("page.html".into()), ..Default::default() });
println!("{} ({} -> {} bytes)", r.stats.action, r.stats.input_bytes, r.stats.output_bytes);
```

## License

MIT © 2026 Benjamin Frohman. See [LICENSE](LICENSE).
