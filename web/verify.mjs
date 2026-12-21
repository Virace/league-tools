// 复用 Python 专项验证的同一份原始 BNK 及官方 wwiser 参考结果，不下载游戏文件。
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { createBin, createEvents, createGraph } from './dist/index.js';

const dir = new URL('../tests/fixtures/external/valorant/', import.meta.url);
const bank = readFileSync(new URL('SB_Weapons_Base.bnk', dir));
const reference = JSON.parse(readFileSync(new URL('layer-reference.json', dir), 'utf8'));
assert.equal(createHash('sha256').update(bank).digest('hex'), reference.bank_sha256);

const wasm = name => readFileSync(new URL(`./dist/${name}.wasm`, import.meta.url));
for (const build of ['graph', 'events', 'audio', 'all']) {
  const events = build === 'graph' ? await createBin(wasm('bin')) : await createEvents(wasm(build));
  const graph = build === 'graph' ? await createGraph(wasm(build)) : events.graph();
  let read = 0;
  try {
    const info = await graph.addBank('weapons', {
      size: BigInt(bank.length),
      async readAt(offset, length) {
        read += length;
        return bank.subarray(Number(offset), Number(offset) + length);
      },
    });
    assert.equal(info.version, reference.bank_version);
    const layers = graph.objects('weapons').filter(node => node.kind === 9);
    assert.deepEqual(Object.fromEntries(layers.map(node => [
      node.objectId, { direct_parent_id: node.directParentId, child_ids: node.childIds },
    ])), reference.layers);
    const expected = Object.entries(reference.event_to_file_ids);
    const ids = expected.map(([name]) => events.hash(name));
    assert.deepEqual(graph.mapEvents(ids), expected.map(([, media]) => media));
    for (const [i, [name, media]] of expected.entries()) {
      assert.deepEqual(graph.resolveEvent(ids[i]).referencedIds, media);
      // wwiser layer.xml 中 838577345 为 Play，沿 580271668 → 841678079 到四个 Sound。
      // 同事件的 992615065 和 327444408 是 Stop，只在完整引用中出现。
      const playable = name === 'Play_Wp_Knife_Hit_Confirm'
        ? [67897867, 82896374, 353100099, 982747022] : media;
      const result = graph.resolveEvent(ids[i], { playOnly: true });
      assert.deepEqual(result.mediaIds, playable);
      assert.deepEqual(result.sources, ['weapons']);
      const playback = graph.resolvePlayback(ids[i]);
      assert.deepEqual(playback.resolution.referencedIds, media);
      assert.deepEqual(playback.play.mediaIds, playable);
      assert.equal(playback.controlOnly, false);
    }
    console.log(build, { objects: info.objectCount, layers: layers.length, read, total: bank.length });
  } finally {
    graph.close();
  }
}
