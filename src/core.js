// Runs on any JavaScript runtime. Each entry point supplies its own way to load check.wasm.

export const DEFAULT_LIMITS = Object.freeze({
  maxFileBytes: 50 * 1024 * 1024,
  maxEntryBytes: 128 * 1024 * 1024,
  maxTotalBytes: 256 * 1024 * 1024,
  maxEntries: 5000,
  maxRatio: 200,
  maxRangeCells: 5_000_000,
});

/** The result for a file that was not fully checked, which is never safe. */
export const blocked = (code, message) => ({ safe: false, type: 'unknown', issues: [{ code, severity: 'block', message }] });

export function createChecker(loadModule) {
  let compiled;
  return async function check(file, options = {}) {
    const limits = { ...DEFAULT_LIMITS, ...options.limits };
    if (file.length > limits.maxFileBytes) return blocked('file-too-large', `File is larger than ${limits.maxFileBytes} bytes`);

    compiled ??= loadModule();
    let module;
    try {
      module = await compiled;
    } catch (err) {
      compiled = undefined;
      throw err;
    }
    // A fresh instance for each file: its memory is dropped afterwards, and a
    // crash in one check cannot affect the next.
    const { exports: wasm } = await WebAssembly.instantiate(module, {});
    const config = new TextEncoder().encode(`${options.filename ?? ''}\0${(options.allow ?? []).join(',')}`);
    try {
      const ptr = wasm.alloc(file.length + config.length);
      const memory = new Uint8Array(wasm.memory.buffer);
      memory.set(file, ptr);
      memory.set(config, ptr + file.length);
      const out = wasm.run(
        ptr, file.length, config.length,
        limits.maxFileBytes, limits.maxEntryBytes, limits.maxTotalBytes,
        limits.maxEntries, limits.maxRatio, limits.maxRangeCells,
      );
      const length = new DataView(wasm.memory.buffer).getUint32(out, true);
      return JSON.parse(new TextDecoder().decode(new Uint8Array(wasm.memory.buffer, out + 4, length)));
    } catch {
      return blocked('check-failed', 'The file could not be checked');
    }
  };
}
