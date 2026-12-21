// Private lexical scope shared by the registered CommonJS factories.
// Nothing resolves a filename or crosses into the host.
const uncurry = fn => Function.prototype.call.bind(fn);
const primordials = Object.freeze({
  Array, Int8Array, String, decodeURIComponent,
  ArrayIsArray: Array.isArray,
  ArrayPrototypeIncludes: uncurry(Array.prototype.includes),
  ArrayPrototypeJoin: uncurry(Array.prototype.join),
  ArrayPrototypePush: uncurry(Array.prototype.push),
  ArrayPrototypeSlice: uncurry(Array.prototype.slice),
  FunctionPrototypeBind: uncurry(Function.prototype.bind),
  MathAbs: Math.abs,
  NumberIsFinite: Number.isFinite,
  NumberPrototypeToString: uncurry(Number.prototype.toString),
  ObjectKeys: Object.keys,
  StringPrototypeCharCodeAt: uncurry(String.prototype.charCodeAt),
  StringPrototypeIncludes: uncurry(String.prototype.includes),
  StringPrototypeIndexOf: uncurry(String.prototype.indexOf),
  StringPrototypeLastIndexOf: uncurry(String.prototype.lastIndexOf),
  StringPrototypeRepeat: uncurry(String.prototype.repeat),
  StringPrototypeReplace: uncurry(String.prototype.replace),
  StringPrototypeSlice: uncurry(String.prototype.slice),
  StringPrototypeSplit: uncurry(String.prototype.split),
  StringPrototypeToLowerCase: uncurry(String.prototype.toLowerCase),
  StringPrototypeToUpperCase: uncurry(String.prototype.toUpperCase),
});
// Virtual working directory for lexical path operations. No filesystem I/O.
const process = Object.freeze({ emitWarning() {}, cwd: () => '/', env: Object.freeze({}) });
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
class InvalidArgument extends TypeError {
  constructor(name, type) {
    super('Expected ' + type + ' for ' + name);
    this.code = 'ERR_INVALID_ARG_TYPE';
  }
}
register('internal/errors', (_, exports) => {
  exports.codes = { ERR_INVALID_URI: InvalidURI, ERR_INVALID_ARG_TYPE: InvalidArgument };
});
register('internal/constants', (_, exports) => Object.assign(exports, {
  CHAR_UPPERCASE_A: 65, CHAR_LOWERCASE_A: 97, CHAR_UPPERCASE_Z: 90, CHAR_LOWERCASE_Z: 122,
  CHAR_DOT: 46, CHAR_FORWARD_SLASH: 47, CHAR_BACKWARD_SLASH: 92, CHAR_COLON: 58, CHAR_QUESTION_MARK: 63,
}));
register('internal/validators', (_, exports) => {
  exports.validateString = (value, name) => {
    if (typeof value !== 'string') throw new InvalidArgument(name, 'string');
  };
  exports.validateObject = (value, name) => {
    if (!value || typeof value !== 'object' || Array.isArray(value))
      throw new InvalidArgument(name, 'object');
  };
});
register('internal/util', (_, exports) => {
  exports.isWindows = false;
  exports.getLazy = init => {
    let cached;
    return () => cached ??= init();
  };
});
for (const kind of ['posix', 'win32'])
  register('path/' + kind, mod => { mod.exports = load('path')[kind]; });
