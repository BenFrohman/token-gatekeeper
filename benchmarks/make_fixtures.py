#!/usr/bin/env python3
"""Generate deterministic, realistic benchmark fixtures (seeded PRNG)."""
import base64, gzip, hashlib, io, json, os, random, struct, zlib

HERE = os.path.dirname(os.path.abspath(__file__))
FX = os.path.join(HERE, "fixtures")
os.makedirs(FX, exist_ok=True)
rng = random.Random(20261219)

def w(name, data):
    p = os.path.join(FX, name)
    mode = "wb" if isinstance(data, bytes) else "w"
    with open(p, mode) as f:
        f.write(data)

WORDS = ("energy flow tether orbit proof lemma kernel manifold symmetry gauge curvature lattice "
         "module theorem build cache token context window filter stage pipeline memory sandbox runtime "
         "compile verify certify record publish archive commit branch release profile").split()
def sentence(n=12):
    return " ".join(rng.choice(WORDS) for _ in range(n)).capitalize() + "."

# ---- healthy controls
md = "# Release notes\n\n" + "\n\n".join("## Section %d\n\n%s %s\n\n- %s\n- %s" % (i, sentence(), sentence(15), sentence(6), sentence(7)) for i in range(1, 40))
w("control_README.md", md + "\n")
rs = "//! Utility module.\nuse std::collections::HashMap;\n\n"
for i in range(60):
    rs += ("/// Compute the running total for bucket %d.\n"
           "pub fn accumulate_%d(values: &[f64], scale: f64) -> f64 {\n"
           "    let mut total = 0.0;\n    for v in values {\n        total += v * scale;\n    }\n    total\n}\n\n") % (i, i)
rs += "pub fn index(map: &HashMap<String, usize>, key: &str) -> Option<usize> {\n    map.get(key).copied()\n}\n"
w("control_lib.rs", rs)

# ---- 1. byte-fallback unicode
parts = []
for i in range(120):
    braille = "".join(chr(0x2800 + rng.randrange(256)) for _ in range(30))
    pua = "".join(chr(0xE000 + rng.randrange(6400)) for _ in range(12))
    emoji = rng.choice(["\U0001F468\u200D\U0001F469\u200D\U0001F467\u200D\U0001F466", "\U0001F3F3\uFE0F\u200D\U0001F308",
                        "\U0001F469\U0001F3FD\u200D\U0001F4BB", "\U0001F1FA\U0001F1F8", "\U0001F9D1\u200D\U0001F680"])
    zalgo = "".join(c + "".join(chr(rng.randrange(0x300, 0x36F)) for _ in range(rng.randrange(3, 8))) for c in "warning")
    math = "".join(chr(0x1D400 + rng.randrange(0x3FF)) for _ in range(8))
    box = "".join(rng.choice("\u250C\u2500\u252C\u2510\u2502\u251C\u253C\u2524\u2514\u2534\u2518\u2588\u2591") for _ in range(20))
    parts.append(f"{braille} {pua} {emoji} {zalgo} {math} {box}")
w("unicode_byte_fallback.txt", "\n".join(parts) + "\n")

# ---- 2. compressed / raw binary
payload = ("\n".join(sentence(20) for _ in range(1500))).encode()
w("archive_payload.txt.gz", gzip.compress(payload, mtime=0))
# a real wasm module: header + a few sections with pseudo-random code bytes
body = bytes(rng.randrange(256) for _ in range(6000))
sections = b""
for sid, content in [(1, bytes(rng.randrange(256) for _ in range(300))), (3, bytes(rng.randrange(256) for _ in range(200))), (10, body)]:
    sections += bytes([sid]) + bytes([len(content) & 0x7F | (0x80 if len(content) >= 128 else 0)]) + (bytes([len(content) >> 7]) if len(content) >= 128 else b"") + content
w("module.wasm", b"\x00asm\x01\x00\x00\x00" + sections)

# ---- 3. binary-in-text
def png_bytes(width=64, height=64):
    raw = b"".join(b"\x00" + bytes(rng.randrange(256) for _ in range(width * 3)) for _ in range(height))
    def chunk(t, d):
        return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))
