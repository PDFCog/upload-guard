<div align="center">

# upload-guard

**Check an uploaded Excel, Word, PowerPoint, PDF or CSV file before your parser opens it.**

[![npm](https://img.shields.io/npm/v/upload-guard?color=cb3837&logo=npm)](https://www.npmjs.com/package/upload-guard)
[![ci](https://github.com/PDFCog/upload-guard/actions/workflows/ci.yml/badge.svg)](https://github.com/PDFCog/upload-guard/actions/workflows/ci.yml)
[![dependencies](https://img.shields.io/badge/dependencies-0-brightgreen)](package.json)
[![install size](https://img.shields.io/badge/package-57%20kB-blue)](https://www.npmjs.com/package/upload-guard)
[![license](https://img.shields.io/badge/license-MIT-green)](LICENSE)

Rust core · one small WebAssembly file · Node, Bun, browsers and Cloudflare Workers

</div>

---

Parsers such as exceljs, mammoth and pdf-lib trust the file they are given. A small
crafted workbook can exhaust a server's memory, and a document can carry macros,
scripts or links that fetch content when it is opened. `upload-guard` reads the file
first, without running anything in it, and tells you whether to go on.

```sh
npm install upload-guard
```

```js
import { checkFile } from 'upload-guard';

const result = await checkFile(upload.buffer, { filename: upload.originalname });
if (!result.safe) return res.status(400).json(result.issues);

// Only now hand the file to exceljs, mammoth, pdf-lib and so on.
```

`checkFile` takes a path, `Buffer` or `Uint8Array`. A problem with the file is always
reported in the result. It only throws for a missing path or a wrong argument.

```js
{
  safe: false,
  type: 'xlsx',
  issues: [{ code: 'macro', severity: 'block', message: 'Contains macros', part: 'xl/vbaProject.bin' }]
}
```

## What it looks for

| Code | Meaning |
| --- | --- |
| `zip-bomb`, `too-many-entries` | Unpacks to far more than its size. Counted while unpacking, so faked sizes do not help. |
| `corrupt`, `duplicate-entry`, `path-traversal` | An archive that two readers could understand differently, or damaged XML. |
| `xml-entity` | XML that declares its own entities or document type. |
| `macro`, `activex`, `embedded-object` | Code or other files carried inside the document. |
| `external-content`, `unsafe-link` | Content fetched from another server on open, or links that run code. |
| `unsafe-formula`, `dde-field` | Formulas and fields that fetch data or start a program. |
| `unsafe-name`, `huge-range` | Names such as `__proto__`, and cell ranges sized to exhaust memory. |
| `pdf-javascript`, `pdf-launch`, `pdf-active-content` | Scripts, launch actions, rich media and XFA forms in a PDF. |
| `encrypted`, `legacy-office`, `unsupported-type`, `type-mismatch` | Files that cannot be checked, or are not what their name says. |
| `csv-formula` | A CSV cell that a spreadsheet app would run as a dangerous formula. |

Warnings (`severity: 'warn'`) do not make a file unsafe: `external-reference`,
`csv-formula-like`, and an embedded Office file such as the data behind a chart.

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

Default limits are exported as `DEFAULT_LIMITS`: 50 MB file, 128 MB per part,
256 MB unpacked in total, 5,000 parts, 200 times expansion, 5 million cells in ranges.
Structural failures of the archive cannot be allowed, because nothing after them was checked.

## Where it runs

**Node 18 or newer, and Bun.** Checks run on up to two background threads, so a file
built to be slow does not hold up your server. A check that passes `timeoutMs` is
stopped and reported as `timeout`.

**Browsers.** The same import works with a bundler. `checkFile` also takes a `File`,
`Blob` or `ArrayBuffer`. It runs on the calling thread, so call it from a Web Worker
to keep the page responsive.

**Cloudflare Workers.** Pass the WebAssembly module in once:

```js
import wasm from 'upload-guard/check.wasm';
import { checkFile, init } from 'upload-guard';

init(wasm);
```

Outside Node there is no time limit, so keep `limits` tight there.

## What it does not do

- It finds known tricks. It is not an antivirus and does not promise that a file is harmless.
- Old `.doc`, `.xls`, `.ppt` and `.xlsb` files and password-protected files are blocked, not inspected.
- Embedded files are blocked by default, which also stops old-style equations. Use `allow: ['embedded-object']` if your users need them.
- If you bundle your server code, keep `worker.js` and `check.wasm` next to the bundled file.
- Tested on Node 22, Bun 1.4, Chrome 159 and Cloudflare's local runtime. Deno is untested.

## How it is built


The checks are written in Rust (`rust/`) and compiled to one WebAssembly file,
`src/check.wasm` (about 120 KB, 50 KB gzipped). There are no runtime dependencies and
nothing is compiled on install. Compressed data is scanned while it is unpacked,
32 KB at a time, so memory stays flat however large the file claims to be.

```sh
rustup target add wasm32-unknown-unknown
npm run build   # rebuilds src/check.wasm
npm test
```

## License

MIT. Built by [PDFCog](https://pdfcog.com), the PDF API for developers and AI agents.
