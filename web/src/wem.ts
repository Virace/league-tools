import { load, u32, u64 } from './runtime.js';
import type { Runtime, Wasm } from './runtime.js';

export interface WemApi {
  candidate_prefix(length: number, expected: bigint, candidate: bigint): number;
  inspect_wem(length: bigint): number;
  match_length(mediaId: number): bigint;
  compare_wem(split: number, length: bigint): number;
}

export interface MediaRecord {
  readonly id: number;
  /** WPK 相对文件起点，BNK 相对 DATA 起点。 */
  readonly offset: number;
  readonly length: number;
  readonly filename?: string;
}

export interface MediaDirectory {
  findMedia(id: number): readonly MediaRecord[];
  readWem(item: MediaRecord, limit?: number): Promise<Uint8Array>;
}

export type Comparison = 'unknown' | 'length_mismatch' | 'different' | 'hash_only' | 'exact';
export interface WemInfo {
  length: bigint;
  declaredLength?: bigint;
  status: 'unknown' | 'short' | 'complete' | 'overlong';
}
export interface Candidate {
  source: string;
  record: MediaRecord;
  status: Comparison;
}

export interface Wem {
  inspectWem(data: Uint8Array, length?: bigint): WemInfo;
  compareWem(fragment: Uint8Array, prefix: Uint8Array, length?: bigint): Comparison;
  matchWem(id: number, fragment: Uint8Array, sources: ReadonlyMap<string, MediaDirectory>):
    Promise<{ candidates: Candidate[]; matches: Candidate[] }>;
}

/** 已有媒体目录时只需要 wem.wasm。 */
export async function createWem(wasm: Wasm): Promise<Wem> {
  return wemTools(await load<WemApi>(wasm, 'inspect_wem'));
}

export function wemTools(rt: Runtime<WemApi>): Wem {
  const decode = new TextDecoder();
  function compareWem(fragment: Uint8Array, prefix: Uint8Array, length = BigInt(prefix.length)): Comparison {
    rt.put(fragment, prefix);
    const result = rt.result(rt.api.compare_wem(fragment.length, u64(length)));
    return decode.decode(result.bytes) as Comparison;
  }
  return {
    inspectWem(data, length = BigInt(data.length)) {
      rt.put(data);
      const c = rt.result(rt.api.inspect_wem(u64(length)));
      const status = c.text() as WemInfo['status'];
      return { length, status, declaredLength: c.more ? c.big() : undefined };
    },
    compareWem,
    async matchWem(id, fragment, sources) {
      rt.put(fragment);
      const expected = rt.api.match_length(u32(id));
      const candidates: Candidate[] = [];
      if (expected) {
        for (const [source, archive] of sources) {
          for (const record of archive.findMedia(id)) {
            const length = BigInt(record.length);
            const n = rt.api.candidate_prefix(fragment.length, expected, u64(length)) >>> 0;
            const prefix = n ? await archive.readWem(record, n) : new Uint8Array();
            candidates.push({ source, record, status: compareWem(fragment, prefix, length) });
          }
        }
      }
      return { candidates, matches: candidates.filter(c => c.status === 'exact') };
    },
  };
}
