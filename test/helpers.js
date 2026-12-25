// Builders for the files used in tests, and two assertions.
import assert from 'node:assert/strict';
import { deflateSync } from 'node:zlib';
import { zipSync, unzipSync, strToU8, strFromU8 } from 'fflate';
import ExcelJS from 'exceljs';
import PDFKit from 'pdfkit';
import * as docx from 'docx';
import { checkFile } from '../src/index.js';

export async function xlsx(build) {
  const wb = new ExcelJS.Workbook();
  const ws = wb.addWorksheet('Data');
  ws.addRow(['Name', 'Total']);
  ws.addRow(['Asha', 12]);
  build?.(wb, ws);
  return Buffer.from(await wb.xlsx.writeBuffer());
}
export const word = (children) => docx.Packer.toBuffer(new docx.Document({ sections: [{ children }] }));
export function edit(buf, change) {
  const files = unzipSync(buf);
  change(files);
  return Buffer.from(zipSync(files));
}
export const replace = (files, part, a, b) => {
  const before = strFromU8(files[part]);
  const after = before.replace(a, b);
  assert.notEqual(after, before, `fixture edit did nothing in ${part}`);
  files[part] = strToU8(after);
};
export function pdf(build) {
  return new Promise((resolve) => {
    const d = new PDFKit();
    const out = [];
    d.on('data', (c) => out.push(c)).on('end', () => resolve(Buffer.concat(out)));
    build(d);
    d.end();
  });
}
export const codes = (r) => r.issues.map((i) => i.code);
export async function blocks(buf, code, options) {
  const r = await checkFile(buf, options);
  assert.equal(r.safe, false);
  assert.ok(codes(r).includes(code), `expected ${code}, got ${codes(r)}`);
}
export async function passes(buf, type, options) {
  const r = await checkFile(buf, options);
  assert.deepEqual([r.type, r.safe, r.issues], [type, true, []]);
}


/** A Word file with `xml` added at the start of its body. */
export async function wordWith(xml) {
  return edit(await word([new docx.Paragraph('Hello')]), (f) => replace(f, 'word/document.xml', '<w:body>', `<w:body>${xml}`));
}

/** The XML of a Word field with the given code, as Word writes it. */
export const field = (code) => '<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r>'
  + `<w:r><w:instrText xml:space="preserve">${code}</w:instrText></w:r>`
  + '<w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>x</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>';

const SCRIPT = [
  [1, '<< /Type /Catalog /Pages 3 0 R /OpenAction 2 0 R >>'],
  [2, '<< /S /JavaScript /JS (app.alert\\(1\\)) >>'],
];
const latin1 = (text) => Buffer.from(text, 'latin1');

/**
 * A PDF whose catalog and open action sit inside an object stream, the way
 * modern PDFs store them. pdf.js opens every variant and runs the script.
 * `encode` chooses how the object stream is stored, `dict` is put at the
 * start of its dictionary, and `objects` replaces what it holds.
 */
export function objectStreamPdf({ encode = 'flate', dict = '/Type /ObjStm', objects = SCRIPT } = {}) {
  let index = '';
  let body = '';
  for (const [number, text] of objects) {
    index += `${number} ${body.length} `;
    body += `${text} `;
  }
  let data = latin1(index + body);
  let filter = '/Filter /FlateDecode';
  const loose = [];
  if (encode === 'flate') data = deflateSync(data);
  else if (encode === 'none') filter = '';
  else if (encode === 'hex' || encode === 'hex-indirect') {
    data = latin1(`${data.toString('hex')}>`);
    filter = encode === 'hex' ? '/Filter /ASCIIHexDecode' : '/Filter 9 0 R';
    if (encode === 'hex-indirect') loose.push([9, '/ASCIIHexDecode']);
  } else if (encode === 'predictor') {
    // PNG "up" rows: each byte is stored as its difference from the row above.
    const columns = 8;
    const rows = [];
    let above = Buffer.alloc(columns);
    for (let i = 0; i < data.length; i += columns) {
      const row = Buffer.alloc(columns, 32);
      data.copy(row, 0, i, Math.min(i + columns, data.length));
      rows.push(Buffer.from([2, ...row.map((byte, j) => (byte - above[j]) & 255)]));
      above = row;
    }
    data = deflateSync(Buffer.concat(rows));
    filter += ` /DecodeParms << /Predictor 12 /Columns ${columns} >>`;
  }

  const parts = [latin1('%PDF-1.7\n%\xe2\xe3\xcf\xd3\n')];
  const offsets = {};
  let length = parts[0].length;
  const add = (number, bytes) => {
    offsets[number] = length;
    parts.push(bytes);
    length += bytes.length;
  };
  add(3, latin1('3 0 obj\n<< /Type /Pages /Kids [4 0 R] /Count 1 >>\nendobj\n'));
  add(4, latin1('4 0 obj\n<< /Type /Page /Parent 3 0 R /MediaBox [0 0 200 200] >>\nendobj\n'));
  for (const [number, text] of loose) add(number, latin1(`${number} 0 obj\n${text}\nendobj\n`));
  add(5, Buffer.concat([
    latin1(`5 0 obj\n<< ${dict} /N ${objects.length} /First ${index.length} ${filter} /Length ${data.length} >>\nstream\n`),
    data,
    latin1('\nendstream\nendobj\n'),
  ]));
  offsets[6] = length;

  // The cross-reference stream: type, offset or stream number, index.
  const size = 10;
  const table = Buffer.alloc(size * 4);
  const entry = (number, type, a, b) => {
    table[number * 4] = type;
    table.writeUInt16BE(a, number * 4 + 1);
    table[number * 4 + 3] = b;
  };
  entry(0, 0, 0, 255);
  objects.forEach(([number], i) => entry(number, 2, 5, i));
  for (const [number, offset] of Object.entries(offsets)) entry(Number(number), 1, offset, 0);
  parts.push(
    latin1(`6 0 obj\n<< /Type /XRef /Size ${size} /W [1 2 1] /Root 1 0 R /Length ${table.length} >>\nstream\n`),
    table,
    latin1(`\nendstream\nendobj\nstartxref\n${length}\n%%EOF\n`),
  );
  return Buffer.concat(parts);
}
