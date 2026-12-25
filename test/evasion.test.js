// Files built to get past the checks. Each was found by trying it against 0.1.1
// and against real readers: pdf.js for PDFs, Word's and Excel's rules for the rest.
import test from 'node:test';
import assert from 'node:assert/strict';
import { strToU8 } from 'fflate';
import { checkFile } from '../src/index.js';
import { xlsx, edit, replace, codes, blocks, passes, wordWith, field, objectStreamPdf } from './helpers.js';

const named = { filename: 'a.csv' };
const formula = async (text) => edit(await xlsx((wb, ws) => { ws.getCell('B3').value = { formula: 'SUM(B2:B2)', result: 12 }; }),
  (f) => replace(f, 'xl/worksheets/sheet1.xml', '<f>SUM(B2:B2)</f>', `<f>${text}</f>`));

test('a script hidden in a PDF object stream is found however the stream is stored', async () => {
  await blocks(objectStreamPdf(), 'pdf-javascript');
  await blocks(objectStreamPdf({ encode: 'none' }), 'pdf-javascript');
  // Stored in a way that is not unpacked here: blocked because it cannot be read.
  await blocks(objectStreamPdf({ encode: 'hex' }), 'corrupt');
  await blocks(objectStreamPdf({ encode: 'predictor' }), 'corrupt');
  // The same, with the dictionary dressed up so that it is harder to recognise.
  await blocks(objectStreamPdf({ encode: 'hex', dict: '/Type /ObjStm /X (obj)' }), 'corrupt');
  await blocks(objectStreamPdf({ encode: 'hex', dict: `/Type /ObjStm /Pad (${'A'.repeat(5000)})` }), 'corrupt');
  await blocks(objectStreamPdf({ encode: 'hex', dict: '' }), 'corrupt');
  await blocks(objectStreamPdf({ encode: 'hex-indirect' }), 'corrupt');
  await blocks(objectStreamPdf({ encode: 'predictor', dict: '' }), 'corrupt');
  await blocks(objectStreamPdf({ encode: 'predictor', dict: '/X (obj) /Y (<<) /Z (\\))' }), 'corrupt');
  await blocks(objectStreamPdf({ dict: '' }), 'pdf-javascript');
  // Readers skip to the next line after "stream", so spaces there change nothing.
  const spaced = Buffer.from(objectStreamPdf().toString('latin1').replace('>>\nstream\n', '>>\nstream  \r\n'), 'latin1');
  await blocks(spaced, 'pdf-javascript');
});

test('PDF object streams with nothing dangerous in them pass', async () => {
  const objects = [[1, '<< /Type /Catalog /Pages 3 0 R >>'], [2, '<< /Producer (x) >>']];
  await passes(objectStreamPdf({ objects }), 'pdf');
  await passes(objectStreamPdf({ objects, encode: 'none' }), 'pdf');
});

test('CSV formulas cannot hide behind padding or other spellings', async () => {
  await blocks(Buffer.from('a,b\n=DDE("cmd";"/C calc";"!A0"),1\n'), 'csv-formula', named);
  await blocks(Buffer.from(`a,b\n=${'1+'.repeat(3000)}cmd|' /C calc'!A0,1\n`), 'csv-formula', named);
  await blocks(Buffer.from(`=1${' '.repeat(5000)}+HYPERLINK("http://x","y")\n`), 'csv-formula', named);
  await blocks(Buffer.from('=_xlfn.WEBSERVICE ("http://x")\n'), 'csv-formula', named);
  await blocks(Buffer.from('@SUM(1)+IMPORTXML("http://x","//a")\n'), 'csv-formula', named);
  // A bar in ordinary text is not a DDE link.
  const text = await checkFile(Buffer.from('note,qty\n- call John | Mary,2\n-5,+3.2%\n'), named);
  assert.deepEqual([text.safe, codes(text)], [true, []]);
});

test('Word fields that fetch content or point at a file server', async () => {
  await blocks(await wordWith(field(' INCLUDEPICTURE "http://tracker.example/x.png" \\d ')), 'external-content');
  await blocks(await wordWith(field(' INCLUDETEXT "\\\\\\\\server\\\\share\\\\a.docx" ')), 'external-content');
  await blocks(await wordWith('<w:p><w:fldSimple w:instr=" INCLUDEPICTURE &quot;http://tracker.example/x.png&quot; "/></w:p>'), 'external-content');
  // The address is built by a nested field, so it cannot be known here.
  await blocks(await wordWith(field(' INCLUDEPICTURE ').replace('</w:instrText>', '</w:instrText></w:r><w:r><w:fldChar w:fldCharType="begin"/>')), 'external-content');
  await blocks(await wordWith(field(' HYPERLINK "\\\\\\\\server\\\\share\\\\a" ')), 'unsafe-link');
  await blocks(await wordWith(field(' HYPERLINK "ms-msdt:/id PCWDiagnostic" ')), 'unsafe-link');
  await blocks(await wordWith(field(`${' '.repeat(70)}DDEAUTO c:\\\\windows\\\\system32\\\\cmd.exe "/k calc" `)), 'dde-field');
  // Ordinary fields are left alone, and a picture on the same disk only warns.
  await passes(await wordWith(field(' HYPERLINK "https://example.com" \\o "tip" ') + field(' PAGE \\* MERGEFORMAT ') + field(' TOC \\o "1-3" \\h ')), 'docx');
  const local = await checkFile(await wordWith(field(' INCLUDEPICTURE "C:\\\\photos\\\\a.png" \\* MERGEFORMATINET ')));
  assert.deepEqual([local.safe, codes(local)], [true, ['external-reference']]);
});

