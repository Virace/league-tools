# league-tools-web

TypeScript 绑定读取 WAD、BIN、BNK 和 WPK，查询 Wwise 事件，比较 WEM 预加载片段。格式和求解规则来自同仓的 Rust 核心。Web 只读，应用控制文件授权、网络、解压、缓存、取消和音频解码。库不会自行请求 Wasm、客户端内容或解压器。

正式版发布后，通过 `npm install league-tools-web` 安装。Web 独立发版，版本号与 Python 分开管理。维护者参阅[发布流程](https://github.com/Virace/league-tools/blob/package/docs/release_workflow.md#web-发布到-npm)。

## 本地构建

在仓库根目录使用带 `wasm32-unknown-unknown` 目标的 Rust、Node.js 和 npm。开发时使用 Rust 1.100.1 和 Node.js 24.22.2。

```powershell
npm --prefix web ci --ignore-scripts
npm --prefix web run check
npm --prefix web run build
# 只重建指定的 Wasm 和内嵌脚本
npm --prefix web run wasm -- events media
# 另建只读 WPK 所需的两种合包
npm --prefix web run wasm -- wad+wpk events+wpk+wad
# 生成供其他项目本地安装的 tgz，输出到当前目录
npm pack ./web --ignore-scripts
```

完整构建在 `web/dist` 生成 ES 模块、类型声明、11 个预设 Wasm 以及对应的 `*.inline.js`。可用 `+` 连接入口名另建合包。每个 Wasm 的导入列表均为空。不同功能可以共用一个实例，页面只需要加载使用的入口。`npm pack` 会收录已构建的所有入口、类型及许可证，打包前检查 `web/dist` 中的自选合包也已重建。

本地试装可运行 `npm install ./league-tools-web-3.0.0.tgz`，按实际版本替换文件名。从 `league-tools-web` 或 `league-tools-web/media` 等子路径导入。二进制文件可通过 `league-tools-web/wpk.wasm` 等路径交给打包器，静态页面可直接部署所需的 `dist` 文件。库没有运行时 npm 依赖。

| 入口 | 适用输入 | 工厂 | Wasm 字节 | gzip | Brotli |
| --- | --- | --- | ---: | ---: | ---: |
| `wem` | 裸 WEM 或应用已有的媒体目录 | `createWem` | 4,137 | 2,341 | 2,147 |
| `bin` | BIN、事件名称哈希 | `createBin` | 22,086 | 10,766 | 9,435 |
| `wpk` | WPK 目录及选定媒体 | `createWpk` | 28,962 | 13,596 | 11,806 |
| `bnk` | 媒体 BNK 的 DIDX、DATA 与旧版恢复 | `createBnk` | 47,891 | 23,484 | 20,738 |
| `graph` | 已知事件 ID 和事件 BNK | `createGraph` | 55,595 | 26,838 | 23,545 |
| `events` | BIN、名称哈希和一组事件图 | `createEvents` | 69,854 | 33,661 | 29,207 |
| `media` | WPK、媒体 BNK、WEM | `createMedia` | 62,887 | 29,442 | 25,790 |
| `wad` | WAD 目录、快照、条目和子块窗口 | `createWad` | 62,235 | 29,719 | 25,964 |
| `diff` | WAD 读取和目录比较 | `createWad` + `createDiff` | 68,110 | 32,338 | 28,163 |
| `audio` | 事件及媒体 | `createEvents` + `createMedia` | 110,715 | 51,661 | 44,725 |
| `all` | 事件、媒体、WAD 及目录比较 | `createEvents` + `createMedia` + `createWad` + `createDiff` | 158,829 | 73,256 | 62,492 |
| `wad+wpk` | 自选，已知 WAD 中的 WPK 路径和 ID | `createWad` + `createWpk` | 77,395 | 36,515 | 31,180 |
| `events+wpk+wad` | 自选，从 WAD 内的 BIN 与事件库查询 WPK | `createEvents` + `createWpk` + `createWad` | 129,362 | 60,580 | 51,660 |

单线程 Wasm 使用 talc 分配内存，以 `spin::Mutex` 保护实例内的同步输入和输出缓冲区。独立的 `bin`、`wem` 及两者的组合按 `no_std` 构建。共享内存目标保留标准分配器和线程局部缓冲区。读取同一批 151 份媒体目录、14,520 条媒体后，`all` 的线性内存为 246 页（每页 64 KiB），与上轮相同。

表中为本次构建结果。压缩大小只计 Wasm。工具链变化会影响字节数，`build.mjs` 也记录 Rust 原始输出与含 JavaScript 的单文件大小。

## 从裸事件库开始

在网页中通过 ES 模块导入。调用方可以传入二进制字节、已编译的 `WebAssembly.Module` 或已实例化的 `WebAssembly.Instance`。以下示例中的 `bank` 可以是用户选择的 `File`、`Blob`、`Uint8Array` 或区间源，`skin` 是解压后的 BIN 字节。

```js
import { createEvents } from './dist/index.js';

const events = await createEvents(await (await fetch('./dist/events.wasm')).arrayBuffer());
const declarations = events.parseBin(skin);
const graph = events.graph();
try {
  const info = await graph.addBank(bankPath, bank);
  const id = events.hash(eventName);
  const [references] = graph.mapEvents([id]);
  const result = graph.resolvePlayback(id, { bank: bankPath });
  console.log(info, declarations.groups, references, result.play.mediaIds);
} finally {
  graph.close();
}
```

- `mapEvents` 返回按输入排列的简表。未命中为 `undefined`，命中但没有引用时为空列表。引用可包含 Stop 等动作的目标。
- `EventResult.missingBanks` 逐目标边列出缺失引用的 `bank`、`actionId`、`targetId`、`bankId` 和可选 `bankType`。`mediaSources` 逐媒体边列出 `bank`、`objectId`、`mediaId`，含结构引用。两者保留原序和同号来源，用 `edgeIndex` 回查 `edges` 与 `edgeBanks`。声明来源不决定物理文件。更新时请配套替换 JS 和 Wasm。
- `resolveEvent` 提供带来源的详细诊断。`resolvePlayback` 返回原始 `resolution`、播放分支 `play`、`controlOnly`、`nestedEvents`、`unresolvedEvents` 和 `companions`。控制分支与资源位置分开处理。用 `missingMedia` 指定缺少物理位置的候选以复查配套库。只向图中加入当前范围内的库，详见[播放证据](../docs/native_audio_migration.md#从事件到可播放候选)。
- `addBank` 按调用顺序保留来源，同名会报错。等待加载完成后再查询。`objects(name)` 和 `prefetch(name)` 返回投影视图及已核对的 Sound 声明，不会改变内部图。
- BIN 和 WPK 默认严格。传 `{ strict: false }` 后须检查 `complete` 和 `diagnostics`，源本身的短读、版本变化或回调异常仍会中断操作。

## 异步区间源

`size`、读取偏移与 WAD 路径哈希使用 `bigint`，单次读取长度为 `number`。`readAt(offset, length)` 需精确返回 `[offset, offset + length)` 的全部字节。一个源只表示一个固定版本，可提供 `version` 供读取时检查。源也可以直接使用 `Blob` 或 `Uint8Array`。读取期间请保持内容稳定。

```ts
import { createWpk, createWad, instantiate } from './dist/index.js';
import type { Decompress, RangeSource } from './dist/index.js';

async function readOriginal(
  bytes: Uint8Array<ArrayBuffer>, source: RangeSource, name: string,
  path: string, mediaId: number, decompress: Decompress
) {
  const instance = await instantiate(bytes); // wad+wpk.wasm 或 all.wasm
  const wad = await createWad(instance);
  const media = await createWpk(instance);
  const directory = await wad.open(source, { name, decompress });
  try {
    const window = await directory.openEntry(directory.getEntry(path));
    const archive = await media.openWpk(window);
    try {
      return await archive.readWem(mediaId);
    } finally {
      archive.close();
    }
  } finally {
    directory.close(); // 一并关闭其条目窗口
  }
}
```

`name` 使用 WAD 逻辑路径，例如 `DATA/FINAL/Champions/Aatrox.wad.client`。也可传 `subchunktoc` 指定已解压的块表。类型 0 直接换算区间，类型 4 按块读取并校验命中的块。类型 1、3 整条解压。`decompress(codec, bytes, expectedSize)` 由应用提供，返回等长的 `Uint8Array` 或 Promise。无压缩数据无需解压器。宿主可以给单次分配、传输和缓存设置上限。

`findEntries` 和 `findMedia` 保留所有匹配。重复哈希或媒体 ID 会让唯一查询报错，请选择当前目录中的具体记录。主入口导出的 `FormatError` 用于核心格式错误，单文件入口使用 `LeagueTools.FormatError`。WAD 使用其子类 `WadFormatError`。区间读取和解压回调抛出的异常保留原对象。`readWem(record, 12)` 最多读取前 12 字节。Wwise 125 错位库会扫描 DATA，读取前检查 `recoveryIssues`。`matchWem(id, fragment, sources)` 接受命名目录的 `Map`，保留同号候选，只有 `exact` 计入 `matches`。`hash_only` 也不算完全匹配。

远端适配器负责固定清单、把逻辑区间映射到传输块、核对响应与原件摘要、复用块缓存。不要将短读补零。若 HTTP Range 被忽略，须在读取整包前拒绝响应。浏览器可能无法读取跨域的 `Content-Range`，需要独立的区间校验依据，或由能够验证该响应头的宿主处理。应用可以在 `readAt` 内用 `AbortSignal` 取消，拒绝的 Promise 会释放对应的挂起请求。

已打开 `riotmanifest` Web 开发版清单时，用下面的适配接入上面的 `readOriginal`。读取长度转换为 `bigint`。固定清单 ID 在关闭后仍能取得，因此在 `version` 取值时用空区间计划检查文件和清单是否仍有效。这会进入一次规划接口，无需读取 Bundle。换版或取消时关闭旧文件并丢弃过期结果。

```js
const file = manifest.openFile(name);
try {
  const source = {
    size: file.size,
    get version() {
      file.plan([]);
      return manifest.id;
    },
    readAt: (offset, length) => file.readAt(offset, BigInt(length)),
  };
  const original = await readOriginal(bytes, source, name, path, mediaId, decompress);
} finally {
  file.close();
}
```

## 目录快照与比较

`wad.wasm` 支持导出快照。还需要比较时，加载 `diff.wasm` 或 `all.wasm`。以下示例复用同一实例，`oldSource` 和 `newSource` 可为本地文件或上面的区间源。

```js
import { createDiff, createWad, instantiate } from './dist/index.js';

const instance = await instantiate(bytes);
const wad = await createWad(instance);
const diff = await createDiff(instance);
async function snapshot(source) {
  const directory = await wad.open(source);
  try {
    return directory.snapshot();
  } finally {
    directory.close();
  }
}
const old = await snapshot(oldSource);
const next = await snapshot(newSource);
const report = diff(old, next, ['data/characters/yasuo/skins/skin0.bin']);
console.log(report.entries, report.missingPaths);
```

快照的 `files` 是按原序展开的只读记录，`wadSignature(record)` 可从模块导入。快照不持有源或活动句柄，关闭后仍可比较。请将同一 JS 模块实例生成的原始快照传给 `diff`，复制或跨 Worker 传递后的对象没有关联的目录字节。单文件版 `diff.inline.js` 的 `LeagueTools.open()` 提供 `{ wad, diff }`。

省略路径或传 `undefined`、`null` 时比较全部哈希。`[]` 表示空集，字符串表示单个路径。两侧均无记录的指定路径列入 `missingPaths`。每组 `oldSections` 和 `newSections` 保留重复记录和原序，判定时忽略顺序和存储位置。状态为 `added`、`removed`、`changed` 或 `unchanged`。签名一致仅说明[所比较的目录字段](../docs/formats_wad.md#比较只读目录)一致。

## 单文件离线使用

构建时将选定的 `*.inline.js` 内容放进 HTML 的经典 `<script>` 标签，可省去外部模块和 Wasm 请求。只嵌入一种入口。`all.inline.js` 提供以下用法。

```html
<script><!-- 构建时替换为 all.inline.js 的内容 --></script>
<script>
  LeagueTools.open().then(({ events, media, wad }) => {
    console.log(events.hash('Play_vo_Yasuo_YasuoR_cast3D'));
  });
</script>
```

`audio.inline.js` 返回 `events` 和 `media`。单功能脚本的返回字段与入口同名，如 `(await LeagueTools.open()).graph`。压缩数据仍需宿主离线提供解压器。制定内容安全策略时，允许相应脚本及 Wasm 编译。若解压器从内嵌 `data:` URL 取自身字节，需要允许该协议。

## 复核

按[样本说明](../tests/fixtures/README.md)准备 VALORANT BNK 及 wwiser 摘要，运行 `npm --prefix web run verify`。验证会从本地文件检查两个 Layer 容器、事件引用、Play 分支和来源，不下载游戏数据。

2026-12-21 在内置浏览器中用亚索 R 的同一条原件复核。时间为本机单次观察，网络、设备和缓存状态都会影响结果。

- `events+wpk+wad` 从本机 HTTP 打开。单文件加载后没有额外资源请求。静态页只加载一个 Wasm，模块启动约 22 ms，宿主解压器初始化后约 40 ms 取得首条 WEM。该 Wasm 线性内存容量由 1,114,112 增至 1,835,008 字节，不含 JS 和宿主解码器。
- `all` 联调独立的 `riotmanifest` Web 读取器。下载并校验固定清单 `71598DE0893FA296` 共 17,389,471 字节，约 8.7 秒。打开清单约 1.0 秒，首次查到原件约 6.0 秒。两个 WAD 共读 13 个逻辑区间、177,448 字节。CDN 响应为 6 个 206，合计 411,620 字节。跨域未公开 `Content-Range`，选择 `rangeCheck: "content"`，按固定清单校验分片，并与独立留存的压缩区间 SHA-256 对照。复查 6 次没有新增传输。
- 候选为 `133696230`、`478375509`、`789203272`。首条 11,331 字节，交给外部 `vgmstream-lite` 得到 44.1 kHz 单声道音频。首 4,096 帧、回到起点后的首块及 WAV 内全部 55,495 帧的 PCM16 摘要与 Python 对照一致。没有测试 `file://`、自动发现版本、实际扬声器或保存对话框。
