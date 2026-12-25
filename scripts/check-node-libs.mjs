// Offline. Optionally pass --quickjs path/to/browser to run the same bundle
// in Orbita's host build. Upstream sources are local, optional test inputs.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, rmdirSync, unlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { runInNewContext } from 'node:vm';

const root = new URL('../', import.meta.url);
const shim = readFileSync(new URL('apps/browser/src/ports/node.js', root), 'utf8');
const original = ['internal/querystring', 'querystring', 'punycode'];
const factories = [];
const available = new Set();
for (const name of original) {
  const path = new URL('target/' + name.replace('/', '-') + '.js', root);
  if (!existsSync(path)) continue;
  const js = readFileSync(path, 'utf8');
  factories.push(`register('${name}', function(module, exports, require) {\n${js}\n});`);
  available.add(name);
}

const check = String.raw`
function equal(actual, expected) {
  if (actual !== expected) throw Error(JSON.stringify([actual, expected]));
}
equal(typeof process, 'undefined');
equal(typeof internalBinding, 'undefined');
equal(typeof primordials, 'undefined');
equal(typeof register, 'undefined');
equal(typeof TextDecoder, 'undefined');
equal(require('node:probe'), require('probe'));
equal(require('probe').count, 1);
equal(require('probe').cycle, true);
for (const id of ['node:fs', 'process', 'child_process', '__proto__', 'constructor', './lib.js']) {
  let rejected = false;
  try { require(id); } catch { rejected = true; }
  equal(rejected, true);
}
const B = require('node:buffer').Buffer;
equal(B.from('Āÿ', 'latin1')[0], 0);
equal(B.from('Āÿ', 'latin1')[1], 255);
equal(B.allocUnsafe(8)[4], 0);
equal(new B([0, 0xd0, 0xaf, 0xe2, 0x82, 0xac, 0xf0, 0x9f, 0x8c, 0x8d]).slice(1).toString(), 'Я€🌍');
equal(new B([0xe2, 0x82, 65, 0xc0, 0x80]).toString(), '�A��');
equal(new B([0xed, 0xa0, 0x80, 0xf4, 0x90, 0x80, 0x80]).toString(), '�������');
`;

const query = String.raw`
const qs = require('node:querystring');
equal(qs, require('querystring'));
equal(qs.stringify({ x: ['Я', 42], ok: true }), 'x=%D0%AF&x=42&ok=true');
equal(JSON.stringify(qs.parse('q=one+two&q=%F0%9F%8C%8D')), '{"q":["one two","🌍"]}');
equal(qs.parse('a==hello||b==3', '||', '==', { maxKeys: 1 }).b, undefined);
equal(qs.unescape('%D0%AF%FF%82%'), 'Я��%');
equal(qs.unescapeBuffer('alpha').toString(), 'alpha');
equal(qs.unescapeBuffer('a+%2Bb', true).toString(), 'a +b');
let code;
try { qs.escape('\ud800'); } catch (e) { code = e.code; }
equal(code, 'ERR_INVALID_URI');
`;
const punycode = String.raw`
const pc = require('punycode');
equal(pc, require('node:punycode'));
equal(pc.toASCII('пример.рф'), 'xn--e1afmkfd.xn--p1ai');
equal(pc.toUnicode('test@xn--bcher-kva.de'), 'test@bücher.de');
equal(pc.decode(pc.encode('🌍世界')), '🌍世界');
`;

const hasQuery = available.has('querystring') && available.has('internal/querystring');
const hasPuny = available.has('punycode');
const bundle = `const require = (() => {
${shim}
let count = 0;
register('probe', function(module, exports, require) {
  exports.count = ++count;
  exports.cycle = require('node:probe') === exports;
});
${factories.join('\n')}
return load;
})();
${check}
${hasQuery ? query : ''}
${hasPuny ? punycode : ''}
'passed';`;
assert.equal(runInNewContext(bundle, Object.create(null), {
  timeout: 2000, contextCodeGeneration: { strings: false, wasm: false },
}), 'passed');
console.log('Loader and byte adapter passed');
console.log('Node querystring + internal/querystring', hasQuery ? 'passed' : 'skipped (no local pair)');
console.log('Node punycode', hasPuny ? 'passed' : 'skipped (no local file)');

if (process.argv.length > 2) {
  assert.equal(process.argv[2], '--quickjs');
  const dir = mkdtempSync(join(tmpdir(), 'orbita-libs-'));
  const file = join(dir, 'check.js');
  try {
    writeFileSync(file, bundle + '\nprint("passed");');
    assert.equal(execFileSync(process.argv[3], ['--js', file], {
      encoding: 'utf8', timeout: 5000,
    }).trim(), 'passed');
    console.log('Orbita QuickJS passed');
  } finally {
    if (existsSync(file)) unlinkSync(file);
    rmdirSync(dir);
  }
}
