// The parts around the checker: options, require(), the command and the package itself.
import test from 'node:test';
import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import { createRequire } from 'node:module';
import { mkdtemp, readFile, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { promisify } from 'node:util';
import { strToU8 } from 'fflate';
import { checkFile, DEFAULT_LIMITS, ISSUE_CODES } from '../src/index.js';
import { xlsx, edit, codes } from './helpers.js';

const require = createRequire(import.meta.url);
// A global only since Node 20.
const File = globalThis.File ?? (await import('node:buffer')).File;
const run = promisify(execFile);
const root = new URL('..', import.meta.url);
const command = new URL('../bin/upload-guard.js', import.meta.url).pathname;
const cli = (...args) => run(process.execPath, [command, ...args]).then(
  ({ stdout }) => ({ code: 0, stdout }),
  ({ code, stdout, stderr }) => ({ code, stdout, stderr }),
);

test('a wrong option is an error, not a file checked with other settings', async () => {
  const file = Buffer.from('a,b\n1,2\n');
  for (const options of [
    { allow: 'macro' },
    { allow: ['macros'] },
    { limits: { maxFileByte: 10 } },
    { limits: { maxFileBytes: '10' } },
    { limits: { maxFileBytes: -1 } },
    { limits: { maxEntries: NaN } },
    { timeoutMs: 0 },
    { thread: 'no' },
    { filename: 42 },
    { fileName: 'a.csv' },
    'a.csv',
  ]) {
    await assert.rejects(checkFile(file, options), TypeError, JSON.stringify(options));
  }
  // A limit left undefined keeps its default.
  const r = await checkFile(file, { filename: 'a.csv', limits: { maxFileBytes: undefined }, allow: [] });
  assert.equal(r.safe, true);
});

test('every code the checker can give is listed, and allow accepts each one', async () => {
  const source = await Promise.all(['csv', 'lib', 'office', 'pdf', 'zip'].map((name) => readFile(new URL(`rust/src/${name}.rs`, root), 'utf8')));
  const used = new Set(['check-failed', 'timeout']);
  for (const [, code] of source.join('\n').matchAll(/(?:block|warn|fatal|fail)\(\s*"([a-z0-9-]+)"/g)) used.add(code);
  assert.deepEqual([...used].sort(), [...ISSUE_CODES]);
  await checkFile(Buffer.from('a\n'), { filename: 'a.csv', allow: [...ISSUE_CODES] });
  const types = await readFile(new URL('src/index.d.ts', root), 'utf8');
  for (const code of ISSUE_CODES) assert.ok(types.includes(`'${code}'`), `${code} is missing from index.d.ts`);
});

test('a File or ArrayBuffer can be passed in Node as well', async () => {
  const macro = edit(await xlsx(), (f) => { f['xl/vbaProject.bin'] = strToU8('x'); });
  const expected = await checkFile(macro, { filename: 'a.xlsx' });
  assert.deepEqual(await checkFile(new File([macro], 'a.xlsx')), expected);
  assert.deepEqual(await checkFile(macro.buffer.slice(macro.byteOffset, macro.byteOffset + macro.length), { filename: 'a.xlsx' }), expected);
  const renamed = await checkFile(new File([macro], 'a.pdf'));
  assert.ok(codes(renamed).includes('type-mismatch'));
  const large = await checkFile(new Blob([macro]), { limits: { maxFileBytes: 100 } });
  assert.deepEqual(codes(large), ['file-too-large']);
});

test('require() gives the same checker', async () => {
  const guard = require('upload-guard');
  assert.deepEqual(guard.DEFAULT_LIMITS, DEFAULT_LIMITS);
  assert.deepEqual(guard.ISSUE_CODES, ISSUE_CODES);
  const file = Buffer.from("a\n=cmd|' /C calc'!A0\n");
  assert.deepEqual(await guard.checkFile(file, { filename: 'a.csv' }), await checkFile(file, { filename: 'a.csv' }));
  await assert.rejects(guard.checkFile(file, { allow: ['nope'] }), TypeError);
  assert.equal((await import('upload-guard')).checkFile, checkFile);
});

test('the command prints a verdict and sets its exit code', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'upload-guard-'));
  const ok = join(dir, 'ok.xlsx');
  const macro = join(dir, 'macro.xlsx');
  await writeFile(ok, await xlsx());
  await writeFile(macro, edit(await xlsx(), (f) => { f['xl/vbaProject.bin'] = strToU8('x'); }));

  assert.deepEqual(await cli(ok), { code: 0, stdout: `safe     ${ok}\n` });
  const mixed = await cli(ok, macro);
  assert.equal(mixed.code, 1);
  assert.match(mixed.stdout, /BLOCKED {2}.*macro\.xlsx\n {9}macro: Contains macros \(xl\/vbaProject\.bin\)/);
  assert.equal((await cli('--allow', 'macro', macro)).code, 0);
  assert.deepEqual((await cli('--quiet', ok)).stdout, '');

  const json = await cli('--json', macro);
  const line = JSON.parse(json.stdout);
  assert.deepEqual([json.code, line.file, line.safe, line.issues[0].code], [1, macro, false, 'macro']);

  assert.equal((await cli('--max-size', '0.001', ok)).code, 1);
  assert.equal((await cli(join(dir, 'missing.pdf'))).code, 2);
  assert.equal((await cli('--allow', 'macros', ok)).code, 2);
  assert.equal((await cli()).code, 2);
  assert.match((await cli('--version')).stdout, /^\d+\.\d+\.\d+\n$/);
});

test('the package ships what it points to', async () => {
  const pkg = JSON.parse(await readFile(new URL('package.json', root), 'utf8'));
  const { stdout } = await run('npm', ['pack', '--dry-run', '--json'], { cwd: root.pathname });
  const shipped = JSON.parse(stdout)[0].files.map((f) => f.path);
  const targets = [pkg.main, pkg.module, pkg.types, pkg.bin['upload-guard']];
  const collect = (value) => (typeof value === 'string' ? targets.push(value) : Object.values(value).forEach(collect));
  collect(pkg.exports);
  for (const target of targets) assert.ok(shipped.includes(target.replace(/^\.\//, '')), `${target} is not in the package`);
  for (const file of ['src/check.wasm', 'src/worker.js', 'src/constants.cjs', 'README.md', 'CHANGELOG.md', 'LICENSE']) {
    assert.ok(shipped.includes(file), `${file} is not in the package`);
  }
  assert.ok(!shipped.some((f) => f.startsWith('test/') || f.startsWith('rust/')));
  const changes = await readFile(new URL('CHANGELOG.md', root), 'utf8');
  assert.ok(changes.includes(`## ${pkg.version}`), 'CHANGELOG.md has no entry for this version');
});
