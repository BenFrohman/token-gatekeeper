#!/usr/bin/env bash
set -euo pipefail

# Run token-gatekeeper across sample fixtures (healthy control + token sinks).
ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BLOB_DIR="$(mktemp -d)"
trap 'rm -rf "$BLOB_DIR"' EXIT

if [ -x "$ROOT_DIR/target/release/token-gatekeeper" ]; then
  BIN="$ROOT_DIR/target/release/token-gatekeeper"
else
  cargo build --release --manifest-path "$ROOT_DIR/Cargo.toml"
  BIN="$ROOT_DIR/target/release/token-gatekeeper"
fi

for f in control_README.md build.log openapi.json telemetry.csv package-lock.json; do
  path="$ROOT_DIR/benchmarks/fixtures/$f"
  in_bytes=$(wc -c < "$path")
  out_bytes=$("$BIN" --blob-dir "$BLOB_DIR" "$path" | wc -c)
  printf "%-24s %8d B -> %6d B\n" "$f" "$in_bytes" "$out_bytes"
done
