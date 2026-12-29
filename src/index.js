import { Worker } from 'node:worker_threads';
import { basename } from 'node:path';
import { blocked, readOptions } from './core.js';
import { run } from './run.js';

export { DEFAULT_LIMITS, ISSUE_CODES } from './core.js';

const MAX_THREADS = 2;
const idle = [];
const queue = [];
let threads = 0;

/**
 * Check a file before a parser opens it. A file problem is always reported in
 * the result; this only throws for a missing path, a wrong argument or a wrong option.
 */
export function checkFile(input, options) {
  return check(input, options, false);
}

/**
 * Check a file and, when it is safe, also return the text a person would see in
 * it: hidden sheets, slides and text are left out. Word, Excel, PowerPoint and
 * CSV only; `text` is null for a PDF and for an unsafe file.
 */
export async function extractText(input, options) {
  const result = await check(input, options, true);
  return { ...result, text: result.text ?? null, truncated: result.truncated ?? false };
}

async function check(input, options, text) {
  const { thread, timeoutMs, ...settings } = readOptions(options);
  settings.text = text;
  const isPath = typeof input === 'string';
  if (isPath) {
    settings.filename ??= basename(input);
  } else if (typeof Blob !== 'undefined' && input instanceof Blob) {
    // A File from request.formData() knows its own name and size.
    settings.filename ??= input.name;
    const max = settings.limits.maxFileBytes;
    if (input.size > max) return blocked('file-too-large', `File is larger than ${max} bytes`);
    input = new Uint8Array(await input.arrayBuffer());
  } else if (input instanceof ArrayBuffer) {
    input = new Uint8Array(input);
  } else if (!(input instanceof Uint8Array)) {
    throw new TypeError('upload-guard: checkFile needs a file path, Buffer, Uint8Array, ArrayBuffer, Blob or File');
  }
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
  const worker = new Worker(new URL('./worker.js', import.meta.url), { execArgv: [] });
  threads++;
  worker.on('message', ({ result, error }) => {
    finish(worker, result, error);
    // Idle threads must not keep the program running.
    worker.unref();
    idle.push(worker);
    next();
  });
  // A thread that fails or stops on its own must not leave its caller waiting.
  const failed = () => {
    finish(worker, blocked('check-failed', 'The file could not be checked'));
    retire(worker);
  };
  worker.on('error', failed);
  worker.on('exit', failed);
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
