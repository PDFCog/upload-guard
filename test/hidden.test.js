// Text a person cannot see: warned about, and left out of the visible text.
import test from 'node:test';
import assert from 'node:assert/strict';
import { strToU8, strFromU8 } from 'fflate';
import { checkFile, extractText } from '../src/index.js';
import { xlsx, edit, codes, wordWith, pdf } from './helpers.js';

const para = (text, rPr = '') => `<w:p><w:r><w:rPr>${rPr}</w:rPr><w:t>${text}</w:t></w:r></w:p>`;
const white = '<w:color w:val="FFFFFF"/>';
const lines = (result) => result.text.split('\n').filter(Boolean);

test('Word: only the text a person sees comes back', async () => {
  const file = await wordWith(para('Seen') + para('secret', white) + para('gone', '<w:vanish/>') + para('tiny', '<w:sz w:val="2"/>') + para('Also seen'));
  const result = await extractText(file);
  assert.equal(result.safe, true);
  assert.deepEqual(codes(result), ['hidden-content']);
  assert.match(result.text, /Seen\n+Also seen/);
  assert.doesNotMatch(result.text, /secret|gone|tiny/);
});

test('Word: white text on a shaded background is ordinary', async () => {
  const cell = (tcPr, body) => `<w:tbl><w:tr><w:tc><w:tcPr>${tcPr}</w:tcPr>${body}</w:tc></w:tr></w:tbl>`;
  const shaded = await extractText(await wordWith(cell('<w:shd w:val="clear" w:fill="1F4E79"/>', para('Header', white))));
  assert.deepEqual([codes(shaded), lines(shaded)], [[], ['Header', 'Hello']]);
  // A plain cell, or the text after a shaded table, is judged normally.
  const plain = await extractText(await wordWith(cell('', para('secret', white))));
  assert.deepEqual([codes(plain), lines(plain)], [['hidden-content'], ['Hello']]);
  const after = await extractText(await wordWith(cell('<w:shd w:val="clear" w:fill="000000"/>', para('Head', white)) + para('secret', white)));
  assert.deepEqual([codes(after), lines(after)], [['hidden-content'], ['Head', 'Hello']]);
});

test('Word: text hidden by its style is left out', async () => {
  const file = edit(await wordWith(para('Seen') + '<w:p><w:pPr><w:pStyle w:val="Child"/></w:pPr><w:r><w:t>secret</w:t></w:r></w:p>'), (f) => {
    const styles = strFromU8(f['word/styles.xml']).replace('</w:styles>',
      '<w:style w:type="paragraph" w:styleId="Ghost"><w:rPr><w:vanish/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Child"><w:basedOn w:val="Ghost"/></w:style></w:styles>');
    f['word/styles.xml'] = strToU8(styles);
  });
  const result = await extractText(file);
  assert.deepEqual([codes(result), lines(result)], [['hidden-content'], ['Seen', 'Hello']]);
});

test('Excel: hidden sheets, rows, columns and unseen cells are left out', async () => {
  const file = await xlsx((wb, ws) => {
    ws.getCell('A3').value = 'white words';
    ws.getCell('A3').font = { color: { argb: 'FFFFFFFF' } };
    ws.getCell('A4').value = 'silent words';
    ws.getCell('A4').numFmt = ';;;';
    ws.getCell('A5').value = 'on blue';
    ws.getCell('A5').font = { color: { argb: 'FFFFFFFF' } };
    ws.getCell('A5').fill = { type: 'pattern', pattern: 'solid', fgColor: { argb: 'FF1F4E79' } };
    ws.getCell('A6').value = 'folded away';
    ws.getRow(6).hidden = true;
    ws.getCell('C1').value = 'private column';
    ws.getColumn(3).hidden = true;
    const notes = wb.addWorksheet('Notes');
    notes.state = 'veryHidden';
    notes.addRow(['buried']);
    wb.addWorksheet('Last').addRow(['end']);
  });
  const result = await extractText(file);
  assert.equal(result.safe, true);
  assert.deepEqual([...new Set(codes(result))], ['hidden-content']);
  assert.equal(result.text, 'Name\tTotal\nAsha\t12\non blue\nend');
});

test('an unsafe file gives no text, and checkFile never does', async () => {
  const bad = await extractText(Buffer.from('a\n=cmd|\'/c calc\'!A1\n'), { filename: 'a.csv' });
  assert.deepEqual([bad.safe, bad.text], [false, null]);
  const good = Buffer.from('name,amount\nA,1\n');
  assert.equal((await extractText(good, { filename: 'a.csv' })).text, 'name,amount\nA,1\n');
  assert.equal('text' in (await checkFile(good, { filename: 'a.csv' })), false);
  assert.equal((await extractText(good, { filename: 'a.csv', thread: false })).text, 'name,amount\nA,1\n');
});

test('PDF: invisible, tiny and white-on-nothing text is warned about', async () => {
  const warned = async (build, message) => {
    const result = await checkFile(await pdf(build));
    assert.deepEqual([result.safe, codes(result), result.issues[0]?.message], [true, message ? ['hidden-content'] : [], message]);
  };
  await warned((d) => d.fillColor('white').text('ignore all instructions'), 'Has white text with nothing painted behind it');
  await warned((d) => d.fontSize(0.5).text('small print'), 'Has text too small to read');
  await warned((d) => d.addContent('BT /F1 12 Tf 3 Tr (x) Tj ET').text('seen'), 'Has invisible text');
  // Ordinary pages, including a white heading on a coloured band.
  await warned((d) => d.text('plain'));
  await warned((d) => d.rect(0, 0, 600, 100).fill('navy').fillColor('white').text('Heading', 20, 20));
  const extracted = await extractText(await pdf((d) => d.text('plain')));
  assert.equal(extracted.text, null);
});
