<div align="center">

<img src="https://pdfcog.com/logo-512.png" width="88" alt="PDFCog logo">

# upload-guard

**Check an uploaded Excel, Word, PowerPoint, PDF or CSV file before your parser opens it.**

[![npm](https://img.shields.io/npm/v/upload-guard?color=cb3837&logo=npm)](https://www.npmjs.com/package/upload-guard)
[![CI](https://github.com/PDFCog/upload-guard/actions/workflows/ci.yml/badge.svg)](https://github.com/PDFCog/upload-guard/actions/workflows/ci.yml)
[![types](https://img.shields.io/badge/types-included-3178c6?logo=typescript&logoColor=white)](https://github.com/PDFCog/upload-guard/blob/main/src/index.d.ts)
[![node](https://img.shields.io/badge/node-%E2%89%A5%2018-339933?logo=nodedotjs&logoColor=white)](https://github.com/PDFCog/upload-guard/blob/main/package.json)
[![dependencies](https://img.shields.io/badge/dependencies-0-success)](https://github.com/PDFCog/upload-guard/blob/main/package.json)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](https://github.com/PDFCog/upload-guard/blob/main/LICENSE)

[Quick start](#quick-start) · [Examples](#examples) · [Command line](#command-line) · [AI agents](#for-ai-agents) · [What it catches](#what-it-catches) · [Options](#options) · [Where it runs](#where-it-runs) · [Limits](#what-it-does-not-do)

</div>

---

Parsers such as exceljs, mammoth and pdf-lib trust the file they are given. A 200 KB spreadsheet can unpack
to 200 MB and exhaust a server's memory, and a document can carry macros, scripts or links that fetch
content when it is opened. `upload-guard` reads the file first, without running anything in it, and tells
you whether to go on.

- **One function.** Pass a file, get `safe` and a list of reasons.
- **No runtime dependencies.** A Rust core in one 160 KB WebAssembly file. Nothing is compiled on install.
- **Stays out of the way.** In Node, checks run on background threads with a time limit.
- **Private.** Files are checked in your own process and sent nowhere.

<div align="center">
<img src="https://raw.githubusercontent.com/PDFCog/upload-guard/main/assets/demo.svg" width="860" alt="upload-guard checking five files: one is safe, and a zip bomb, a CSV formula, a macro and a renamed file are blocked">
</div>

## Quick start

```bash
npm install upload-guard
```

```js
import { checkFile } from 'upload-guard';

const result = await checkFile('uploads/report.xlsx');

if (!result.safe) console.log(result.issues);
```

`checkFile` takes a path, `Buffer`, `Uint8Array`, `ArrayBuffer`, `Blob` or `File`. With `require`, use
`const { checkFile } = require('upload-guard')`. For a file with macros it returns:

```js
{
  safe: false,
  type: 'xlsx',
  issues: [
    { code: 'macro', severity: 'block', message: 'Contains macros', part: 'xl/vbaProject.bin' },
  ],
}
```

A problem with the file is always reported in the result. `checkFile` only throws for a missing path, a
wrong argument or a wrong option, such as an `allow` code that does not exist.

## Examples

### Express and multer

```js
import express from 'express';
import multer from 'multer';
import { checkFile } from 'upload-guard';

const app = express();
const upload = multer({ limits: { fileSize: 10 * 1024 * 1024 } });

app.post('/import', upload.single('file'), async (req, res) => {
  const { safe, issues } = await checkFile(req.file.buffer, { filename: req.file.originalname });
  if (!safe) return res.status(400).json({ issues });

  // Only now hand req.file.buffer to exceljs, mammoth, pdf-lib and so on.
  res.json({ ok: true });
});
```

### Route handlers that use `Request` and `Response`

```js
import { checkFile } from 'upload-guard';

export async function POST(request) {
  const file = (await request.formData()).get('file');

  const { safe, issues } = await checkFile(file); // a File knows its own name
  if (!safe) return Response.json({ issues }, { status: 400 });

  return Response.json({ ok: true });
}
```

## Command line

```bash
npx upload-guard uploads/*.xlsx invoice.pdf
```

```
safe     uploads/report.xlsx
BLOCKED  uploads/budget.xlsm
         macro: Contains macros (xl/vbaProject.bin)
safe     invoice.pdf
```

The exit code is 0 when every file is safe, 1 when any file is blocked and 2 when a file could not be read,
so it can stop a script or a CI job. `--json` prints one JSON object per file, `--allow macro,embedded-object`
accepts those codes, `--max-size 10` sets the largest file in megabytes and `--quiet` prints blocked files
only.

## For AI agents

An agent that reads files people send it has the same problem as a server. Two ways to give it the check,
both inside this package and with no extra dependencies.

### MCP server

`npx upload-guard mcp` runs a [Model Context Protocol](https://modelcontextprotocol.io) server on stdin
and stdout. It offers three tools, `check_file` (a path), `check_file_base64` (content) and
`read_visible_text` (a path), and nothing that writes or deletes. The result also carries the `hidden-content` warning described below, so an agent
can refuse a file with text its user cannot see. Add it to Claude Code with:

```sh
claude mcp add upload-guard -- npx -y upload-guard mcp
```

It is listed in the [MCP Registry](https://registry.modelcontextprotocol.io) as `io.github.PDFCog/upload-guard`.
Add it to any client that takes a JSON configuration, such as Claude Desktop or Cursor:

```json
{
  "mcpServers": {
    "upload-guard": { "command": "npx", "args": ["-y", "upload-guard", "mcp"] }
  }
}
```

It follows protocol revision 2026-07-28 and also answers the `initialize` handshake of earlier
revisions. Tested with the official TypeScript client.

### Tool definitions for your own agent

`upload-guard/ai` exports the same tools as plain objects, in the shape each model API expects, and a
function that runs the call the model makes.

```js
import Anthropic from '@anthropic-ai/sdk';
import { anthropicTools, runTool } from 'upload-guard/ai';

const client = new Anthropic();
const response = await client.messages.create({
  model: 'claude-sonnet-5-6',
  max_tokens: 1024,
  tools: anthropicTools(),
  messages: [{ role: 'user', content: 'Is /srv/uploads/report.xlsx safe to open?' }],
});

for (const block of response.content) {
  if (block.type === 'tool_use') {
    const result = await runTool(block.name, block.input);   // { safe, type, issues }
    // send it back as the tool_result for block.id
  }
}
```

`openaiTools()` gives the same tools for OpenAI-style chat completions, and `tools` is the neutral
form with `name`, `description` and `inputSchema`. `runTool` only accepts an absolute path, and
throws a `TypeError` for an unknown tool or wrong arguments.

## Only the text a person sees

`extractText` checks the file and, when it is safe, also returns its text without the hidden parts. Give a
language model this text instead of the file.

```js
import { extractText } from 'upload-guard';

const { safe, text, truncated, issues } = await extractText('uploads/cv.docx');
```

It works for Word, Excel, PowerPoint and CSV. Left out: text marked or styled as hidden, white text on a
white page or cell, hidden sheets, rows, columns and slides, comments, headers and footers. `text` is `null`
for a PDF (they are checked, but their text is not extracted) and for a file that is not safe. Up to about
2 MB comes back, and `truncated` says when there was more. The text is plain: numbers and dates are as
stored in the file, not as formatted.

## What it catches

| | Code | Meaning |
|---|---|---|
| **Archive** | `zip-bomb`, `too-many-entries` | Unpacks to far more than its size. Counted while unpacking, so faked sizes do not help. |
| | `corrupt`, `duplicate-entry`, `path-traversal` | An archive that two readers could understand differently, or damaged XML. |
| | `xml-entity` | XML that declares its own entities or document type. |
| **Office** | `macro`, `activex`, `embedded-object` | Code or other files carried inside the document. |
| | `external-content`, `unsafe-link` | Pictures, templates, Word fields, web queries and data connections that fetch from another server on open, and links that run code or reach a file server. |
| | `unsafe-formula`, `dde-field` | Formulas and fields that fetch data or start a program. |
| | `unsafe-name`, `huge-range` | Names such as `__proto__`, and cell ranges sized to exhaust memory. |
| **PDF** | `pdf-javascript`, `pdf-launch`, `pdf-active-content` | Scripts, launch actions, rich media and XFA forms. |
| **CSV** | `csv-formula` | A cell that a spreadsheet app would run as a dangerous formula. |
| **Any file** | `type-mismatch`, `unsupported-type`, `legacy-office`, `encrypted` | Not what its name says, or cannot be checked. |
| | `file-too-large`, `timeout`, `check-failed` | The check could not be completed, so the file is not called safe. |

Warnings (`severity: 'warn'`) do not make a file unsafe: `external-reference`, `csv-formula-like` and
`hidden-content`.

`hidden-content` means the file holds something a person does not see but a program reads: a hidden
sheet or slide, text marked or styled as hidden, white text on a white page or cell, cells formatted to
show nothing, or text too small to read. In a PDF it means invisible text (except beside images, where it
is how scanned pages are made searchable), white text with nothing painted behind it, or a tiny font
size. Honest files have these too (about 1 in 30 of the real files tested), so it is a warning. It matters most when a language model will
read the file, because hidden text is where instructions aimed at the model are put. Treat it as
blocking there: `if (result.issues.some((issue) => issue.code === 'hidden-content')) ...`

An Office file inside another one, such as the workbook behind a chart, is checked like the upload itself.
A problem in it is reported with a `part` such as `ppt/embeddings/Workbook1.xlsx > xl/vbaProject.bin`.

Every code is in the exported `ISSUE_CODES` array and in the `IssueCode` type.

## Options

```js
await checkFile(file, {
  filename: 'report.xlsx',        // needed for CSV, and to catch renamed files
  allow: ['macro'],               // accept these codes
  limits: { maxFileBytes: 10 * 1024 * 1024 },
  timeoutMs: 5000,                // Node only, default 10000
  thread: false,                  // Node only: check on the calling thread
});
```

| Limit | Default | |
|---|---|---|
| `maxFileBytes` | 50 MB | Size of the uploaded file |
| `maxEntryBytes` | 128 MB | One part of the archive, unpacked |
| `maxTotalBytes` | 256 MB | All parts together, unpacked |
| `maxEntries` | 5,000 | Number of parts |
| `maxRatio` | 200 | Times a part may expand |
| `maxRangeCells` | 5 million | Cells in ranges |

The defaults are exported as `DEFAULT_LIMITS`. Structural failures of the archive cannot be allowed,
because nothing after them was checked. An unknown option, limit or code throws a `TypeError`, so a
spelling mistake cannot leave a file checked with settings you did not mean.

## Where it runs

**Node 18 or newer, and Bun.** Checks run on up to two background threads, so a file built to be slow does
not hold up your server. A check that passes `timeoutMs` is stopped and reported as `timeout`.

**Browsers.** The same import works with a bundler. `checkFile` takes a `File`, `Blob`, `ArrayBuffer` or
`Uint8Array`. It runs on the calling thread, so call it from a Web Worker to keep the page responsive.

**Cloudflare Workers.** Pass the WebAssembly module in once:

```js
import wasm from 'upload-guard/check.wasm';
import { checkFile, init } from 'upload-guard';

init(wasm);
```

Outside Node there is no time limit, so keep `limits` tight there.

Tested on Node 22, Bun 1.4, Chrome 159 and Cloudflare's local runtime. Deno is untested. If you bundle
your server code, keep `worker.js` and `check.wasm` next to the bundled file.

## What it does not do

- It finds known tricks. It is not an antivirus and does not promise that a file is harmless.
- Spotting hidden text is a set of rules, not a view of the rendered page. Text can also be hidden by
  being covered, placed off the page, or given a colour close to its background, and white text in
  PowerPoint is not judged.
- Old `.doc`, `.xls`, `.ppt` and `.xlsb` files and password-protected files are blocked, not inspected.
- Embedded files other than Office files are blocked by default, which also stops old-style equations. Use
  `allow: ['embedded-object']` if your users need them.
- Word documents pasted from a web page can keep pictures as `INCLUDEPICTURE` fields that point at the
  site. They are blocked as `external-content`, like any picture loaded from another server. Use
  `allow: ['external-content']` to accept them.
- In PDFs it looks for scripts, launch actions, attachments and rich media. It does not judge where
  ordinary links go.

## How it is built

The checks are written in Rust ([`rust/`](https://github.com/PDFCog/upload-guard/tree/main/rust)) and
compiled to one WebAssembly file, `src/check.wasm` (about 160 KB, 65 KB gzipped). Compressed data is scanned
while it is unpacked, 32 KB at a time, so memory stays flat however large the file claims to be.

```bash
npm ci
npm test

rustup target add wasm32-unknown-unknown
npm run build   # only after changing the Rust code: rebuilds src/check.wasm

npm run corpus -- ~/real-files --save before.json     # verdicts for a folder of real files
npm run corpus -- ~/real-files --compare before.json  # what a change blocks or lets through
```

Each release is run against the Apache POI and pdf.js test files, about 2,500 real and deliberately broken
documents, to see what a change newly blocks or lets through. See the
[changelog](https://github.com/PDFCog/upload-guard/blob/main/CHANGELOG.md).

Found a file that gets past it, or a good file that is blocked? Please
[open an issue](https://github.com/PDFCog/upload-guard/issues). If the file could harm others, email
[contact@pdfcog.com](mailto:contact@pdfcog.com) instead.

---

<div align="center">

MIT licensed · Made by [PDFCog](https://pdfcog.com), the PDF API for developers and AI agents

</div>