test('Excel formulas, connections and relationships', async () => {
  await blocks(await formula(`1+${' '.repeat(70_000)}WEBSERVICE("http://x")`), 'unsafe-formula');
  const query = (attrs, inner) => `<connections><connection id="1" name="q" type="4" ${attrs}>${inner}</connection></connections>`;
  await blocks(edit(await xlsx(), (f) => { f['xl/connections.xml'] = strToU8(query('', '<webPr url="http://x.example/q"/>')); }), 'external-content');
  await blocks(edit(await xlsx(), (f) => { f['xl/connections.xml'] = strToU8(query('refreshOnLoad="1"', '<dbPr connection="Provider=x"/>')); }), 'external-content');
  const quiet = await checkFile(edit(await xlsx(), (f) => { f['xl/connections.xml'] = strToU8(query('', '<dbPr connection="Provider=x"/>')); }));
  assert.deepEqual([quiet.safe, codes(quiet)], [true, ['external-reference']]);
  // Two answers to whether the picture is inside the file: readers disagree, so it is refused.
  await blocks(edit(await xlsx(), (f) => {
    f['xl/worksheets/_rels/sheet1.xml.rels'] = strToU8('<Relationships><Relationship Id="a" Type="http://x/image" Target="http://x.example/a.png" TargetMode="Internal" TargetMode="External"/></Relationships>');
  }), 'corrupt');
});

test('an Office file inside an Office file is checked too', async () => {
  const inner = await xlsx();
  const holding = (embedded, name = 'xl/embeddings/Workbook1.xlsx') => xlsx().then((outer) => edit(outer, (f) => { f[name] = embedded; }));
  await passes(await holding(inner), 'xlsx');
  const macro = edit(inner, (f) => { f['xl/vbaProject.bin'] = strToU8('x'); });
  const r = await checkFile(await holding(macro));
  assert.deepEqual([r.safe, r.issues.map((i) => [i.code, i.part])], [false, [['macro', 'xl/embeddings/Workbook1.xlsx > xl/vbaProject.bin']]]);
  // Hidden under another name, or not an Office file at all.
  await blocks(await holding(macro, 'xl/media/image1.png'), 'macro');
  await blocks(await holding(strToU8('PK\x03\x04 not really a zip')), 'embedded-object');
  await blocks(await holding(strToU8('MZ')), 'embedded-object');
  // A bomb one level down counts against the same limits.
  const bomb = edit(inner, (f) => { f['xl/worksheets/sheet1.xml'] = new Uint8Array(20 * 1024 * 1024).fill(32); });
  await blocks(await holding(bomb), 'zip-bomb', { limits: { maxTotalBytes: 10 * 1024 * 1024 } });
  // Three levels down is too deep to follow.
  await blocks(await holding(await holding(await holding(inner))), 'embedded-object');
});

test('bytes after the end of a ZIP are accepted, a second directory is not', async () => {
  const ok = await xlsx();
  await passes(Buffer.concat([ok, Buffer.from('\n')]), 'xlsx');
  await passes(Buffer.concat([ok, Buffer.from('\r\n\r\n')]), 'xlsx');
  // Two end records: one whose comment runs exactly to the end of the file and
  // swallows the other. Some readers use the first, others the second.
  const first = Buffer.from(ok.subarray(ok.length - 22));
  first.writeUInt16LE(1, 10);
  first.writeUInt16LE(22 + 1, 20);
  const fake = Buffer.concat([ok.subarray(0, ok.length - 22), first, ok.subarray(ok.length - 22), Buffer.from('\n')]);
  const r = await checkFile(fake);
  assert.deepEqual(r.issues.map((i) => i.message), ['ZIP has more than one directory']);
});

test('text built to slow the PDF dictionary reader down is handled quickly', async () => {
  const n = 300_000;
  const start = Date.now();
  await checkFile(Buffer.from(`%PDF-1.7\n${'<</N 1/First 1>>stream\nx '.repeat(n)}`));
  await checkFile(Buffer.from(`%PDF-1.7\n${'<</N 1/First 1/Filter/X>>stream\nx endstream '.repeat(n)}`));
  await checkFile(Buffer.from(`%PDF-1.7\n${'( < stream\n'.repeat(n)}`));
  assert.ok(Date.now() - start < 5000, `took ${Date.now() - start} ms`);
});
