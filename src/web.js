// For browsers, Deno and Cloudflare Workers. Node gets index.js instead.
import { blocked, createChecker, readOptions } from './core.js';

export { DEFAULT_LIMITS, ISSUE_CODES } from './core.js';

let source;

/**
 * Say where check.wasm is. Needed where a file next to this one cannot be
 * fetched, such as Cloudflare Workers: pass the imported module there.
 */
export function init(wasm) {
  source = wasm;
}

const check = createChecker(async () => {
  const wasm = source ?? new URL('./check.wasm', import.meta.url);
  if (wasm instanceof WebAssembly.Module) return wasm;
  if (wasm instanceof ArrayBuffer || ArrayBuffer.isView(wasm)) return WebAssembly.compile(wasm);
  const response = await fetch(wasm);
  if (!response.ok) throw new Error(`Could not load check.wasm: ${response.status}`);
  return WebAssembly.compile(await response.arrayBuffer());
});

/**
 * Check a file before a parser opens it. The check runs on the calling thread,
 * so call it from a Web Worker to keep a page responsive.
 */
export async function checkFile(input, options) {
  const { thread, timeoutMs, ...settings } = readOptions(options);
  let bytes = input;
  if (typeof Blob !== 'undefined' && input instanceof Blob) {
    settings.filename ??= input.name;
    // Known before reading, so a huge file is never loaded into memory.
    const max = settings.limits.maxFileBytes;
    if (input.size > max) return blocked('file-too-large', `File is larger than ${max} bytes`);
    bytes = new Uint8Array(await input.arrayBuffer());
  } else if (input instanceof ArrayBuffer) bytes = new Uint8Array(input);
  else if (!(input instanceof Uint8Array)) throw new TypeError('upload-guard: checkFile needs a File, Blob, ArrayBuffer or Uint8Array');
  return check(bytes, settings);
}
