// gatekeeper.mjs — zero-dependency Node.js wrapper for token_gatekeeper.wasm
// (wasm32-unknown-unknown, linear-memory ABI). Requires Node >= 18.
//
// Library usage:
//   import { loadGatekeeper } from "./gatekeeper.mjs";
//   const gk = await loadGatekeeper();
//   const out = gk.process(bytesOrString, { filename: "page.html" });
//
// CLI usage (same flags as the native binary, minus --blob-dir/--stats):
//   node gatekeeper.mjs [--filename NAME] [--json] [--threshold X] [--no-ignore] [FILE]
//   cat FILE | node gatekeeper.mjs

import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import path from "node:path";

const FLAG_NO_IGNORE = 1;
const FLAG_NO_COMPACT = 2;

export async function loadGatekeeper(wasmPath) {
  const here = path.dirname(fileURLToPath(import.meta.url));
  const p = wasmPath ?? path.join(here, "token_gatekeeper.wasm");
  const bytes = await readFile(p);
  const { instance } = await WebAssembly.instantiate(bytes, {});
  const ex = instance.exports;
  const enc = new TextEncoder();
  const dec = new TextDecoder("utf-8", { fatal: false });

  function put(u8) {
    if (u8.length === 0) return [0, 0];
    const ptr = ex.gk_alloc(u8.length);
    new Uint8Array(ex.memory.buffer, ptr, u8.length).set(u8);
    return [ptr, u8.length];
  }

  function run(input, opts = {}, json = false) {
    const data = typeof input === "string" ? enc.encode(input) : input instanceof Uint8Array ? input : new Uint8Array(input);
    const name = opts.filename ? enc.encode(opts.filename) : new Uint8Array(0);
    const [dp, dl] = put(data);
    const [np, nl] = put(name);
    let flags = 0;
    if (opts.noIgnore) flags |= FLAG_NO_IGNORE;
    if (opts.noCompact) flags |= FLAG_NO_COMPACT;
    const thr = opts.threshold ? Math.round(opts.threshold * 100) : 0;
    const fn = json ? ex.gk_process_json : ex.gk_process;
    const outLen = fn(dp, dl, np, nl, flags, thr);
    const outPtr = ex.gk_output_ptr();
    // Copy out before any further allocation can grow (and detach) memory.
    const out = dec.decode(new Uint8Array(ex.memory.buffer, outPtr, outLen).slice());
    if (dl) ex.gk_dealloc(dp, dl);
    if (nl) ex.gk_dealloc(np, nl);
    return out;
  }

  return {
    /** Returns the context-safe text. */
    process: (input, opts) => run(input, opts, false),
    /** Returns {version, action, stages, input_bytes, output_bytes, ..., output}. */
    processJson: (input, opts) => JSON.parse(run(input, opts, true)),
    exports: ex,
  };
}

async function readStdin() {
  const chunks = [];
  for await (const c of process.stdin) chunks.push(c);
  return Buffer.concat(chunks);
}

async function main(argv) {
  const opts = {};
  let file = null;
  let json = false;
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === "-h" || a === "--help") {
      console.log("usage: node gatekeeper.mjs [--filename NAME] [--json] [--threshold X] [--no-ignore] [--no-compact] [FILE]");
      return;
    } else if (a === "--filename" || a === "-f") opts.filename = argv[++i];
    else if (a.startsWith("--filename=")) opts.filename = a.slice(11);
    else if (a === "--json") json = true;
    else if (a === "--threshold" || a === "-t") opts.threshold = parseFloat(argv[++i]);
    else if (a === "--no-ignore") opts.noIgnore = true;
    else if (a === "--no-compact") opts.noCompact = true;
    else if (a === "--stats") { /* accepted for CLI parity; stats go in --json */ }
    else if (!a.startsWith("-") && a !== "-") file = a;
  }
  const data = file ? await readFile(file) : await readStdin();
  if (file && !opts.filename) opts.filename = file;
  const gk = await loadGatekeeper();
  if (json) process.stdout.write(JSON.stringify(gk.processJson(data, opts)) + "\n");
  else process.stdout.write(gk.process(data, opts));
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main(process.argv.slice(2)).catch((e) => {
    console.error("gatekeeper.mjs:", e.message);
    process.exit(3);
  });
}
