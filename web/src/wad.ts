import { Input, encoder, load, u32, u64 } from './runtime.js';
import type { Cursor, Decompress, RangeSource, Runtime, Source, Wasm } from './runtime.js';

interface WadApi {
  open_wad(size: bigint, nameSize: number, toc: boolean): number;
  wad_hash(): bigint;
  wad_entries(handle: number, hash: bigint, all: boolean): number;
  wad_entry(handle: number, ordinal: number, whole: boolean): number;
  wad_read(handle: number, offset: bigint, length: number): number;
  drop_window(handle: number): void;
  drop_wad(handle: number): void;
}

export interface WadEntry {
  readonly ordinal: number;
  readonly pathHash: bigint;
  readonly offset: bigint;
  readonly compressedSize: number;
  readonly size: number;
  readonly type: number;
  readonly duplicate: boolean;
  readonly subchunkCount: number;
  readonly firstSubchunkIndex?: number;
  readonly checksum?: bigint;
}

export interface EntryWindow extends RangeSource {
  readAt(offset: bigint, length: number): Promise<Uint8Array>;
  close(): void;
}

export interface Wad {
  readonly version: readonly [number, number];
  readonly count: number;
  readonly headerSize: bigint;
  files(): WadEntry[];
  findEntries(key: bigint | string): WadEntry[];
  getEntry(key: bigint | string): WadEntry;
  openEntry(entry: WadEntry): Promise<EntryWindow>;
  readEntry(entry: WadEntry): Promise<Uint8Array>;
  close(): void;
}

export interface WadOptions {
  /** 用于查找 .subchunktoc 的逻辑文件名，如 data/final/champions/aatrox.wad.client。 */
  name?: string;
  subchunktoc?: Uint8Array;
  /** 只有遇到相应的压缩条目或块才调用，不会自动下载解压器。 */
  decompress?: Decompress;
}

export interface Wads {
  hash(path: string): bigint;
  open(source: Source, options?: WadOptions): Promise<Wad>;
}

function directory(rt: Runtime<WadApi>, input: Input, c: Cursor, hash: Wads['hash']): Wad {
  const version = [c.byte(), c.byte()] as const;
  const count = c.num(), headerSize = c.big(), handle = c.num();
  const owned = new WeakSet<WadEntry>();
  const windows = new Set<EntryWindow>();
  let closed = false;
  function check(entry?: WadEntry) {
    if (closed) throw new Error('WAD 已关闭');
    input.check();
    if (entry && !owned.has(entry)) throw new Error('条目不属于当前 WAD');
  }
  function entries(value: bigint, all: boolean) {
    check();
    const rows = rt.result(rt.api.wad_entries(handle, u64(value), all));
    const result = [];
    while (rows.more) {
      const entry = Object.freeze({
        ordinal: rows.num(), pathHash: rows.big(), offset: rows.big(),
        compressedSize: rows.num(), size: rows.num(), type: rows.byte(),
        duplicate: !!rows.byte(), subchunkCount: rows.byte(),
        firstSubchunkIndex: rows.opt(), checksum: rows.byte() ? rows.big() : undefined,
      });
      owned.add(entry);
      result.push(entry);
    }
    return result;
  }
  const findEntries = (key: bigint | string) => entries(typeof key === 'string' ? hash(key) : key, false);
  return {
    version, count, headerSize,
    files: () => entries(0n, true),
    findEntries,
    getEntry(key) {
      const matches = findEntries(key);
      if (!matches.length) throw new Error(`未找到 WAD 条目 ${key}`);
      if (matches.length > 1) throw new Error(`WAD 路径哈希不唯一 ${key}`);
      return matches[0]!;
    },
    async readEntry(entry) {
      check(entry);
      const result = await rt.run(input, () => rt.api.wad_entry(handle, entry.ordinal, true));
      check(entry);
      return result.bytes;
    },
    async openEntry(entry) {
      check(entry);
      const result = await rt.run(input, () => rt.api.wad_entry(handle, entry.ordinal, false));
      const size = result.big(), id = result.num();
      let pending = Promise.resolve();
      let released = false;
      function validate() {
        if (released) throw new Error('条目窗口已关闭');
        check(entry);
      }
      const window: EntryWindow = {
        size,
        get version() { validate(); return input.version; },
        readAt(offset, length) {
          // 单个窗口按请求顺序复用解压缓存，不同窗口可同时等待各自的区间。
          const read = pending.then(async () => {
            validate();
            const c = await rt.run(input, () => rt.api.wad_read(id, u64(offset), u32(length)));
            validate();
            return c.bytes;
          });
          pending = read.then(() => {}, () => {});
          return read;
        },
        close() {
          if (!released) rt.api.drop_window(id);
          released = true;
          windows.delete(window);
        },
      };
      try {
        check(entry);
        windows.add(window);
        return window;
      } catch (error) {
        window.close();
        throw error;
      }
    },
    close() {
      if (closed) return;
      closed = true;
      for (const view of windows) view.close();
      rt.api.drop_wad(handle);
    },
  };
}

/** 使用独立的 wad.wasm 或合包。不接触网络、目录授权或全局缓存。 */
export async function createWad(wasm: Wasm): Promise<Wads> {
  const rt = await load<WadApi>(wasm, 'open_wad');
  function hash(path: string): bigint {
    rt.put(encoder.encode(path));
    return BigInt.asUintN(64, rt.api.wad_hash());
  }
  return {
    hash,
    async open(source, { name = '', subchunktoc, decompress } = {}) {
      const input = new Input(source, decompress);
      const path = encoder.encode(name);
      rt.put(path, subchunktoc ?? new Uint8Array());
      const c = await rt.run(input, () => rt.api.open_wad(input.size, path.length, subchunktoc !== undefined));
      return directory(rt, input, c, hash);
    },
  };
}
