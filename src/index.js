import { Worker } from 'node:worker_threads';
import { basename } from 'node:path';
import { blocked } from './core.js';
import { run } from './run.js';

export { DEFAULT_LIMITS } from './core.js';

const MAX_THREADS = 2;
const DEFAULT_TIMEOUT_MS = 10_000;
const idle = [];
const queue = [];
let threads = 0;

/**
 * Check a file before a parser opens it. A file problem is always reported in
 * the result; this only throws for a missing path or a wrong argument.
 */
export function checkFile(input, options = {}) {
  const { thread = true, timeoutMs = DEFAULT_TIMEOUT_MS, filename, allow, limits } = options;
  const isPath = typeof input === 'string';
  if (!isPath && !(input instanceof Uint8Array)) {
    return Promise.reject(new TypeError('checkFile needs a file path, Buffer or Uint8Array'));
  }
  const settings = { filename: filename ?? (isPath ? basename(input) : undefined), allow, limits };
  if (!thread) return run(input, settings);

  // The thread gets its own copy, so the caller's buffer stays usable.
  const copy = isPath ? input : Uint8Array.prototype.slice.call(input);
  return new Promise((resolve, reject) => {
    queue.push({ message: { input: copy, options: settings }, timeoutMs, resolve, reject });
    next();
  });
}

function next() {
  while (queue.length && (idle.length || threads < MAX_THREADS)) {
    const worker = idle.pop() ?? start();
    const job = queue.shift();
    const { input } = job.message;
    worker.job = job;
    worker.ref();
    job.timer = setTimeout(() => {
      // The only way to stop a check that is taking too long.
      finish(worker, blocked('timeout', `The check took longer than ${job.timeoutMs} ms`));
      retire(worker);
    }, job.timeoutMs);
    worker.postMessage(job.message, typeof input === 'string' ? [] : [input.buffer]);
  }
}

function start() {
  // Without execArgv the thread inherits flags like --input-type, which stop it from starting.
  const worker = new Worker(new URL('./worker.js', import.meta.url), { execArgv: [] });
  threads++;
  worker.on('message', ({ result, error }) => {
    finish(worker, result, error);
    // Idle threads must not keep the program running.
    worker.unref();
    idle.push(worker);
    next();
  });
  worker.on('error', () => {
    finish(worker, blocked('check-failed', 'The file could not be checked'));
    retire(worker);
  });
  return worker;
}

function finish(worker, result, error) {
  const { job } = worker;
  if (!job) return;
  worker.job = undefined;
  clearTimeout(job.timer);
  if (error) job.reject(Object.assign(new Error(error.message), error));
  else job.resolve(result);
}

function retire(worker) {
  if (worker.retired) return;
  worker.retired = true;
  threads--;
  const at = idle.indexOf(worker);
  if (at !== -1) idle.splice(at, 1);
  worker.terminate();
  next();
}
