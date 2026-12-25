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

[Quick start](#quick-start) · [Examples](#examples) · [What it catches](#what-it-catches) · [Options](#options) · [Where it runs](#where-it-runs) · [Limits](#what-it-does-not-do)

</div>

---

Parsers such as exceljs, mammoth and pdf-lib trust the file they are given. A 200 KB spreadsheet can unpack
to 200 MB and exhaust a server's memory, and a document can carry macros, scripts or links that fetch
content when it is opened. `upload-guard` reads the file first, without running anything in it, and tells
you whether to go on.

- **One function.** Pass a file, get `safe` and a list of reasons.
- **No runtime dependencies.** A Rust core in one 120 KB WebAssembly file. Nothing is compiled on install.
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

`checkFile` takes a path, `Buffer` or `Uint8Array`. For a file with macros it returns:

```js
{
  safe: false,
  type: 'xlsx',
  issues: [
    { code: 'macro', severity: 'block', message: 'Contains macros', part: 'xl/vbaProject.bin' },
  ],
}
```

A problem with the file is always reported in the result. `checkFile` only throws for a missing path or
a wrong argument.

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
  const bytes = new Uint8Array(await file.arrayBuffer());

  const { safe, issues } = await checkFile(bytes, { filename: file.name });
  if (!safe) return Response.json({ issues }, { status: 400 });

  return Response.json({ ok: true });
}
```

To check files on your own computer, clone the repository and run
[`examples/check-files.mjs`](https://github.com/PDFCog/upload-guard/blob/main/examples/check-files.mjs).

## What it catches

| | Code | Meaning |
|---|---|---|
| **Archive** | `zip-bomb`, `too-many-entries` | Unpacks to far more than its size. Counted while unpacking, so faked sizes do not help. |
| | `corrupt`, `duplicate-entry`, `path-traversal` | An archive that two readers could understand differently, or damaged XML. |
| | `xml-entity` | XML that declares its own entities or document type. |
| **Office** | `macro`, `activex`, `embedded-object` | Code or other files carried inside the document. |
| | `external-content`, `unsafe-link` | Content fetched from another server on open, or links that run code. |
| | `unsafe-formula`, `dde-field` | Formulas and fields that fetch data or start a program. |
| | `unsafe-name`, `huge-range` | Names such as `__proto__`, and cell ranges sized to exhaust memory. |
| **PDF** | `pdf-javascript`, `pdf-launch`, `pdf-active-content` | Scripts, launch actions, rich media and XFA forms. |
| **CSV** | `csv-formula` | A cell that a spreadsheet app would run as a dangerous formula. |
| **Any file** | `type-mismatch`, `unsupported-type`, `legacy-office`, `encrypted` | Not what its name says, or cannot be checked. |
| | `file-too-large`, `timeout`, `check-failed` | The check could not be completed, so the file is not called safe. |

Warnings (`severity: 'warn'`) do not make a file unsafe: `external-reference`, `csv-formula-like`, and an
embedded Office file such as the data behind a chart.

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
because nothing after them was checked.

## Where it runs

**Node 18 or newer, and Bun.** Checks run on up to two background threads, so a file built to be slow does
not hold up your server. A check that passes `timeoutMs` is stopped and reported as `timeout`.

**Browsers.** The same import works with a bundler. `checkFile` also takes a `File`, `Blob` or
`ArrayBuffer`. It runs on the calling thread, so call it from a Web Worker to keep the page responsive.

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
- Old `.doc`, `.xls`, `.ppt` and `.xlsb` files and password-protected files are blocked, not inspected.
- Embedded files are blocked by default, which also stops old-style equations. Use
  `allow: ['embedded-object']` if your users need them.

## How it is built

The checks are written in Rust ([`rust/`](https://github.com/PDFCog/upload-guard/tree/main/rust)) and
compiled to one WebAssembly file, `src/check.wasm` (about 120 KB, 50 KB gzipped). Compressed data is scanned
while it is unpacked, 32 KB at a time, so memory stays flat however large the file claims to be.

```bash
npm ci
npm test

rustup target add wasm32-unknown-unknown
npm run build   # only after changing the Rust code: rebuilds src/check.wasm
```

Found a file that gets past it, or a good file that is blocked? Please
[open an issue](https://github.com/PDFCog/upload-guard/issues). If the file could harm others, email
[contact@pdfcog.com](mailto:contact@pdfcog.com) instead.

---

<div align="center">

MIT licensed · Made by [PDFCog](https://pdfcog.com), the PDF API for developers and AI agents

</div>
