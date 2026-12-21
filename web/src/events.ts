import { Cursor, Input, load, u32 } from './runtime.js';
import type { Runtime, Source, Wasm } from './runtime.js';

import { binTools } from './bin.js';
import type { BinApi, Bins } from './bin.js';

export type { BankUnit, Bin, Music } from './bin.js';

interface GraphApi {
  open_bank(size: bigint): number;
  bank_objects(handle: number): number;
  prefetch(handle: number): number;
  drop_bank(handle: number): void;
  map_events(count: number): number;
  resolve_event(count: number, id: number, owner: number, playOnly: boolean): number;
  resolve_playback(count: number, id: number, owner: number): number;
}

export interface Action {
  objectId: number;
  actionType: number;
  target: number;
  switchGroupId?: number;
  switchStateId?: number;
  stateGroupId?: number;
  targetStateId?: number;
  bankId?: number;
  bankType?: number;
}
export interface BankInfo {
  readonly name: string;
  readonly version: number;
  readonly bankId?: number;
  readonly bankType?: number;
  readonly restoredCrlf: number;
  readonly objectCount: number;
}
export type HircObject = { objectId: number } & (
  | { kind: 0; unknownType: number }
  | { kind: 2; sourceId: number; streamType: number }
  | ({ kind: 3 } & Action)
  | { kind: 4; eventIds: number[] }
  | { kind: 11; fileIds: number[] }
  | { kind: 5 | 6 | 9 | 10 | 12 | 13; directParentId: number; childIds: number[];
      playbackIds?: number[]; transitionIds: number[] }
);
export interface PrefetchRef {
  soundId: number;
  mediaId: number;
  streamType: number;
  version: number;
  bankId?: number;
}
export interface EventResult {
  eventId: number;
  bank?: string;
  status: 'missing_event' | 'missing_target' | 'ambiguous' | 'unsupported' | 'empty' | 'partial' | 'complete';
  actions: Action[];
  mediaIds: number[];
  referencedIds: number[];
  structuralIds: number[];
  missingIds: number[];
  unsupportedIds: number[];
  emptyIds: number[];
  edges: [number, string, number][];
  sources: string[];
  edgeBanks: [string, string | undefined][];
  ambiguousBanks: [number, string[]][];
  missingBanks: { edgeIndex: number; bank: string; actionId: number; targetId: number;
    bankId: number; bankType?: number }[];
  mediaSources: { edgeIndex: number; bank: string; objectId: number; mediaId: number }[];
}

export interface PlaybackResult {
  resolution: EventResult;
  play: EventResult;
  controlOnly: boolean;
  nestedEvents: number[];
  unresolvedEvents: number[];
  companions: [string, number[]][];
}

function action(c: Cursor, objectId: number): Action {
  return {
    objectId, actionType: c.num(), target: c.num(),
    switchGroupId: c.opt(), switchStateId: c.opt(), stateGroupId: c.opt(), targetStateId: c.opt(),
    bankId: c.opt(), bankType: c.opt(),
  };
}

function object(c: Cursor): HircObject {
  const objectId = c.num();
  const kind = c.byte() as HircObject['kind'];
  switch (kind) {
    case 0: return { kind, objectId, unknownType: c.byte() };
    case 2: return { kind, objectId, sourceId: c.num(), streamType: c.byte() };
    case 3: return { kind, ...action(c, objectId) };
    case 4: return { kind, objectId, eventIds: c.ids() };
    case 11: return { kind, objectId, fileIds: c.ids() };
    default: return {
      kind, objectId, directParentId: c.num(), childIds: c.ids(),
      playbackIds: c.byte() ? c.ids() : undefined, transitionIds: c.ids(),
    };
  }
}

function eventResult(c: Cursor, eventId: number, names: string[]): EventResult {
  const status = c.text() as EventResult['status'];
  const source = () => names[c.num()]!;
  const optional = () => { const i = c.opt(); return i === undefined ? undefined : names[i]; };
  const bank = optional();
  const actions = c.array(() => action(c, c.num()));
  const mediaIds = c.ids(), referencedIds = c.ids(), structuralIds = c.ids();
  const missingIds = c.ids(), unsupportedIds = c.ids(), emptyIds = c.ids();
  const edgeBanks: EventResult['edgeBanks'] = [];
  const edges = c.array<[number, string, number]>(() => {
    const from = c.num(), role = c.text(), to = c.num();
    edgeBanks.push([source(), optional()]);
    return [from, role, to];
  });
  const sources = c.array(source);
  const missingBanks = c.array(() => {
    const edgeIndex = c.num(), [actionId, , targetId] = edges[edgeIndex]!;
    return { edgeIndex, bank: edgeBanks[edgeIndex]![0], actionId, targetId,
      bankId: c.num(), bankType: c.opt() };
  });
  const mediaSources: EventResult['mediaSources'] = [];
  edges.forEach(([objectId, role, mediaId], edgeIndex) => {
    if (role === 'media') mediaSources.push({ edgeIndex, bank: edgeBanks[edgeIndex]![0], objectId, mediaId });
  });
  const ambiguousBanks = c.array<[number, string[]]>(() => [c.num(), c.array(source)]);
  return { eventId, status, bank, actions, mediaIds, referencedIds, structuralIds, missingIds,
    unsupportedIds, emptyIds, edges, sources, edgeBanks, ambiguousBanks, missingBanks, mediaSources };
}

