---
name: token-gatekeeper
description: Filter high-token-cost tool outputs, files, and web fetches before they enter an LLM context window using the 4-stage token-gatekeeper CLI or zero-import WASM module.
---

# token-gatekeeper

Use `token-gatekeeper` as a pre-context filter between raw tool output (build logs, lockfiles, OpenAPI specs, CSVs, HTML dumps, binary payloads) and an LLM context window.

## When to use
- Before reading large or untrusted files, HTTP responses, or build logs into context.
- Whenever tool output may contain binary blobs, base64 data URIs, minified JS/CSS, lockfiles, or byte-fallback Unicode.

## Safe usage
Run on a file or pipe from stdin (healthy text passes through byte-for-byte unchanged):

```bash
# Build native release CLI
cargo build --release

# Filter a file (writes externalized blobs to --blob-dir)
./target/release/token-gatekeeper --blob-dir /tmp/tg-blobs benchmarks/fixtures/openapi.json

# Pipe command output through the filter with stats on stderr
cargo build 2>&1 | ./target/release/token-gatekeeper --filename build.log --stats

# JSON envelope with input/output byte counts and action taken
./target/release/token-gatekeeper --json benchmarks/fixtures/telemetry.csv

# Node.js zero-import WASM wrapper (Node >= 18)
node pkg/gatekeeper.mjs benchmarks/fixtures/page_dump.html
```

## Options
- `--filename NAME`: hint for ignore rules and format detection on stdin.
- `--blob-dir DIR`: directory for externalized blobs (default `.token-gatekeeper-blobs`).
- `--stats`: print processing stats to stderr.
- `--json`: emit JSON envelope with stats and filtered output.
- `--threshold X`: Stage 3 density threshold in bytes/token (default `1.8`).
- `--entropy X`: Stage 1 entropy cutoff in bits/byte (default `6.0`).
- `--no-ignore`: bypass default filename ignore rules and filter by content.
- `--no-compact`: disable Stage 4 format compactors.

## Verification
```bash
cargo test
node pkg/test_wasm.mjs
```

No API keys or network access are required. All filtering runs locally.
