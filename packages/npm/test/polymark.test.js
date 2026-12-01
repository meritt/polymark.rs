import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { test } from 'node:test';

const consumer = process.env.POLYMARK_PACKAGE;
const { PolymarkError, load } = consumer ? await import('@meritt/polymark-wasm') : await import('../dist/polymark.js');
const wasm = consumer
  ? new URL(import.meta.resolve('@meritt/polymark-wasm/polymark.wasm'))
  : new URL('../dist/polymark.wasm', import.meta.url);
const module = await WebAssembly.compile(await readFile(wasm));
const polymark = await load(module);
const manifest = JSON.parse(await readFile(new URL('package.json', wasm), 'utf8'));
const { version } = consumer ? manifest : JSON.parse(await readFile(new URL('../package.json', import.meta.url), 'utf8'));
const corpusPath = process.env.POLYMARK_CORPUS ?? new URL('../../../testdata/cases.json', import.meta.url);
const corpus = JSON.parse(await readFile(corpusPath, 'utf8'));

const hasCode = code => error => error instanceof PolymarkError && error.code === code;

function observeInstances(t, wrap) {
  const Native = WebAssembly.Instance;
  let count = 0;
  t.mock.method(WebAssembly, 'Instance', function (compiled) {
    const x = new Native(compiled).exports;
    return { exports: { ...x, ...wrap(x, ++count) } };
  });
  return () => count;
}

test('replays the shared corpus', () => {
  assert.equal(corpus.format, 2);
  for (const operation of ['cast', 'clean']) {
    assert.ok(corpus[operation].length > 0);
    for (const c of corpus[operation]) {
      const text = (c.prefix ?? '') + c.input.repeat(c.repeat ?? 1) + (c.suffix ?? '');
      const run = () => operation === 'cast' ? polymark.cast(text, c.from, c.to) : polymark.clean(text);
      if (Object.hasOwn(c.want, 'error')) assert.throws(run, hasCode(c.want.error), c.name);
      else assert.deepEqual(run(), c.want, c.name);
    }
  }
});