export interface EventGraph {
  addBank(name: string, source: Source): Promise<BankInfo>;
  objects(name: string): HircObject[];
  prefetch(name: string): PrefetchRef[];
  mapEvents(ids: readonly number[]): (number[] | undefined)[];
  resolveEvent(id: number, options?: { bank?: string; playOnly?: boolean }): EventResult;
  resolvePlayback(id: number, options?: { bank?: string; missingMedia?: readonly number[] }): PlaybackResult;
  close(): void;
}

/** 同名库拒绝覆盖。与 Python 一样，只能按明确的 Bank 身份跨库。 */
function graph(rt: Runtime<GraphApi>): EventGraph {
  // 同步预留顺序。并发加载时，来源和歧义列表不能取决于请求完成先后。
  const banks = new Map<string, { handle: number; info: BankInfo } | undefined>();
  let closed = false;
  const check = () => { if (closed) throw new Error('事件图已关闭'); };
  function get(name: string) {
    check();
    const bank = banks.get(name);
    if (!bank) throw new Error(`未知来源 ${name}`);
    return bank;
  }
  function put(ids: readonly number[] = []) {
    check();
    const input = new Uint8Array((banks.size + ids.length) * 4);
    const view = new DataView(input.buffer);
    let offset = 0;
    const names: string[] = [];
    for (const [name, bank] of banks) {
      if (!bank) continue;
      names.push(name);
      view.setUint32(offset, bank.handle, true);
      offset += 4;
    }
    for (const id of ids) {
      view.setUint32(offset, u32(id), true);
      offset += 4;
    }
    rt.put(input.subarray(0, offset));
    return names;
  }
  function select(name: string | undefined, missing?: readonly number[]) {
    const names = put(missing);
    const count = names.length;
    const index = name === undefined ? -1 : names.indexOf(name);
    if (name !== undefined && index < 0) names.push(name);
    return { names, count, owner: names.length > count ? count : index };
  }
  return {
    async addBank(name, source) {
      check();
      if (banks.has(name)) throw new Error(`重复 Bank 名称 ${name}`);
      const input = new Input(source);
      banks.set(name, undefined);
      try {
        const c = await rt.run(input, () => rt.api.open_bank(input.size));
        const info = Object.freeze({
          name, version: c.opt()!, bankId: c.opt(), bankType: c.opt(),
          restoredCrlf: c.num(), objectCount: c.num(),
        });
        const handle = c.num();
        if (closed) { rt.api.drop_bank(handle); check(); }
        banks.set(name, { handle, info });
        return info;
      } catch (error) {
        banks.delete(name);
        throw error;
      }
    },
    objects(name) {
      const c = rt.result(rt.api.bank_objects(get(name).handle));
      return c.array(() => object(c));
    },
    prefetch(name) {
      const { handle, info } = get(name);
      const c = rt.result(rt.api.prefetch(handle));
      const refs = [];
      while (c.more) refs.push({ soundId: c.num(), mediaId: c.num(), streamType: c.byte(),
        version: info.version, bankId: info.bankId });
      return refs;
    },
    mapEvents(ids) {
      const count = put(ids).length;
      const c = rt.result(rt.api.map_events(count));
      return ids.map(() => c.byte() ? c.ids() : undefined);
    },
    resolveEvent(id, options = {}) {
      const { names, count, owner } = select(options.bank);
      const c = rt.result(rt.api.resolve_event(count, u32(id), owner, !!options.playOnly));
      return eventResult(c, id, names);
    },
    resolvePlayback(id, options = {}) {
      const { names, count, owner } = select(options.bank, options.missingMedia);
      const c = rt.result(rt.api.resolve_playback(count, u32(id), owner));
      const resolution = eventResult(c, id, names);
      const play = c.byte() ? eventResult(c, id, names) : resolution;
      return { resolution, play, controlOnly: !!c.byte(), nestedEvents: c.ids(),
        unresolvedEvents: c.ids(), companions: c.array(() => [names[c.num()]!, c.ids()]) };
    },
    close() {
      for (const bank of banks.values()) if (bank) rt.api.drop_bank(bank.handle);
      banks.clear();
      closed = true;
    },
  };
}

/** 已知数值事件 ID 时可单独使用 graph.wasm。 */
export async function createGraph(wasm: Wasm): Promise<EventGraph> {
  return graph(await load<GraphApi>(wasm, 'open_bank'));
}

export interface Events extends Bins {
  graph(): EventGraph;
}

/** 直接传入 events.wasm、audio.wasm 或 all.wasm，无需 WAD 或文件系统权限。 */
export async function createEvents(wasm: Wasm): Promise<Events> {
  const rt = await load<GraphApi & BinApi>(wasm, 'open_bank');
  if (!rt.api.parse_bin) throw new TypeError('请使用含 BIN 的 events、audio 或 all 入口');
  return {
    ...binTools(rt),
    graph: () => graph(rt),
  };
}
