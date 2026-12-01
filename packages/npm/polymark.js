const VERSION = '@VERSION@';
const INPUTS = ['plain', 'markdown', 'html', 'rich'];
const OUTPUTS = [...INPUTS, 'telegram'];
const encoder = new TextEncoder();
const decoder = new TextDecoder('utf-8', { fatal: true });
const versionBytes = encoder.encode(VERSION);
const RAW_LIMIT = 2_000_000;
const TEXT_LIMIT = 30_000;
const REPORT = { status: 0, data: 4, len: 8, size: 12 };

export class PolymarkError extends Error {
  constructor(code, at) {
    super(code);
    this.name = 'PolymarkError';
    this.code = code;
    if (at !== undefined) this.at = at;
  }
}

export async function load(module) {
  if (!(module instanceof WebAssembly.Module)) throw new PolymarkError('invalid_argument');
  return new Polymark(module);
}

function instantiate(module) {
  let x;
  try {
    x = new WebAssembly.Instance(module).exports;
  } catch (error) {
    throw new PolymarkError(error instanceof TypeError ? 'version' : 'internal');
  }
  try {
    if (!(x.memory instanceof WebAssembly.Memory)) throw new PolymarkError('version');
    for (const name of ['polymark_version', 'polymark_cast', 'polymark_clean', 'polymark_report_free', 'polymark_alloc', 'polymark_dealloc']) {
      if (typeof x[name] !== 'function') throw new PolymarkError('version');
    }
    const pointer = x.polymark_version() >>> 0;
    const bytes = new Uint8Array(x.memory.buffer, pointer, versionBytes.length + 1);
    if (bytes[versionBytes.length] !== 0 || !versionBytes.every((byte, i) => bytes[i] === byte)) throw new PolymarkError('version');
    return x;
  } catch (error) {
    throw new PolymarkError(error instanceof WebAssembly.RuntimeError ? 'internal' : 'version');
  }
}

class Polymark {
  #module;
  #x;

  constructor(module) {
    this.#module = module;
    this.#x = instantiate(module);
  }

  get version() {
    return VERSION;
  }

  cast(text, from, to) {
    if (typeof text !== 'string' || typeof from !== 'string' || typeof to !== 'string') throw new PolymarkError('invalid_argument');
    const input = INPUTS.indexOf(from);
    const output = OUTPUTS.indexOf(to);
    if (input < 0 || output < 0) throw new PolymarkError('format');
    return this.#report(text, from === 'rich' ? RAW_LIMIT : TEXT_LIMIT, 'polymark_cast', [input, output]);
  }

  clean(markup) {
    if (typeof markup !== 'string') throw new PolymarkError('invalid_argument');
    return this.#report(markup, RAW_LIMIT, 'polymark_clean', []);
  }

  #invoke(name, ...args) {
    try {
      return this.#x[name](...args);
    } catch {
      this.#x = null;
      throw new PolymarkError('internal');
    }
  }

  #report(text, limit, operation, formats) {
    if (text.length > limit) throw new PolymarkError('too_large');
    if (text.includes('\0') || !text.isWellFormed()) throw new PolymarkError('unicode');
    this.#x ??= instantiate(this.#module);
    try {
      return this.#read(encoder.encode(text), operation, formats);
    } catch (error) {
      if (error instanceof PolymarkError && error.code !== 'internal') throw error;
      this.#x = null;
      throw new PolymarkError('internal');
    }
  }

  #read(bytes, operation, formats) {
    const out = this.#invoke('polymark_alloc', REPORT.size) >>> 0;
    if (!out) throw new PolymarkError('internal');
    let input = 0;
    let initialized = false;
    try {
      if (bytes.length) {
        input = this.#invoke('polymark_alloc', bytes.length) >>> 0;
        if (!input) throw new PolymarkError('internal');
        new Uint8Array(this.#x.memory.buffer, input, bytes.length).set(bytes);
      }
      this.#invoke(operation, input, bytes.length, ...formats, out);
      initialized = true;
      const view = new DataView(this.#x.memory.buffer, out, REPORT.size);
      if (view.getUint32(REPORT.status, true) !== 0) throw new PolymarkError('internal');
      const report = new Uint8Array(this.#x.memory.buffer, view.getUint32(REPORT.data, true), view.getUint32(REPORT.len, true));
      const result = JSON.parse(decoder.decode(report));
      if (Object.hasOwn(result, 'error')) throw new PolymarkError(result.error, result.at);
      return result;
    } finally {
      if (this.#x) {
        if (initialized) this.#invoke('polymark_report_free', out);
        if (input) this.#invoke('polymark_dealloc', input, bytes.length);
        this.#invoke('polymark_dealloc', out, REPORT.size);
      }
    }
  }
}
