import { Cursor, Input, load, u32 } from './runtime.js';
import type { Runtime, Source, Wasm } from './runtime.js';
import { wemTools } from './wem.js';
import type { MediaDirectory, MediaRecord, Wem, WemApi } from './wem.js';

export type { MediaDirectory, MediaRecord, Wem, WemInfo, Comparison, Candidate } from './wem.js';

interface MediaApi extends WemApi {
  open_wpk(size: bigint, strict: boolean): number;
  open_bnk(size: bigint): number;
  read_wem(dir: number, size: bigint, index: number, limit: number): number;
  drop_media(dir: number): void;
}

export interface MediaArchive extends MediaDirectory {
  readonly files: readonly MediaRecord[];
  readWem(item: number | MediaRecord, limit?: number): Promise<Uint8Array>;
  close(): void;
}
export interface Wpk extends MediaArchive {
  readonly version?: number;
  readonly fileCount?: number;
  readonly complete: boolean;
  readonly diagnostics: { offset: bigint; reason: string }[];
}
export interface Bnk extends MediaArchive {
  readonly version: number;
  readonly bankId: number;
  readonly bankType?: number;
  readonly languageId: number;
  readonly hasData: boolean;
  readonly restoredCrlf: bigint;
  readonly recoveryIssues: {
    mediaId: number; offset: number; sourceOffset: bigint; reason: string; candidates?: bigint;
  }[];
}
function archive(rt: Runtime<MediaApi>, input: Input, c: Cursor, names: boolean): MediaArchive {
  const files: readonly MediaRecord[] = Object.freeze(c.array(() => Object.freeze({
    id: c.num(), offset: c.num(), length: c.num(), filename: names ? c.text() : undefined,
  })));
  const handle = c.num();
  let closed = false;
  const check = () => {
    if (closed) throw new Error('媒体目录已关闭');
    input.check();
  };
  function findMedia(id: number) {
    check();
    u32(id);
    return files.filter(item => item.id === id);
  }
  return {
    files, findMedia,
    async readWem(item, limit = 0xffff_ffff) {
      check();
      if (typeof item === 'number') {
        const matches = findMedia(item);
        if (!matches.length) throw new Error(`未找到媒体 ${item}`);
        if (matches.length > 1) throw new Error(`媒体 ID ${item} 不唯一，请传入目录记录`);
        item = matches[0]!;
      }
      const index = files.indexOf(item);
      if (index < 0) throw new Error('媒体记录不属于当前目录');
      const result = await rt.run(input, () => rt.api.read_wem(handle, input.size, index, u32(limit)));
      check();
      return result.bytes;
    },
    close() {
      if (!closed) rt.api.drop_media(handle);
      closed = true;
    },
  };
}

export interface WpkReader {
  openWpk(source: Source, options?: { strict?: boolean }): Promise<Wpk>;
}
export interface BnkReader {
  openBnk(source: Source): Promise<Bnk>;
}
export type Media = Wem & WpkReader & BnkReader;

/** 只读取 WPK 目录及所选原件时无需链接 BNK 恢复或 WEM 预加载判定。 */
export async function createWpk(wasm: Wasm): Promise<WpkReader> {
  return wpkReader(await load<MediaApi>(wasm, 'open_wpk'));
}

/** 读取媒体 BNK 的 DIDX 和 DATA。事件 BNK 使用 createGraph。 */
export async function createBnk(wasm: Wasm): Promise<BnkReader> {
  return bnkReader(await load<MediaApi>(wasm, 'open_bnk'));
}

/** 同一份 Wasm 同时提供两种媒体目录和预加载判定。 */
export async function createMedia(wasm: Wasm): Promise<Media> {
  const rt = await load<MediaApi>(wasm, 'open_wpk');
  if (!rt.api.open_bnk || !rt.api.inspect_wem) throw new TypeError('请使用含完整媒体功能的 Wasm');
  return { ...wemTools(rt), ...wpkReader(rt), ...bnkReader(rt) };
}

function wpkReader(rt: Runtime<MediaApi>): WpkReader {
  return {
    async openWpk(source, { strict = true } = {}) {
      const input = new Input(source);
      const c = await rt.run(input, () => rt.api.open_wpk(input.size, strict));
      const version = c.opt(), fileCount = c.opt();
      const diagnostics = c.array(() => ({ offset: c.big(), reason: c.text() }));
      return { version, fileCount, diagnostics, complete: !diagnostics.length, ...archive(rt, input, c, true) };
    },
  };
}

function bnkReader(rt: Runtime<MediaApi>): BnkReader {
  return {
    async openBnk(source) {
      const input = new Input(source);
      const c = await rt.run(input, () => rt.api.open_bnk(input.size));
      const version = c.num(), bankId = c.num(), languageId = c.num(), bankType = c.opt();
      const hasData = !!c.byte(), restoredCrlf = c.big();
      const recoveryIssues = c.array(() => ({
        mediaId: c.num(), offset: c.num(), sourceOffset: c.big(), reason: c.text(),
        candidates: c.byte() ? c.big() : undefined,
      }));
      return { version, bankId, languageId, bankType, hasData, restoredCrlf, recoveryIssues,
        ...archive(rt, input, c, false) };
    },
  };
}
