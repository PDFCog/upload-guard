import { parentPort } from 'node:worker_threads';
import { run } from './run.js';

parentPort.on('message', async ({ input, options }) => {
  try {
    parentPort.postMessage({ result: await run(input, options) });
  } catch (error) {
    // Only plain fields survive the trip between threads.
    parentPort.postMessage({ error: { ...error, message: error.message } });
  }
});