test('ships the declaration referenced by the package exports', async () => {
  assert.equal(manifest.types, manifest.exports['.'].types);
  const types = await readFile(new URL(manifest.types, wasm), 'utf8');
  assert.match(types, /export function load\(/);
});

test('public operations return synchronous reports from a compiled module', () => {
  assert.equal(polymark.version, version);
  assert.equal('transform' in polymark, false);
  assert.equal('cleanWithReport' in polymark, false);
  assert.deepEqual(polymark.clean(''), { result: '', plain: '', warnings: {} });
  assert.deepEqual(polymark.cast('', 'plain', 'html'), { result: '', warnings: {} });
  assert.deepEqual(polymark.cast('', 'plain', 'rich'), { result: '', plain: '', warnings: {} });
  assert.deepEqual(polymark.cast('  ', 'plain', 'plain'), { result: '', warnings: {} });
  assert.equal(polymark.clean('<p>a<br>b</p><p>c</p>').plain, 'a\nb\n\nc');
  assert.deepEqual(polymark.clean('<p>Встреча <img src="plan.png" alt="схема"> завтра</p>').warnings, { images: 1, attributes: 1 });
  assert.throws(() => polymark.cast('', 'telegram', 'html'), hasCode('format'));
  assert.throws(() => polymark.cast('a', 42, 'html'), hasCode('invalid_argument'));
  assert.throws(() => polymark.clean(false), hasCode('invalid_argument'));
  assert.throws(() => polymark.cast('a\ud800', 'plain', 'html'), hasCode('unicode'));
  assert.throws(() => polymark.clean('\ud800'), hasCode('unicode'));
  assert.deepEqual(polymark.cast('**a**', 'markdown', 'rich'), { result: '<p><strong>a</strong></p>', plain: 'a', warnings: {} });
});

test('refuses invalid text before UTF-8 encoding', t => {
  const oversized = 'x'.repeat(2_000_001);
  t.mock.method(TextEncoder.prototype, 'encode', () => assert.fail('oversized input reached encoder'));
  assert.throws(() => polymark.cast('x'.repeat(30_001), 'plain', 'html'), hasCode('too_large'));
  assert.throws(() => polymark.cast(oversized, 'rich', 'plain'), hasCode('too_large'));
  assert.throws(() => polymark.clean(oversized), hasCode('too_large'));
  assert.throws(() => polymark.clean('a\0b'), hasCode('unicode'));
  assert.throws(() => polymark.cast('a\0b', 'plain', 'html'), hasCode('unicode'));
});

test('enforces input, structure and output budgets independently', () => {
  const visible = '😀'.repeat(15_000);
  assert.equal(polymark.cast(visible, 'plain', 'plain').result.length, 30_000);
  assert.equal(polymark.cast(`<p>${visible}</p>`, 'rich', 'plain').result.length, 30_000);
  assert.throws(() => polymark.cast(`<p>${visible}x</p>`, 'rich', 'plain'), hasCode('too_large'));
  const raw = `x<!--${' '.repeat(2_000_000 - 8)}-->`;
  assert.equal(polymark.clean(raw).plain, 'x');
  const comment = n => `x<!--${'<'.repeat(n - 1)}-->`;
  assert.equal(polymark.cast(comment(2_000), 'html', 'plain').result, 'x');
  assert.throws(() => polymark.cast(comment(2_001), 'html', 'plain'), hasCode('htmlLimit'));
  assert.equal(polymark.clean(comment(50_000)).plain, 'x');
  assert.throws(() => polymark.clean(comment(50_001)), hasCode('htmlLimit'));
  assert.throws(() => polymark.cast('a\n\n'.repeat(2_501), 'plain', 'html'), hasCode('too_complex'));
  assert.throws(() => polymark.cast('> '.repeat(20) + 'x', 'markdown', 'html'), hasCode('too_complex'));

  const table = (rows, cols) => `<table>${(`<tr>${'<td>x</td>'.repeat(cols)}</tr>`).repeat(rows)}</table>`;
  assert.ok(polymark.cast(table(100, 1), 'html', 'html').result);
  assert.throws(() => polymark.cast(table(101, 1), 'html', 'html'), hasCode('table'));
  assert.ok(polymark.cast(table(1, 20), 'html', 'html').result);
  assert.throws(() => polymark.cast(table(1, 21), 'html', 'html'), hasCode('table'));
  assert.equal(polymark.cast('&'.repeat(29_993) + '<'.repeat(7), 'plain', 'html').result.length, 150_000);
  assert.throws(() => polymark.cast('&'.repeat(29_994) + '<'.repeat(6), 'plain', 'html'), hasCode('output'));
});

test('forwards domain error codes and positions without replacing the instance', async t => {
  const count = observeInstances(t, () => ({}));
  const p = await load(module);
  for (const code of ['too_large', 'too_complex', 'htmlLimit', 'table', 'output', 'unicode', 'format', 'representation', 'unsupported']) {
    const response = t.mock.method(TextDecoder.prototype, 'decode', () => JSON.stringify({ error: code, at: 4 }), { times: 1 });
    assert.throws(() => p.cast('x', 'plain', 'plain'), error => hasCode(code)(error) && error.at === 4);
    response.mock.restore();
    assert.deepEqual(p.cast('x', 'plain', 'plain'), { result: 'x', warnings: {} });
  }
  assert.equal(count(), 1);
});

test('retires a trapped instance and serves the next call without a fetch or replay', async t => {
  t.mock.method(globalThis, 'fetch', () => assert.fail('unexpected fetch'));
  let casts = 0;
  let frees = 0;
  const count = observeInstances(t, (x, instance) => ({
    polymark_cast(...args) {
      casts++;
      if (instance === 1) throw new WebAssembly.RuntimeError('test trap');
      x.polymark_cast(...args);
    },
    polymark_report_free(...args) { frees++; x.polymark_report_free(...args); },
    polymark_dealloc(...args) { frees++; x.polymark_dealloc(...args); },
  }));
  const p = await load(module);
  assert.throws(() => p.cast('a', 'plain', 'plain'), hasCode('internal'));
  assert.equal(frees, 0);
  assert.equal(casts, 1);
  assert.deepEqual(p.cast('b', 'plain', 'plain'), { result: 'b', warnings: {} });
  assert.equal(count(), 2);
  assert.equal(casts, 2);
  assert.equal(frees, 3);
});

test('frees initialized report and input allocations on a decoding failure', async t => {
  let reportsFreed = 0;
  let buffersFreed = 0;
  observeInstances(t, x => ({
    polymark_report_free(...args) { reportsFreed++; x.polymark_report_free(...args); },
    polymark_dealloc(...args) { buffersFreed++; x.polymark_dealloc(...args); },
  }));
  const p = await load(module);
  t.mock.method(TextDecoder.prototype, 'decode', () => { throw new TypeError('invalid report'); }, { times: 1 });
  assert.throws(() => p.clean('x'), hasCode('internal'));
  assert.equal(reportsFreed, 1);
  assert.equal(buffersFreed, 2);
});

test('rejects incompatible modules and bounded version reads', async t => {
  await assert.rejects(load(), hasCode('invalid_argument'));
  await assert.rejects(load(await WebAssembly.compile(new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0]))), hasCode('version'));
  observeInstances(t, x => ({ polymark_version: () => x.memory.buffer.byteLength - 1 }));
  await assert.rejects(load(module), hasCode('version'));
});

test('resolves the package for require as well as import', { skip: !consumer }, () => {
  assert.equal(createRequire(import.meta.url)('@meritt/polymark-wasm').load, load);
});

test('reports a refused instance allocation as an internal failure', async t => {
  t.mock.method(WebAssembly, 'Instance', function () { throw new RangeError('test allocation'); });
  await assert.rejects(load(module), hasCode('internal'));
});

test('reports an initialization trap as an internal failure', async t => {
  observeInstances(t, () => ({
    polymark_version() { throw new WebAssembly.RuntimeError('test trap'); },
  }));
  await assert.rejects(load(module), hasCode('internal'));
});
