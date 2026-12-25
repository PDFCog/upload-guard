// Check every Office, PDF and CSV file under a folder and summarise the verdicts.
// Use it on a large set of real files before a release, to see what a change
// newly blocks or newly lets through:
//
//   npm run corpus -- ~/files --save before.json
//   ...change the checker, npm run build...
//   npm run corpus -- ~/files --compare before.json
//
// Good public sets: the test-data folder of apache/poi and test/pdfs of mozilla/pdf.js.
import { readdir, readFile, writeFile } from 'node:fs/promises';
import { extname, join, relative } from 'node:path';
import { parseArgs } from 'node:util';
import { checkFile } from '../src/index.js';

const TYPES = new Set(['.xlsx', '.xlsm', '.xltx', '.xltm', '.docx', '.docm', '.dotx', '.dotm', '.pptx', '.pptm',
  '.ppsx', '.ppsm', '.potx', '.potm', '.pdf', '.csv', '.xls', '.doc', '.ppt']);

const { values, positionals: [root] } = parseArgs({
  allowPositionals: true,
  options: { save: { type: 'string' }, compare: { type: 'string' } },
});
if (!root) {
  console.error('Usage: npm run corpus -- <folder> [--save results.json] [--compare results.json]');
  process.exit(2);
}

async function* walk(dir) {
  for (const entry of await readdir(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) yield* walk(path);
    else if (TYPES.has(extname(path).toLowerCase())) yield path;
  }
}
const files = [];
for await (const path of walk(root)) files.push(path);
files.sort();

// Four at a time keeps both checker threads busy without reading everything at once.
const results = {};
let next = 0;
let slowest = 0;
await Promise.all(Array.from({ length: 4 }, async () => {
  while (next < files.length) {
    const path = files[next++];
    const started = performance.now();
    const { safe, issues } = await checkFile(path, { timeoutMs: 30_000 });
    slowest = Math.max(slowest, performance.now() - started);
    const codes = [...new Set(issues.map((i) => (i.severity === 'warn' ? `${i.code} (warning)` : i.code)))].sort();
    results[relative(root, path)] = `${safe ? 'safe' : 'BLOCKED'} ${codes.join(', ')}`.trim();
  }
}));

const verdicts = Object.values(results);
const blockedBy = {};
for (const verdict of verdicts.filter((v) => v.startsWith('BLOCKED'))) {
  for (const code of verdict.slice(8).split(', ').filter((c) => !c.endsWith('(warning)'))) blockedBy[code] = (blockedBy[code] ?? 0) + 1;
}
console.log(`${files.length} files, ${verdicts.filter((v) => v.startsWith('safe')).length} safe, slowest ${Math.round(slowest)} ms`);
for (const [code, count] of Object.entries(blockedBy).sort((a, b) => b[1] - a[1])) console.log(`${String(count).padStart(6)}  ${code}`);
if ([...verdicts].some((v) => v.includes('check-failed') || v.includes('timeout'))) process.exitCode = 1;

if (values.save) await writeFile(values.save, JSON.stringify(results, null, 1));
if (values.compare) {
  const before = JSON.parse(await readFile(values.compare, 'utf8'));
  let changed = 0;
  for (const [file, now] of Object.entries(results)) {
    if (before[file] === undefined || before[file] === now) continue;
    changed++;
    console.log(`\n${file}\n  was: ${before[file]}\n  now: ${now}`);
  }
  console.log(`\n${changed} verdicts changed`);
}
