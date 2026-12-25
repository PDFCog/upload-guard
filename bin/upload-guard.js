#!/usr/bin/env node
// upload-guard report.xlsx invoice.pdf   Exit code 0: all safe, 1: something blocked, 2: could not run.
import { readFileSync } from 'node:fs';
import { parseArgs } from 'node:util';
import { checkFile } from '../src/index.js';

if (process.argv[2] === 'mcp') {
  // An MCP server for AI agents, on stdin and stdout.
  const { serve } = await import('../src/mcp.js');
  await serve();
  process.exit(0);
}

const HELP = `Usage: upload-guard [options] <file...>
       upload-guard mcp          Run as an MCP server for AI agents (stdin and stdout)

Checks Excel, Word, PowerPoint, PDF and CSV files without opening them.

Options:
  --json            Print one JSON object per file
  --allow <codes>   Issue codes to accept, split by commas, such as macro,embedded-object
  --max-size <mb>   Largest file to accept, in megabytes (default 50)
  --quiet           Print blocked files only
  --version, --help

Exit code: 0 when every file is safe, 1 when any file is blocked, 2 when a file could not be read.`;

let args;
try {
  args = parseArgs({
    allowPositionals: true,
    options: {
      json: { type: 'boolean' },
      quiet: { type: 'boolean' },
      allow: { type: 'string' },
      'max-size': { type: 'string' },
      help: { type: 'boolean', short: 'h' },
      version: { type: 'boolean', short: 'v' },
    },
  });
} catch (error) {
  console.error(`${error.message}\n\n${HELP}`);
  process.exit(2);
}
const { values, positionals: files } = args;

if (values.version) {
  console.log(JSON.parse(readFileSync(new URL('../package.json', import.meta.url))).version);
} else if (values.help || files.length === 0) {
  console.log(HELP);
  process.exitCode = values.help ? 0 : 2;
} else {
  const options = {};
  if (values.allow) options.allow = values.allow.split(',').map((code) => code.trim()).filter(Boolean);
  if (values['max-size']) options.limits = { maxFileBytes: Number(values['max-size']) * 1024 * 1024 };

  let exitCode = 0;
  for (const file of files) {
    let result;
    try {
      result = await checkFile(file, options);
    } catch (error) {
      if (error instanceof TypeError) {
        console.error(error.message);
        process.exit(2);
      }
      exitCode = 2;
      if (values.json) console.log(JSON.stringify({ file, error: error.message }));
      else console.error(`error    ${file}\n         ${error.message}`);
      continue;
    }
    if (!result.safe && exitCode === 0) exitCode = 1;
    if (values.json) console.log(JSON.stringify({ file, ...result }));
    else if (!result.safe || !values.quiet) {
      console.log(`${result.safe ? 'safe   ' : 'BLOCKED'}  ${file}`);
      for (const { code, severity, message, part } of result.issues) {
        console.log(`         ${severity === 'warn' ? 'warning: ' : ''}${code}: ${message}${part ? ` (${part})` : ''}`);
      }
    }
  }
  process.exitCode = exitCode;
}
