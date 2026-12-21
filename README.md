# league-tools

[![PyPI 版本](https://img.shields.io/pypi/v/league-tools.svg)](https://pypi.org/project/league-tools/)
[![Python 版本](https://img.shields.io/pypi/pyversions/league-tools.svg)](https://pypi.org/project/league-tools/)
[![许可证](https://img.shields.io/pypi/l/league-tools.svg)](https://github.com/Virace/league-tools/blob/package/LICENSE)
[![发布流程](https://github.com/Virace/league-tools/actions/workflows/python-publish.yml/badge.svg)](https://github.com/Virace/league-tools/actions/workflows/python-publish.yml)

league-tools 3.0.0 提供英雄联盟 WAD、BIN、BNK、WPK 的读写与 Wwise 事件查询。Python 和浏览器共用 Rust 核心。

- Rust 共享核心，Python 追求极致性能，Web 追求最小 Wasm 体积。
- Python 直接使用原生扩展，支持批量映射、按来源查询、媒体提取和 WAD v3.4 写回。
- [Web 绑定](web/README.md)提供 TypeScript 类型、按功能拆分的 Wasm 和单文件离线脚本。可从裸 BIN、BNK 或已有媒体目录开始，也可以按区间读取 WAD。
- 3.0 保留媒体原件，不在格式库中解码音频。需要纯 Python 或后端切换时固定 `league-tools==2.3.0`。

## 从 WAD 读取选中的一条 WEM

```python
from league_tools import WAD, WPK

with WAD(wad_path) as wad:
    entry = wad.get_entry(wpk_path)  # 包内路径或整数路径哈希
    with WPK(wad.open_entry(entry)) as wpk:
        media = wpk.read_wem(media_id)  # 返回独立 bytes
```

`wad.files` 和 `wpk.files` 是目录。重复 ID 时从后者选择具体记录传给 `read_wem`。
BNK、WPK 的 `read_wem(record, limit=12)` 可按需读取文件头。同号媒体可能分别是预加载片段和完整原件，见[预加载声明与 WEM 配对](docs/audio_mapping.md#预加载声明与-wem-配对)。
WAD 和 WPK 接管输入流并在退出时关闭。WPK 只关闭自己的条目流，外层 WAD 要保持打开。
类型 0 按范围读取，类型 4 按块校验、解压，每个窗口缓存最近两块。类型 1、3 打开时整条解压。
关闭或原位重建 WAD 后，旧条目和窗口失效。重建后请从新目录重新选取。
处理不可信输入时可统一捕获 `league_tools.FormatError`（继承 `ValueError`），涵盖 WAD、BIN、WPK、BNK 和 HIRC 解析错误。原有的具体格式异常仍可单独捕获。来源回调异常原样传播，请勿用宽泛的 `ValueError` 判断文件损坏。HIRC 的格式异常同时兼容 `NativeHIRCError`，重复库名和缺失文件不属于格式错误。

需在关闭后比较两份包时，分别用 `wad.snapshot()` 导出[只读目录](docs/formats_wad.md#比较只读目录)，再调用 `old.diff(new)`。比较保留重复记录，无需读取文件正文。
`wad.read_entry(entry)` 返回整个条目的逻辑字节并检查类型 4 的所有块。不同条目流可并发读取，同一 WPK 请串行使用。

BIN、WPK 默认严格解析。显式使用 `strict=False` 时先检查 `complete` 和 `diagnostics`，
再决定如何使用部分结果。错误类型、跨 Bank 引用与 Wwise 125 的支持边界见[迁移说明](docs/native_audio_migration.md)。

## 只有部分 WAD 数据时

`WAD.from_source` 接受逻辑长度和按偏移读取的对象，允许缓存中只有目录和目标区域。`source.read_at(offset, length)` 须返回指定长度的 `bytes`。`source.size` 和偏移使用字节数。可提供 `version` 标识，读取前后校验版本。详见[区间源与条目窗口](docs/formats_wad.md#区间源与条目窗口)。

```python
from league_tools import WAD, WPK

with WAD.from_source(source, name="DATA/FINAL/Champions/Yasuo.en_US.wad.client") as wad:
    with WPK(wad.open_entry(wad.get_entry(wpk_path))) as audio:
        positions = audio.find_media(media_id)
        if len(positions) == 1:
            header = audio.read_wem(positions[0], limit=12)
```

## 安装

Python 3.0.0 支持标准 CPython 3.10 及以上版本。升级前请阅读[发布说明与迁移指南](https://github.com/Virace/league-tools/blob/package/docs/native_audio_migration.md)。

```sh
python -m pip install league-tools==3.0.0
```

没有匹配的原生 wheel 时，源码构建需要 Rust 和 C 编译工具链。也可以在仓库根目录用 uv 和 Maturin 构建后安装。

```powershell
uv build --python 3.15
```

```powershell
# Windows x64 本地构建示例，在目标 Python 环境中运行
python -m pip install ./dist/league_tools-3.0.0-cp310-abi3-win_amd64.whl
```

3.0 没有通用 wheel 和运行时后端选择。已有调用需要移除 `set_backend` 等入口。`NativeHIRC` 仍可追加 Bank，修改已解析的 Python 对象视图不会改变 Rust 查询结果。参阅[迁移说明](docs/native_audio_migration.md)和[构建与验证](docs/development_testing.md)。
运行库无需安装 wwiser 或 XML 工具。旧版 `WwiserHIRC`、`WwiserManager` 调用需要 `league-tools<2`。Wwise 145 的 Layer/Blend 容器使用真实 VALORANT BNK 与 [wwiser 对照](tools/wwiser/README.md)，见[样本说明](tests/fixtures/README.md)。

## 使用

```python
from league_tools import BIN, BNK, WAD, WADBuilder

# 读取配置，按目录选择内嵌的媒体
groups = BIN("path/to/skin.bin").data
with BNK("path/to/audio.bnk") as bank:
    if bank.files:
        wem = bank.read_wem(bank.files[0])

# 创建新包，或用已有目录另存为 v3.4
WADBuilder().add("plugins/demo/config.json", b'{"enabled": true}').save(
    "demo.wad.client"
)
with WAD("demo.wad.client") as wad:
    wad.rebuild(
        {"plugins/demo/config.json": b'{"enabled": false}'},
        output="demo.modified.wad.client",
    )
```

`rebuild` 省略 `output` 时会原位重建。默认原样存储 `.bnk` 和 `.wpk`，其余使用 zstd。游戏更新或修复可能还原客户端文件。日志默认关闭，可用 `enable_logging()` 和 `disable_logging()` 控制。

- [基础 API](docs/api_basics.md)和[格式总览](docs/formats_overview.md)
- [WAD](docs/formats_wad.md)、[BIN](docs/formats_bin.md)、[BNK](docs/formats_bnk.md)、[WPK](docs/formats_wpk.md)
- [音频映射](docs/audio_mapping.md)、[Bank 事件解释](docs/audio_bank_parsing.md)和[性能基准](docs/audio_performance.md)

## 音频映射建议

只需要双向映射时，可以一次传入一个或多个事件库。值可以是路径、完整 BNK 字节或可定位流。

```python
from league_tools import AudioEventMapper, BIN

mapping = AudioEventMapper.map_banks(
    BIN("path/to/skin.bin"),
    {"sfx": "path/to/sfx_events.bnk", "vo": "path/to/vo_events.bnk"},
)
```

同时需要库级预加载声明时，改用 `mapping, refs = AudioEventMapper.map_banks_with_prefetch(events, banks)`。
即使事件名列表为空，也能从 `refs[库名]` 取得已核实的 Wwise 145 Sound 声明，无需读取媒体。
要查看对象、追加 Bank 或反复查询，请保留 `NativeHIRC` 图。批量简表包含停止等动作引用的目标。按播放动作选候选时，使用 `resolve_playback` 并核对诊断和实际媒体位置。

```python
from league_tools import NativeHIRC

graph = NativeHIRC.from_bnk("path/to/events.bnk")
result = graph.resolve_playback(event_id, bank="events.bnk")
if result.control_only:
    print("纯控制事件")
elif result.play.status == "complete":
    print(result.play.media_ids)
else:
    print(result.play.status, result.play.missing_ids, result.play.ambiguous_banks)
```

## 参考

- WPK 参考 [Morilli/bnk-extract](https://github.com/Morilli/bnk-extract)
- WAD 结构与部分逻辑来源于 [CommunityDragon/CDTB](https://github.com/CommunityDragon/CDTB) 与 [Pupix/lol-file-parser](https://github.com/Pupix/lol-file-parser)
- WAD v3.4 写入格式与存储策略对照了 [LeagueToolkit/cslol-manager](https://github.com/LeagueToolkit/cslol-manager)、[LeagueToolkit/LeagueToolkit](https://github.com/LeagueToolkit/LeagueToolkit) 与 [tarngaina/ltMAO](https://github.com/tarngaina/ltMAO) 的实现做佐证，未复制其代码
- BNK 结构参考 [Xentax Wiki](http://wiki.xentax.com/index.php/Wwise_SoundBank_(*.bnk))
- `NativeHIRC` 的 `MusicSwitch` / 音乐容器读取顺序在调试阶段参考了 [Neinndall/AssetsManager](https://github.com/Neinndall/AssetsManager) 的 BNK 解析实现，用于交叉校验 Wwise 145 样本的偏移处理
- 音乐播放列表、决策树与动作字段使用 [bnnm/wwiser](https://github.com/bnnm/wwiser) v20260808 交叉核对。该工具和 lxml 仅开发时需要。

## 维护

- 维护者：**Virace**（[孤独的未知数](https://x-item.com)）
- 开发与测试标准：[docs/development_testing.md](docs/development_testing.md)
- 发布与维护流程：[docs/release_workflow.md](docs/release_workflow.md)
- Wwise 黑箱转白箱可行性记录：[docs/wwise_reverse_engineering_feasibility.md](docs/wwise_reverse_engineering_feasibility.md)
- 许可证：[GPLv3](https://github.com/Virace/league-tools/blob/package/LICENSE)

## 感谢

- [@Morilli](https://github.com/Morilli/bnk-extract)（bnk-extract）
- [@Pupix](https://github.com/Pupix/lol-file-parser)（lol-file-parser）
- [@CommunityDragon](https://github.com/CommunityDragon/CDTB)（CDTB）
- [@Neinndall](https://github.com/Neinndall/AssetsManager)（AssetsManager，提供 BNK / 音乐容器解析对照思路）
- [@bnnm](https://github.com/bnnm/wwiser)（wwiser，提供 BNK XML 导出与结构对照能力）
- [@vgmstream](https://github.com/vgmstream/vgmstream)（vgmstream）