png_b64 = base64.b64encode(png_bytes()).decode()
pem_body = base64.encodebytes(bytes(rng.randrange(256) for _ in range(900))).decode()
pem = "-----BEGIN CERTIFICATE-----\n" + pem_body + "-----END CERTIFICATE-----\n"
plot_b64 = base64.b64encode(png_bytes(96, 64)).decode()
nb = {"cells": [{"cell_type": "markdown", "metadata": {}, "source": ["# Experiment 7\n", "Plot of residual energy over iterations."]},
               {"cell_type": "code", "execution_count": 3, "metadata": {}, "source": ["plt.plot(residuals)\n", "plt.show()"],
                "outputs": [{"output_type": "display_data", "metadata": {}, "data": {"image/png": plot_b64, "text/plain": ["<Figure size 640x480>"]}}]}],
      "metadata": {"kernelspec": {"display_name": "Python 3", "language": "python", "name": "python3"}}, "nbformat": 4, "nbformat_minor": 5}
shas = [hashlib.sha256(f"blob-{i}".encode()).hexdigest() for i in range(150)]
html = ("<html><body>\n<h1>Build artifacts</h1>\n<p>Logo below.</p>\n"
        f"<img src=\"data:image/png;base64,{png_b64}\" alt=\"logo\">\n"
        "<h2>Signing certificate</h2>\n<pre>\n" + pem + "</pre>\n"
        "<h2>Artifact digests</h2>\n<pre>\n" + "\n".join(shas) + "\n</pre>\n</body></html>\n")
w("binary_in_text_report.html", html)
w("experiment7.ipynb", json.dumps(nb, indent=1))

# ---- 4. web & compiler bloat
names = [f"{chr(97 + i % 26)}{chr(97 + (i // 26) % 26)}" for i in range(300)]
js = "!function(e,t){\"use strict\";" + "".join(
    f"var {names[i%300]}=function({names[(i+1)%300]},{names[(i+2)%300]}){{return {names[(i+1)%300]}?{names[(i+2)%300]}.{rng.choice(WORDS)}({rng.randrange(999)}):null}};"
    for i in range(900)) + "t.exports=e}(\"object\"==typeof module?module.exports:{});"
w("vendor.bundle.min.js", js)
srcs = [f"src/components/{rng.choice(WORDS)}/{rng.choice(WORDS)}.tsx" for _ in range(40)]
vlq = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
mappings = ";".join(",".join("".join(rng.choice(vlq) for _ in range(rng.randrange(4, 9))) for _ in range(rng.randrange(5, 30))) for _ in range(400))
smap = {"version": 3, "file": "vendor.bundle.min.js", "sources": srcs,
        "sourcesContent": ["export const x = %d;\n" % i for i in range(40)],
        "names": names[:80], "mappings": mappings}
w("vendor.bundle.min.js.map", json.dumps(smap, separators=(",", ":")))
paths = []
for i in range(150):
    d = "M%.3f %.3f " % (rng.uniform(0, 100), rng.uniform(0, 100))
    d += " ".join("C%.3f %.3f %.3f %.3f %.3f %.3f" % tuple(rng.uniform(0, 100) for _ in range(6)) for _ in range(12)) + " Z"
    paths.append(f'<path d="{d}" fill="#{rng.randrange(16**6):06x}" opacity="0.{rng.randrange(10,99)}"/>')
w("illustration.svg", '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">' + "".join(paths) + "</svg>\n")
tw = "flex items-center justify-between px-4 py-2 text-sm font-medium text-gray-700 hover:bg-gray-100 dark:text-gray-200 rounded-md"
cards = "".join(
    f'<div class="{tw}" data-testid="card-{i}" data-analytics-id="hp_card_{i}"><div class="flex flex-col gap-2 p-4 border border-gray-200 rounded-lg shadow-sm">'
    f'<span class="text-lg font-semibold leading-6">{sentence(4)}</span><p class="text-sm text-gray-600 leading-5">{sentence(14)}</p>'
    f'<a class="text-blue-600 hover:underline" href="/posts/{i}" data-track="click_post_{i}">Read more</a></div></div>'
    for i in range(120))
next_data = json.dumps({"props": {"pageProps": {"posts": [{"id": i, "slug": f"post-{i}", "tags": [rng.choice(WORDS) for _ in range(4)],
                                                       "hash": hashlib.md5(str(i).encode()).hexdigest()} for i in range(120)]}},
                        "page": "/", "buildId": hashlib.sha1(b"build").hexdigest()[:21]})
dom = ("<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Field notes</title>"
       "<style>" + "".join(f".c{i}{{margin:{i%9}px;color:#{i*37%16**6:06x}}}" for i in range(300)) + "</style>"
       "<script>window.__BOOT=" + json.dumps([rng.random() for _ in range(300)]) + "</script></head>"
       f'<body><div id="__next"><header class="{tw}"><nav class="{tw}"><a href="/">Home</a> <a href="/about">About</a></nav></header>'
       "<!-- rendered on server -->"
       "<main><h1>Field notes from the build</h1><p>Notes collected while measuring token usage across tools.</p>"
       + cards + "</main></div>"
       f'<script id="__NEXT_DATA__" type="application/json">{next_data}</script>'
       f'<svg class="hidden" viewBox="0 0 24 24">{paths[0]}</svg></body></html>')
