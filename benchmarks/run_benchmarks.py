#!/usr/bin/env python3
"""Reproducible 6-category torture-test benchmark for token-gatekeeper.

Usage:  python benchmarks/make_fixtures.py && python benchmarks/run_benchmarks.py
Token counts use tiktoken encoding o200k_base. Binary inputs are decoded as text the way a
naive reader would (UTF-8 with replacement characters) before tokenizing.
"""
import json, os, platform, statistics, subprocess, sys, time, shutil

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
FX = os.path.join(HERE, "fixtures")
BIN = os.path.join(ROOT, "pkg", "token-gatekeeper")
BLOB = os.path.join(HERE, ".bench-blobs")
ENCODING = "o200k_base"
RUNS = 21

try:
    import tiktoken
except ImportError:
    sys.exit("tiktoken is required: uv pip install tiktoken (or pip install tiktoken)")
enc = tiktoken.get_encoding(ENCODING)

CASES = [
    ("1 byte-fallback unicode", "unicode_byte_fallback.txt", []),
    ("2 compressed/binary", "archive_payload.txt.gz", []),
    ("2 compressed/binary", "module.wasm", []),
    ("3 binary-in-text", "binary_in_text_report.html", []),
    ("3 binary-in-text", "experiment7.ipynb", []),
    ("4 web/compiler bloat", "vendor.bundle.min.js", []),
    ("4 web/compiler bloat", "vendor.bundle.min.js.map", []),
    ("4 web/compiler bloat", "illustration.svg", []),
    ("4 web/compiler bloat", "page_dump.html", []),
    ("5 structured data", "package-lock.json", []),
    ("5 structured data", "telemetry.csv", []),
    ("5 structured data", "openapi.json", []),
    ("6 terminal/build logs", "build.log", []),
    ("control (healthy)", "control_README.md", []),
    ("control (healthy)", "control_lib.rs", []),
    # content-based handling with ignore rules disabled (e.g. piped without a filename)
    ("4 web/compiler bloat [--no-ignore]", "vendor.bundle.min.js", ["--no-ignore"]),
    ("4 web/compiler bloat [--no-ignore]", "vendor.bundle.min.js.map", ["--no-ignore"]),
    ("5 structured data [--no-ignore]", "package-lock.json", ["--no-ignore"]),
]

def tokens(b):
    return len(enc.encode(b.decode("utf-8", errors="replace"), disallowed_special=()))

def main():
    if not os.path.exists(os.path.join(FX, "build.log")):
        subprocess.check_call([sys.executable, os.path.join(HERE, "make_fixtures.py")])
    shutil.rmtree(BLOB, ignore_errors=True)
    rows = []
    for cat, name, extra in CASES:
        p = os.path.join(FX, name)
        data = open(p, "rb").read()
        cmd = [BIN, "--blob-dir", BLOB, "--json"] + extra + [p]
        out = json.loads(subprocess.check_output(cmd))
        outb = out["output"].encode("utf-8")
        ts = []
        for _ in range(RUNS):
            t0 = time.perf_counter()
            subprocess.run([BIN, "--blob-dir", BLOB] + extra + [p], stdout=subprocess.DEVNULL, check=True)
            ts.append((time.perf_counter() - t0) * 1000)
        tb, ta = tokens(data), tokens(outb)
        rows.append(dict(category=cat, fixture=name, action=out["action"], stages=out["stages"],
                         bytes_before=len(data), bytes_after=len(outb),
                         tokens_before=tb, tokens_after=ta,
                         token_reduction_pct=round(100 * (1 - ta / tb), 2) if tb else 0.0,
                         byte_reduction_pct=round(100 * (1 - len(outb) / len(data)), 2),
                         median_latency_ms=round(statistics.median(ts), 2),
                         identical_output=(outb == data)))
    meta = dict(tokenizer=f"tiktoken {tiktoken.__version__} / {ENCODING}", runs_per_fixture=RUNS,
                binary=os.path.relpath(BIN, ROOT), platform=platform.platform(),
                cpu_count=os.cpu_count(), latency_note="median wall-clock of a full process invocation (includes process startup)")
    json.dump(dict(meta=meta, rows=rows), open(os.path.join(HERE, "results.json"), "w"), indent=2)
    hdr = "| Category | Fixture | Action | Bytes before | Bytes after | Tokens before | Tokens after | Token reduction | Median latency (ms) |"
    lines = [hdr, "|" + "---|" * 9]
    for r in rows:
        lines.append(f"| {r['category']} | `{r['fixture']}` | {r['action']} | {r['bytes_before']:,} | {r['bytes_after']:,} | {r['tokens_before']:,} | {r['tokens_after']:,} | {r['token_reduction_pct']:.1f}% | {r['median_latency_ms']:.2f} |")
    sinks = [r for r in rows if not r["category"].startswith("control") and "--no-ignore" not in r["category"]]
    tb, ta = sum(r["tokens_before"] for r in sinks), sum(r["tokens_after"] for r in sinks)
    summary = f"Aggregate over the 13 sink fixtures (default settings): {tb:,} -> {ta:,} tokens ({100*(1-ta/tb):.1f}% reduction)."
    md = "\n".join(lines) + "\n\n" + summary + f"\n\nTokenizer: {meta['tokenizer']}. Latency: {meta['latency_note']}, median of {RUNS} runs.\n"
    open(os.path.join(HERE, "results.md"), "w").write(md)
    print(md)

if __name__ == "__main__":
    main()
