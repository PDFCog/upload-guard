# Changelog

## 0.3.0

- `extractText` returns a safe Office or CSV file's text without the parts a person cannot see. The MCP
  server and `upload-guard/ai` offer it as `read_visible_text`.
- `hidden-content` now also warns about white text on a white page or cell, text hidden by its Word style,
  Excel cells formatted to show nothing, and, in PDFs, invisible, tiny and white-on-nothing text.

## 0.2.2

- Republished so the README shows on npmjs.com again (the 0.2.1 page showed no README). No code changes.

## 0.2.1

- `mcpName` in package.json and a `server.json`, so the local MCP server (`npx -y upload-guard mcp`) can be listed in the
  official MCP Registry as `io.github.PDFCog/upload-guard`. No code changes.

## 0.2.0

Found by running 0.1.1 against 2,569 real files (the Apache POI and pdf.js test sets) and by building
files meant to get past it. Every case below is now a test.

### Dangerous files that 0.1.1 let through

- **PDF:** a script inside an object stream was missed when the stream was stored as hex or with a
  predictor and its dictionary was disguised: a string holding the word `obj`, 5 KB of padding, no
  `/Type`, or a `/Filter` kept in another object. pdf.js opens all of these and sees the script. The
  dictionary is now read with a real tokenizer, and any stream with `/N` and `/First` counts as an object
  stream, as it does for PDF readers.
- **CSV:** a formula longer than 4,096 characters was only checked up to that point, so padding hid the
  dangerous part. `=DDE(...)` was not recognised. Cells are now read to the end.
- **Word:** fields that load content from another server (`INCLUDEPICTURE`, `INCLUDETEXT`, `IMPORT`,
  `LINK`), `HYPERLINK` fields that point at a file server or a script, and a `DDEAUTO` field with 64
  spaces in front of it.
- **Excel:** web queries and data connections that refresh on open (`xl/connections.xml`), and a
  formula padded past 64 KB.
- **All Office files:** a relationship with the same attribute twice, which strict and loose readers
  understand differently, is refused. An Office file embedded in another one, such as the workbook
  behind a chart, is now checked like the upload itself, two levels down. Before, it only got a warning.
  Any other ZIP inside the file is reported as `embedded-object`.

### Good files that 0.1.1 blocked

- A ZIP with a stray byte or two after its end, which browsers and mail gateways often add, was reported
  as `corrupt`. Five of the 686 real Office files tested were hit by this. Bytes after the end are now
  accepted, and a file with two end records that disagree is refused.
- A CSV text cell such as `- call John | Mary` was blocked as `csv-formula`. A `|` now needs a `!` after
  it, as a DDE link does.

### New

- **`hidden-content` warning:** a hidden sheet or slide, Word text marked as hidden, or text of one
  point or smaller. A person does not see these, and a language model reading the file does. It is a
  warning because honest files have them too: 16 of 757 real Office files tested.
- **For AI agents:** `npx upload-guard mcp` runs a Model Context Protocol server with two tools,
  `check_file` and `check_file_base64`, for Claude, Cursor and other agents. `upload-guard/ai` exports
  the same tools as plain objects for the Claude and OpenAI-style APIs, with `runTool` to run the call.
  No dependencies were added.
- `npx upload-guard report.xlsx` checks files from the command line, with `--json`, `--allow`,
  `--max-size` and `--quiet`. The exit code is 0 when every file is safe and 1 when one is blocked.
- `require('upload-guard')` works, on every supported Node version.
- In Node, `checkFile` also takes a `File`, `Blob` or `ArrayBuffer`, so the value from
  `request.formData()` can be passed as it is. A `File` supplies its own name.
- `ISSUE_CODES` lists every code, and the types have an `IssueCode` union, so `allow` and
  `issue.code` are checked by TypeScript.
- A wrong option is now a `TypeError`: an unknown option or limit, a limit that is not a number, or an
  `allow` code that does not exist. Before, a misspelt code was ignored and the file stayed blocked.
- A `Blob` larger than `maxFileBytes` is refused before it is read into memory.
- `npm run corpus -- <folder>` checks a folder of real files and compares verdicts between two builds.

### Changed

- The embedded Office file warning (`embedded-object`, severity `warn`) is gone, because those files are
  now checked. A problem inside one is reported with a `part` such as
  `ppt/embeddings/Workbook1.xlsx > xl/vbaProject.bin`.
- A check thread that stops on its own now reports `check-failed` and no longer leaves the caller waiting.

## 0.1.1

- Fuller README with examples.

## 0.1.0

- First release.
