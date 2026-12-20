| Category | Fixture | Action | Bytes before | Bytes after | Tokens before | Tokens after | Token reduction | Median latency (ms) |
|---|---|---|---|---|---|---|---|---|
| 1 byte-fallback unicode | `unicode_byte_fallback.txt` | stage3 | 37,789 | 667 | 31,316 | 197 | 99.4% | 2.03 |
| 2 compressed/binary | `archive_payload.txt.gz` | stage1 | 37,075 | 303 | 28,504 | 101 | 99.7% | 1.01 |
| 2 compressed/binary | `module.wasm` | stage1 | 6,517 | 290 | 5,007 | 102 | 98.0% | 0.67 |
| 3 binary-in-text | `binary_in_text_report.html` | stage2 | 27,779 | 534 | 17,837 | 184 | 99.0% | 1.45 |
| 3 binary-in-text | `experiment7.ipynb` | stage4 | 25,420 | 494 | 17,107 | 144 | 99.2% | 2.00 |
| 4 web/compiler bloat | `vendor.bundle.min.js` | ignore | 48,840 | 281 | 16,381 | 97 | 99.4% | 1.10 |
| 4 web/compiler bloat | `vendor.bundle.min.js.map` | ignore | 50,926 | 282 | 33,719 | 98 | 99.7% | 1.14 |
| 4 web/compiler bloat | `illustration.svg` | stage3 | 85,058 | 558 | 47,231 | 174 | 99.6% | 2.97 |
| 4 web/compiler bloat | `page_dump.html` | stage4 | 105,639 | 20,541 | 32,623 | 3,981 | 87.8% | 4.48 |
| 5 structured data | `package-lock.json` | ignore | 276,375 | 289 | 112,990 | 98 | 99.9% | 3.37 |
| 5 structured data | `telemetry.csv` | stage4 | 389,192 | 828 | 180,024 | 306 | 99.8% | 13.19 |
| 5 structured data | `openapi.json` | stage4 | 325,494 | 2,747 | 62,015 | 1,008 | 98.4% | 21.03 |
| 6 terminal/build logs | `build.log` | stage4 | 29,832 | 4,871 | 14,472 | 1,347 | 90.7% | 1.31 |
| control (healthy) | `control_README.md` | passthrough | 12,360 | 12,360 | 2,019 | 2,019 | 0.0% | 0.95 |
| control (healthy) | `control_lib.rs` | passthrough | 11,953 | 11,953 | 3,524 | 3,524 | 0.0% | 0.88 |
| 4 web/compiler bloat [--no-ignore] | `vendor.bundle.min.js` | stage3 | 48,840 | 567 | 16,381 | 169 | 99.0% | 2.07 |
| 4 web/compiler bloat [--no-ignore] | `vendor.bundle.min.js.map` | stage4 | 50,926 | 316 | 33,719 | 90 | 99.7% | 5.52 |
| 5 structured data [--no-ignore] | `package-lock.json` | stage4 | 276,375 | 308 | 112,990 | 114 | 99.9% | 11.54 |

Aggregate over the 13 sink fixtures (default settings): 599,226 -> 7,837 tokens (98.7% reduction).

Tokenizer: tiktoken 0.14.0 / o200k_base. Latency: median wall-clock of a full process invocation (includes process startup), median of 21 runs.
