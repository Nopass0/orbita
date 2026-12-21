// Private lexical scope shared by the registered CommonJS factories.
// Nothing resolves a filename or crosses into the host.
const uncurry = fn => Function.prototype.call.bind(fn);
const primordials = Object.freeze({
  Array, Int8Array, String, decodeURIComponent,
  ArrayIsArray: Array.isArray,
  MathAbs: Math.abs,
  NumberIsFinite: Number.isFinite,
  NumberPrototypeToString: uncurry(Number.prototype.toString),
  ObjectKeys: Object.keys,
  StringPrototypeCharCodeAt: uncurry(String.prototype.charCodeAt),
  StringPrototypeIndexOf: uncurry(String.prototype.indexOf),
  StringPrototypeSlice: uncurry(String.prototype.slice),
  StringPrototypeToUpperCase: uncurry(String.prototype.toUpperCase),
});
const process = Object.freeze({ emitWarning() {} });
function internalBinding(name) {
  if (name === 'util') return { isInsideNodeModules: () => false };
  throw new Error('Unavailable internal binding');
}

const modules = Object.create(null);
function register(name, factory) {
  if (modules[name]) throw new Error('Duplicate module');
  modules[name] = { factory, module: null };
}
function load(id) {
  if (typeof id !== 'string') throw new TypeError('Expected module name');
  const record = modules[id.startsWith('node:') ? id.slice(5) : id];
  if (!record) throw new Error('Unknown module: ' + id);
  if (record.module) return record.module.exports;
  const mod = { exports: {} };
  record.module = mod;
  try {
    record.factory.call(mod.exports, mod, mod.exports, load);
    return mod.exports;
  } catch (e) {
    record.module = null;
    throw e;
  }
}

// querystring falls back to decoding raw bytes when decodeURIComponent
// rejects an escape. Keep valid prefixes of truncated sequences together.
class Bytes extends Uint8Array {
  static allocUnsafe(size) { return new Bytes(size); }
  static from(text, encoding) {
    if (encoding !== 'latin1') throw new TypeError('Expected latin1');
    const bytes = new Bytes(text.length);
    for (let i = 0; i < bytes.length; i++) bytes[i] = text.charCodeAt(i);
    return bytes;
  }
  toString(encoding = 'utf8') {
    if (encoding !== 'utf8' && encoding !== 'utf-8') throw new TypeError('Expected utf8');
    let result = '';
    for (let i = 0; i < this.length;) {
      const b = this[i++];
      if (b < 128) { result += String.fromCharCode(b); continue; }
      if (b < 0xc2 || b > 0xf4) { result += '\ufffd'; continue; }
      let n = b < 0xe0 ? 1 : b < 0xf0 ? 2 : 3;
      let scalar = b & (0x3f >> n);
      let min = b === 0xe0 ? 0xa0 : b === 0xf0 ? 0x90 : 0x80;
      let max = b === 0xed ? 0x9f : b === 0xf4 ? 0x8f : 0xbf;
      while (n && this[i] >= min && this[i] <= max) {
        scalar = scalar * 64 + (this[i++] & 63);
        min = 0x80;
        max = 0xbf;
        n--;
      }
      result += n ? '\ufffd' : String.fromCodePoint(scalar);
    }
    return result;
  }
}
class InvalidURI extends URIError {
  constructor() { super('URI malformed'); this.code = 'ERR_INVALID_URI'; }
}
register('buffer', (_, exports) => { exports.Buffer = Bytes; });
register('internal/errors', (_, exports) => { exports.codes = { ERR_INVALID_URI: InvalidURI }; });
