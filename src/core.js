// Runs on any JavaScript runtime. Each entry point supplies its own way to load check.wasm.

export const DEFAULT_LIMITS = Object.freeze({
  maxFileBytes: 50 * 1024 * 1024,
  maxEntryBytes: 128 * 1024 * 1024,
  maxTotalBytes: 256 * 1024 * 1024,
  maxEntries: 5000,
  maxRatio: 200,
  maxRangeCells: 5_000_000,
});

/** Every code that can appear in `issues`. */
export const ISSUE_CODES = Object.freeze([
  'activex', 'check-failed', 'corrupt', 'csv-formula', 'csv-formula-like', 'dde-field', 'duplicate-entry',
  'embedded-object', 'encrypted', 'external-content', 'external-reference', 'file-too-large', 'hidden-content', 'huge-range',
  'legacy-office', 'macro', 'path-traversal', 'pdf-active-content', 'pdf-javascript', 'pdf-launch', 'timeout',
  'too-many-entries', 'type-mismatch', 'unsafe-formula', 'unsafe-link', 'unsafe-name', 'unsupported-type',
  'xml-entity', 'zip-bomb',
]);

/** The result for a file that was not fully checked, which is never safe. */
export const blocked = (code, message) => ({ safe: false, type: 'unknown', issues: [{ code, severity: 'block', message }] });

const OPTIONS = ['filename', 'allow', 'limits', 'thread', 'timeoutMs'];

/**
 * Check the options once, before any work starts, so that a typing mistake is
 * an error to fix and never a file that is quietly checked with other settings.
 */
export function readOptions(options = {}) {
  const wrong = (what) => new TypeError(`upload-guard: ${what}`);
  if (options === null || typeof options !== 'object') throw wrong('options must be an object');
  const unknown = Object.keys(options).find((key) => !OPTIONS.includes(key));
  if (unknown) throw wrong(`unknown option "${unknown}"`);

  const { filename, allow = [], limits = {}, thread = true, timeoutMs = 10_000 } = options;
  if (filename !== undefined && (typeof filename !== 'string' || filename.includes('\0'))) {
    throw wrong('filename must be a string');
  }
  if (!Array.isArray(allow)) throw wrong('allow must be an array of issue codes');
  for (const code of allow) {
    if (!ISSUE_CODES.includes(code)) throw wrong(`allow has "${code}", which is not an issue code`);
  }
  if (limits === null || typeof limits !== 'object') throw wrong('limits must be an object');
  for (const [name, value] of Object.entries(limits)) {
    if (!(name in DEFAULT_LIMITS)) throw wrong(`unknown limit "${name}"`);
    if (value !== undefined && !(Number.isFinite(value) && value >= 0)) throw wrong(`limits.${name} must be a number, 0 or more`);
  }
  if (typeof thread !== 'boolean') throw wrong('thread must be true or false');
  if (!(Number.isFinite(timeoutMs) && timeoutMs > 0)) throw wrong('timeoutMs must be a number above 0');

  const set = Object.fromEntries(Object.entries(limits).filter(([, value]) => value !== undefined).map(([name, value]) => [name, Math.floor(value)]));
  return { filename, allow, limits: { ...DEFAULT_LIMITS, ...set }, thread, timeoutMs };
}

/** `options` must come from `readOptions`. */
export function createChecker(loadModule) {
  let compiled;
  return async function check(file, { filename, allow, limits, text }) {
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
    const config = new TextEncoder().encode(`${filename ?? ''}\0${allow.join(',')}\0${text ? 1 : ''}`);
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
