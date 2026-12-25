// Check files from the command line: node examples/check-files.mjs *.xlsx
import { basename } from 'node:path';
import { checkFile } from '../src/index.js';

for (const path of process.argv.slice(2)) {
  const { safe, issues } = await checkFile(path);
  console.log(`${safe ? 'safe   ' : 'BLOCKED'}  ${basename(path)}`);
  for (const { code, message } of issues) console.log(`         ${code}: ${message}`);
}
