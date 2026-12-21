import { FormatError, Cursor, encoder, load } from './runtime.js';
import type { Runtime, Wasm } from './runtime.js';

export interface BinApi {
  event_hash(): number;
  parse_bin(strict: boolean): number;
}

const musicFields = [
  'themeMusicId', 'themeMusicTransitionId', 'legacyThemeMusicId', 'legacyThemeMusicTransitionId',
  'victoryMusicId', 'defeatMusicId', 'victoryBannerSound', 'defeatBannerSound', 'ambientEvent',
] as const;

export interface BankUnit {
  category: string;
  bankPath: string[];
  events: { name: string; hash: number }[];
}
export type Music = Record<typeof musicFields[number], string> & {
  unknownFields: { key: number; value: string }[];
};
export interface Bin {
  isSkin: boolean;
  themeMusic: string[];
  groups: { bankUnits: BankUnit[]; music?: Music }[];
  complete: boolean;
  diagnostics: { offset: number; reason: string }[];
}
function readBin(c: Cursor, strict: boolean): Bin {
  const diagnostics = c.array(() => ({ offset: c.num(), reason: c.text() }));
  if (strict && diagnostics.length) {
    const d = diagnostics[0]!;
    throw new FormatError(`BIN @ ${d.offset}: ${d.reason}`);
  }
  const isSkin = !!c.byte();
  const themeMusic = c.array(() => c.text());
  const groups = c.array(() => {
    const bankUnits = c.array(() => ({
      category: c.text(), bankPath: c.array(() => c.text()),
      events: c.array(() => ({ name: c.text(), hash: c.num() })),
    }));
    if (!c.byte()) return { bankUnits };
    const fields = {} as Record<typeof musicFields[number], string>;
    for (const key of musicFields) fields[key] = c.text();
    const music: Music = {
      ...fields, unknownFields: c.array(() => ({ key: c.num(), value: c.text() })),
    };
    return { bankUnits, music };
  });
  return { isSkin, themeMusic, groups, diagnostics, complete: !diagnostics.length };
}

export interface Bins {
  hash(name: string): number;
  parseBin(bytes: Uint8Array, options?: { strict?: boolean }): Bin;
}

export function binTools(rt: Runtime<BinApi>): Bins {
  return {
    hash(name) {
      rt.put(encoder.encode(name));
      return rt.result(rt.api.event_hash()).num();
    },
    parseBin(bytes, { strict = true } = {}) {
      rt.put(bytes);
      return readBin(rt.result(rt.api.parse_bin(strict)), strict);
    },
  };
}

/** 只读事件声明和名字哈希，无需 HIRC 或 WAD 的解析器。 */
export async function createBin(wasm: Wasm): Promise<Bins> {
  return binTools(await load<BinApi>(wasm, 'parse_bin'));
}
