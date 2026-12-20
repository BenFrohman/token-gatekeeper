// Verifies the WASM build (via gatekeeper.mjs) against the native binary on every fixture.
import { loadGatekeeper } from "./gatekeeper.mjs";
import { readFileSync, readdirSync } from "node:fs";
import { execFileSync } from "node:child_process";
import path from "node:path";

const root = path.resolve(path.dirname(new URL(import.meta.url).pathname), "..");
const fx = path.join(root, "benchmarks", "fixtures");
const native = path.join(root, "pkg", "token-gatekeeper");
const gk = await loadGatekeeper();
let pass = 0, fail = 0;
for (const f of readdirSync(fx).sort()) {
  const p = path.join(fx, f);
  const data = readFileSync(p);
  const blobDir = path.join(root, ".wasm-test-blobs");
  const nat = execFileSync(native, ["--blob-dir", blobDir, p]).toString("utf8");
  const wasm = gk.process(data, { filename: p });
  // Blob pointers differ only by directory naming (native writes to disk, wasm uses blob:// ids).
  const norm = (s) => s.replace(/(\[externalized:[^\]]* -> |saved -> |full (?:document|table) -> )\S+/g, "$1<BLOB>");
  const same = norm(nat) === norm(wasm);
  const j = gk.processJson(data, { filename: p });
  console.log(`${same ? "PASS" : "FAIL"}  ${f.padEnd(28)} action=${j.action.padEnd(11)} in=${String(j.input_bytes).padStart(7)} B  out=${String(j.output_bytes).padStart(6)} B`);
  same ? pass++ : fail++;
}
// WASI build check is done separately by the benchmark script if a WASI runtime exists.
console.log(`wasm vs native: ${pass} passed, ${fail} failed`);
process.exit(fail ? 1 : 0);
