/** 区间源一次只表示同一版本的文件。readAt 必须完整交付所请求的字节。 */
export interface RangeSource {
  readonly size: bigint;
  readonly version?: string | number | bigint;
  readAt(offset: bigint, length: number): Promise<Uint8Array> | Uint8Array;
}

export type Source = RangeSource | Blob | Uint8Array;
export type Wasm = WebAssembly.Instance | WebAssembly.Module | BufferSource;
export type Decompress = (
  codec: 'gzip' | 'zstd', bytes: Uint8Array, expectedSize: number
) => Uint8Array | Promise<Uint8Array>;

export function u32(n: number): number {
  if (!Number.isInteger(n) || n < 0 || n > 0xffff_ffff) throw new RangeError('数值超出 u32 范围');
  return n;
}

export function u64(n: bigint): bigint {
  if (typeof n !== 'bigint' || n < 0n || n > 0xffff_ffff_ffff_ffffn) throw new RangeError('需要 u64 范围的 bigint');
  return n;
}

/** 只有内存和 Blob 的索引会转为 number。远端逻辑偏移始终保留 64 位。 */
export function rangeSource(source: Source): RangeSource {
  if (source instanceof Uint8Array) {
    return {
      get size() { return BigInt(source.byteLength); },
      readAt: (offset, length) => source.subarray(Number(offset), Number(offset) + length),
    };
  }
  if ('readAt' in source) return source;
  if (!Number.isSafeInteger(source.size)) throw new RangeError('Blob 长度不精确');
  return {
    size: BigInt(source.size),
    async readAt(offset, length) {
      const start = Number(offset);
      return new Uint8Array(await source.slice(start, start + length).arrayBuffer());
    },
  };
}

/** 固定版本并在异步读取前后检查源，含只使用缓存的操作。 */
export class Input {
  readonly size: bigint;
  readonly version: RangeSource['version'];
  readonly source: RangeSource;
  constructor(source: Source, readonly decompress?: Decompress) {
    this.source = rangeSource(source);
    this.size = u64(this.source.size);
    this.version = this.source.version;
  }

  check(): void {
    if (this.source.version !== this.version || this.source.size !== this.size) {
      throw new Error('区间数据源的版本或长度已改变');
    }
  }

  async answer(request: Cursor): Promise<Uint8Array> {
    this.check();
    const op = request.byte();
    if (op === 0) {
      const offset = request.big();
      const length = request.num();
      if (offset + BigInt(length) > this.size) throw new RangeError('请求越界');
      const bytes = await this.source.readAt(offset, length);
      this.check();
      if (!(bytes instanceof Uint8Array) || bytes.length !== length) {
        throw new Error(`区间长度不符 @ ${offset}，请求 ${length} 字节`);
      }
      return bytes;
    }
    if (op !== 1 && op !== 3) throw new Error('未知的宿主请求');
    const size = request.num();
    const codec = op === 1 ? 'gzip' : 'zstd';
    if (!this.decompress) throw new Error(`请提供 ${codec} 解压函数`);
    const bytes = await this.decompress(codec, request.rest(), size);
    this.check();
    if (!(bytes instanceof Uint8Array) || bytes.length !== size) throw new Error('解压长度不符');
    return bytes;
  }
}

const decoder = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true });
export const encoder = new TextEncoder();

export class FormatError extends Error {
  override readonly name: string = 'FormatError';
}

/** 只读绑定协议。游戏文件本身全部交给 Rust。 */
export class Cursor {
  private readonly view: DataView;
  private position = 0;
  constructor(readonly bytes: Uint8Array) {
    this.view = new DataView(bytes.buffer, bytes.byteOffset, bytes.length);
  }
  get more(): boolean { return this.position < this.bytes.length; }
  byte(): number { return this.view.getUint8(this.position++); }
  num(): number {
    const n = this.view.getUint32(this.position, true);
    this.position += 4;
    return n;
  }
  big(): bigint {
    const n = this.view.getBigUint64(this.position, true);
    this.position += 8;
    return n;
  }
  opt(): number | undefined { return this.byte() ? this.num() : undefined; }
  text(): string {
    const length = this.num();
    const start = this.position;
    this.position += length;
    return decoder.decode(this.bytes.subarray(start, this.position));
  }
  rest(): Uint8Array { return this.bytes.subarray(this.position); }
  array<T>(read: () => T): T[] { return Array.from({ length: this.num() }, read); }
  ids(): number[] { return this.array(() => this.num()); }
}

interface Abi {
  memory: WebAssembly.Memory;
  input(size: number): number;
  output(): number;
  length(): number;
  release_output(): void;
  resume(token: number): number;
  cancel(token: number): void;
}

export class Runtime<T> {
  constructor(readonly api: T & Abi, private readonly failure: new (message: string) => Error = FormatError) {}

  /** 一次调用中所有输入都会先复制到 Wasm，调用者持有的视图不会被内存增长影响。 */
  put(...parts: Uint8Array[]): void {
    const size = u32(parts.reduce((n, part) => n + part.byteLength, 0));
    const ptr = this.api.input(size) >>> 0;
    if (!ptr) throw new RangeError('Wasm 输入缓冲区不足');
    const target = new Uint8Array(this.api.memory.buffer, ptr, size);
    let offset = 0;
    for (const part of parts) {
      target.set(part, offset);
      offset += part.byteLength;
    }
  }

  result(status: number): Cursor {
    const ptr = this.api.output() >>> 0;
    const length = this.api.length() >>> 0;
    const bytes = new Uint8Array(this.api.memory.buffer, ptr, length).slice();
    this.api.release_output();
    // 只转换 Wasm 的失败结果。宿主读取或解压时抛出的对象原样交给调用方。
    if (status < 0) throw new this.failure(decoder.decode(bytes));
    return new Cursor(bytes);
  }

  /** 在等待期间允许其他查询使用同一实例，嵌套窗口和取消均按各自 token 处理。 */
  async run(input: Input, start: () => number): Promise<Cursor> {
    input.check();
    let token = start();
    while (token > 0) {
      try {
        const bytes = await input.answer(this.result(token));
        input.check();
        this.put(bytes);
      } catch (error) {
        this.api.cancel(token);
        throw error;
      }
      token = this.api.resume(token);
    }
    return this.result(token);
  }
}

/** 多个入口可共用一个合包实例，只初始化一份内存。 */
export async function instantiate(wasm: Wasm): Promise<WebAssembly.Instance> {
  if (wasm instanceof WebAssembly.Instance) return wasm;
  const module = wasm instanceof WebAssembly.Module ? wasm : await WebAssembly.compile(wasm);
  return new WebAssembly.Instance(module);
}

export async function load<T>(
  wasm: Wasm, required: keyof T & string, failure?: new (message: string) => Error
): Promise<Runtime<T>> {
  const { exports } = await instantiate(wasm);
  if (typeof exports[required] !== 'function') throw new TypeError(`Wasm 缺少入口 ${required}`);
  return new Runtime(exports as unknown as T & Abi, failure);
}
