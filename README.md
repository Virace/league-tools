# league-tools

[![PyPI 版本](https://img.shields.io/pypi/v/league-tools.svg)](https://pypi.org/project/league-tools/)
[![Python 版本](https://img.shields.io/pypi/pyversions/league-tools.svg)](https://pypi.org/project/league-tools/)
[![许可证](https://img.shields.io/pypi/l/league-tools.svg)](https://github.com/Virace/league-tools/blob/package/LICENSE)
[![发布流程](https://github.com/Virace/league-tools/actions/workflows/python-publish.yml/badge.svg)](https://github.com/Virace/league-tools/actions/workflows/python-publish.yml)

WAD、BIN、BNK、WPK 文件处理工具库。

## 从 WAD 读取选中的一条 WEM

```python
from league_tools import WAD, WPK

with WAD(wad_path) as wad:
    entry = wad.get_entry(wpk_path)  # 包内路径或整数路径哈希
    with WPK(wad.open_entry(entry)) as wpk:
        media = wpk.read_wem(media_id)  # 返回独立 bytes
```

`wad.files` 和 `wpk.files` 是目录。重复 ID 时从后者选择具体记录传给 `read_wem`。
BNK、WPK 的 `read_wem(record, limit=12)` 可按需读取文件头。同号媒体可能分别是预加载片段和完整原件，见[预加载声明与 WEM 配对](https://github.com/Virace/league-tools/blob/package/docs/audio_mapping.md#预加载声明与-wem-配对)。
WAD 和 WPK 接管输入流并在退出时关闭。WPK 只关闭自己的条目流，外层 WAD 要保持打开。
类型 0 按范围读取，类型 4 按块校验、解压，每个窗口缓存最近两块。类型 1、3 打开时整条解压。
关闭或原位重建 WAD 后，旧条目和窗口失效。重建后请从新目录重新选取。
`wad.read_entry(entry)` 返回整个条目的逻辑字节并检查类型 4 的所有块。不同条目流可并发读取，同一 WPK 请串行使用。

BIN、WPK 默认严格解析。显式使用 `strict=False` 时先检查 `complete` 和 `diagnostics`，
再决定如何使用部分结果。错误类型、跨 Bank 引用与 Wwise 125 的支持边界见[迁移说明](https://github.com/Virace/league-tools/blob/package/docs/native_audio_migration.md)。

开发使用标准 CPython 3.15，运行 `uv run --python 3.15 pytest -q`。已有低版本环境时先指定独立的
`UV_PROJECT_ENVIRONMENT`。支持 Python 3.10 起，3.14 起默认使用标准库 `compression.zstd`，
缺少该模块的定制构建请安装 `league-tools[zstd]`。

## 介绍

`league-tools` 是一个用于处理英雄联盟资源文件的 Python 库，提供对以下格式的底层解析能力：

- `WAD`（`.wad.client`）：资源包（模型、贴图、音频等）
- `BIN`（`.bin`）：游戏配置与逻辑数据
- `BNK`（`.bnk`）：Wwise SoundBank 音频元数据
- `WPK`（`.wpk`）：Wwise 打包音频文件

音频事件映射默认推荐使用 `NativeHIRC`：

- 只关注事件映射所需的 HIRC 音频信息
- 直接从 `events.bnk` 读取，速度明显快于 `wwiser -> XML`
- 更适合默认映射链和批量分析

现支持 Layer/Blend 容器（HIRC 9）的子对象映射，已用 Wwise 145 的真实 VALORANT BNK 与官方 wwiser 对照验证。测试代码和本地样本准备说明见 [样本目录说明](https://github.com/Virace/league-tools/blob/package/tests/fixtures/README.md)。

从 2.0.0 起，发行包移除了 `WwiserHIRC`、`WwiserManager` 和运行时 XML 接口。依赖旧接口的项目可先限定 `league-tools<2`，再按[事件与媒体接口迁移](https://github.com/Virace/league-tools/blob/package/docs/native_audio_migration.md)切换到原生解析。需要与 XML 核对时使用[开发对照工具](https://github.com/Virace/league-tools/blob/package/tools/wwiser/README.md)。

## 安装

```bash
pip install league-tools
```

从 2.1.0 起，标准 CPython 3.10+ 在 Windows x64、Linux（glibc 2.17+，x86_64 和 ARM64）和 macOS（Intel 和 Apple Silicon）上可自动安装带 Rust 加速的 wheel。没有匹配的原生包时可使用通用 wheel，调用方式相同。安装时无需本地 Rust 工具链。详见[构建和验证说明](https://github.com/Virace/league-tools/blob/package/docs/development_testing.md#构建与验证原生加速包)。

如需基于发布分支安装最新代码：

```bash
pip install -e "git+https://github.com/Virace/league-tools@package#egg=league_tools"
```

## 选择加速后端

从 2.2.0 起，可在运行时选择三种模式。默认使用 `auto`。可以在启动 Python 前设置环境变量
`LEAGUE_TOOLS_BACKEND`，也可以在首次使用加速功能前调用 `set_backend()`。

| 模式 | 行为 |
| --- | --- |
| `auto` | 优先使用 Rust。扩展无法加载或输入不受支持时，沿用 Python 实现。 |
| `rust` | 立即检查扩展。扩展加载失败或当前输入需要 Python 回退时，抛出 `league_tools.RustBackendError`。 |
| `python` | 跳过 Rust 加速。即使安装了原生 wheel，解析与映射也使用 Python。 |

```python
import league_tools as lt

lt.set_backend("rust")
mapping = lt.AudioEventMapper.map_banks(["Play_Test"], {"sfx": "sfx_events.bnk"})
```

环境变量在导入 `league_tools` 时读取一次。若设为 `rust` 且扩展不可用，导入就会失败。导入成功后，
API 可覆盖初始模式。首次使用加速功能后，整个进程共用该模式，切换会抛出 `RuntimeError`。
传入其他模式名会抛出 `ValueError`。`get_backend()` 返回配置值，包括 `auto`。
`is_rust_available()` 会显式尝试加载扩展，即使在 `python` 模式也只探测可用性，不改变计算方式。

强制 Rust 的范围包括 WAD 目录查询、WPK 目录前缀、BIN 事件名、事件哈希、
HIRC 解码、直接映射和 WEM 原件判定。例如混入缺少 HIRC 的库时，`auto` 继续用 Python 映射，`rust` 直接报错。
文件读写、可编辑图的 `build_mapping()` 和详细查询仍由 Python 处理。具体限制见[开发测试](https://github.com/Virace/league-tools/blob/package/docs/development_testing.md#构建与验证原生加速包)。

## 使用

基础使用示例（四种核心格式）：

```python
from pathlib import Path

from league_tools import BIN, BNK, NativeHIRC, WAD, WPK

# 1) WPK：提取音频文件
wpk = WPK("path/to/audio.wpk")
wem_files = wpk.extract_files()

# 2) BNK：提取内嵌WEM
bnk = BNK("path/to/events.bnk")
bnk_wem_files = bnk.extract_files()

# 3) WAD：按已知路径提取文件
wad = WAD("path/to/archive.wad.client")
wad.extract(
    ["assets/sounds/vo/champions/gwen/skin01/vo_gwen_skin01_events.bnk"],
    out_dir=Path("./wad_output"),
)

# 4) BIN：读取音频事件组数据
bin_file = BIN("path/to/skin.bin")
audio_groups = bin_file.data

# 5) NativeHIRC：默认推荐的 events.bnk 解析入口
hirc = NativeHIRC.from_bnk("path/to/vo_events.bnk")
```

日志默认关闭；上游项目可按需手动开启：

```python
from league_tools import enable_logging, disable_logging

enable_logging()
# ... 业务逻辑 ...
disable_logging()
```

WAD 打包与替换（输出固定 v3.4）：

```python
from league_tools import WAD, WADBuilder

# 从零创建
WADBuilder() \
    .add('plugins/demo/config.json', b'{"enabled": true}') \
    .save('demo.wad.client')

# 打开已有 WAD，替换其中的文件后另存（output 省略则覆盖源文件）
wad = WAD('path/to/archive.wad.client')
wad.rebuild(
    {'plugins/demo/config.json': b'{"enabled": false}'},
    output='archive.modified.wad.client',
)
```

说明：`.bnk`/`.wpk` 原样存储，其余 zstd 压缩；头部签名置零（客户端不校验）。
注意游戏客户端更新/修复会按清单还原被修改的 WAD。

详细示例与格式文档：

- [基础 API 与快速上手](https://github.com/Virace/league-tools/blob/package/docs/api_basics.md)
- [格式总览](https://github.com/Virace/league-tools/blob/package/docs/formats_overview.md)
- [WAD 解析](https://github.com/Virace/league-tools/blob/package/docs/formats_wad.md)
- [BIN 解析](https://github.com/Virace/league-tools/blob/package/docs/formats_bin.md)
- [BNK 解析](https://github.com/Virace/league-tools/blob/package/docs/formats_bnk.md)
- [WPK 解析](https://github.com/Virace/league-tools/blob/package/docs/formats_wpk.md)
- [音频映射](https://github.com/Virace/league-tools/blob/package/docs/audio_mapping.md)
- [音频 Bank 事件解释（开发）](https://github.com/Virace/league-tools/blob/package/docs/audio_bank_parsing.md)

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
需要查看或修改对象、反复查询事件时，保留 `NativeHIRC` 图。

```python
from league_tools import AudioEventMapper, BIN, NativeHIRC

bin_file = BIN("path/to/skin.bin")
hirc = NativeHIRC.from_bnk("path/to/events.bnk")
mapping = AudioEventMapper(bin_file, hirc).build_mapping()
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
- 开发与测试标准：[docs/development_testing.md](https://github.com/Virace/league-tools/blob/package/docs/development_testing.md)
- 发布与维护流程：[docs/release_workflow.md](https://github.com/Virace/league-tools/blob/package/docs/release_workflow.md)
- Wwise 黑箱转白箱可行性记录：[docs/wwise_reverse_engineering_feasibility.md](https://github.com/Virace/league-tools/blob/package/docs/wwise_reverse_engineering_feasibility.md)
- 许可证：[GPLv3](https://github.com/Virace/league-tools/blob/package/LICENSE)

## 感谢

- [@Morilli](https://github.com/Morilli/bnk-extract)（bnk-extract）
- [@Pupix](https://github.com/Pupix/lol-file-parser)（lol-file-parser）
- [@CommunityDragon](https://github.com/CommunityDragon/CDTB)（CDTB）
- [@Neinndall](https://github.com/Neinndall/AssetsManager)（AssetsManager，提供 BNK / 音乐容器解析对照思路）
- [@bnnm](https://github.com/bnnm/wwiser)（wwiser，提供 BNK XML 导出与结构对照能力）
- [@vgmstream](https://github.com/vgmstream/vgmstream)（vgmstream）