w("page_dump.html", dom)

# ---- 5. verbose structured data
lock = {"name": "example-app", "version": "1.4.2", "lockfileVersion": 3, "requires": True, "packages": {"": {"name": "example-app", "version": "1.4.2"}}}
for i in range(700):
    n = f"{rng.choice(WORDS)}-{rng.choice(WORDS)}-{i}"
    lock["packages"][f"node_modules/{n}"] = {
        "version": f"{rng.randrange(1,9)}.{rng.randrange(20)}.{rng.randrange(20)}",
        "resolved": f"https://registry.npmjs.org/{n}/-/{n}-{rng.randrange(1,9)}.{rng.randrange(20)}.0.tgz",
        "integrity": "sha512-" + base64.b64encode(bytes(rng.randrange(256) for _ in range(64))).decode(),
        "license": rng.choice(["MIT", "Apache-2.0", "ISC", "BSD-3-Clause"]),
        "dependencies": {f"{rng.choice(WORDS)}-dep": "^1.0.0" for _ in range(rng.randrange(0, 4))},
    }
w("package-lock.json", json.dumps(lock, indent=2) + "\n")
cols = ["timestamp", "sensor_id", "temperature_c", "pressure_kpa", "flow_rate", "vibration_rms", "energy_j", "residual"]
rows = [",".join(cols)]
for i in range(3000):
    rows.append(",".join([f"2026-12-{1 + i % 19:02d}T{i//3600%24:02d}:{i//60%60:02d}:{i%60:02d}.{rng.randrange(1000):03d}Z", f"S{i%8:02d}"]
                         + [f"{rng.uniform(-50, 500):.12f}" for _ in range(6)]))
w("telemetry.csv", "\n".join(rows) + "\n")
api = {"openapi": "3.1.0", "info": {"title": "Fleet Telemetry API", "version": "2.3.0", "description": "Read and manage fleet telemetry."},
       "paths": {}, "components": {"schemas": {}}}
for i in range(60):
    res = f"/{rng.choice(WORDS)}s/{rng.choice(WORDS)}-{i}"
    api["paths"][res] = {}
    for m in rng.sample(["get", "post", "put", "delete"], rng.randrange(1, 4)):
        api["paths"][res][m] = {"summary": sentence(6), "operationId": f"op{i}{m}", "parameters": [{"name": f"p{k}", "in": "query", "schema": {"type": "string", "description": sentence(10)}} for k in range(4)],
            "responses": {"200": {"description": "OK"}, "400": {"description": sentence(8)}, "500": {"description": sentence(8)}}, "description": sentence(30)}
for i in range(60):
    api["components"]["schemas"][f"Model{i}"] = {"type": "object", "properties": {f"{rng.choice(WORDS)}_{k}": {"type": rng.choice(["string", "number", "integer", "boolean"]), "description": sentence(12)} for k in range(10)}}
w("openapi.json", json.dumps(api, indent=2) + "\n")

# ---- 6. terminal & build-log noise
log = []
for i in range(40):
    log.append(f"\x1b[1m\x1b[32m   Compiling\x1b[0m {rng.choice(WORDS)}-crate v0.{i}.1")
for pct in range(0, 101, 2):
    bar = "#" * (pct // 4) + "-" * (25 - pct // 4)
    log.append(f"\r\x1b[36mDownloading\x1b[0m [{bar}] {pct}%")
log[-1] += "\n"
for i in range(150):
    log.append("\x1b[1m\x1b[31merror[E0308]\x1b[0m\x1b[1m: mismatched types\x1b[0m")
    log.append("   \x1b[1m\x1b[34m-->\x1b[0m src/stage3_circuit_breaker.rs:88:21")
    log.append("\x1b[1m\x1b[31merror\x1b[0m: aborting due to previous error")
for i in range(30):
    log.append(f"\x1b[33mwarning\x1b[0m: unused variable: `tmp_{i}`")
log.append("\x1b]8;;https://example.com\x07docs\x1b]8;;\x07")
w("build.log", "\n".join(log) + "\n")

for f in sorted(os.listdir(FX)):
    print(f, os.path.getsize(os.path.join(FX, f)))
