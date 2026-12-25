import { open, readFile } from 'node:fs/promises';
import { DEFAULT_LIMITS, createChecker } from './core.js';

const check = createChecker(async () => WebAssembly.compile(await readFile(new URL('./check.wasm', import.meta.url))));

/** Check a path or bytes on the current thread. */
export async function run(input, options = {}) {
  if (typeof input !== 'string') return check(input, options);
  // One byte past the limit is enough to know the file is too large.
  const max = (options.limits?.maxFileBytes ?? DEFAULT_LIMITS.maxFileBytes) + 1;
  const handle = await open(input);
  try {
    const size = Math.min((await handle.stat()).size, max);
    const { buffer, bytesRead } = await handle.read(Buffer.allocUnsafe(size), 0, size, 0);
    return await check(buffer.subarray(0, bytesRead), options);
  } finally {
    await handle.close();
  }
}
