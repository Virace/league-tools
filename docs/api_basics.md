# API 基础用法

本文提供 `league-tools` 对外 API 的最小使用方式。复杂参数、进阶场景与边界处理请参考各格式专门文档。

## 1. 对外入口

顶层可直接导入：

```python
from league_tools import (
    BIN,
    BNK,
    NativeHIRC,
    WPK,
    WAD,
    WADBuilder,
    AudioEventMapper,
    AudioMapping,
    MappingAnalyzer,
    compare_wem,
    inspect_wem,
    match_wem,
    EventResult,
    PlaybackResult,
    EntryWindow,
    RangeSource,
    enable_logging,
    disable_logging,
    is_logging_enabled,
)
```

运行时 HIRC 统一使用 NativeHIRC。参阅[单事件和按需读取](native_audio_migration.md)及[预加载声明与 WEM 配对](audio_mapping.md#预加载声明与-wem-配对)。

### 3.0 的运行方式

Python 包内的 `_native` 扩展与 [Web](../web/README.md) 使用同一套 Rust 核心。Python 目标平台没有匹配的 wheel 时需从源码编译，见[构建与验证原生包](development_testing.md#构建与验证原生包)。需要基于纯 Python 运行的旧项目可先固定 `league-tools==2.3.0`。

- `WAD.from_source(source, name=...)` 从按偏移供数的[区间源](formats_wad.md#区间源与条目窗口)建立目录，`open_entry` 返回可定位的 `EntryWindow`。
- `NativeHIRC.resolve_event` 保留原始动作和诊断。`resolve_playback` 同时返回可播放分支、嵌套事件及控制动作证据。已解析的内部图只读。
- `AudioEventMapper.map_banks` 直接构建双向引用简表。需要查看对象时保留 `NativeHIRC` 图，再用 `build_mapping()`。

## 2. 四种格式最小示例

```python
from pathlib import Path

from league_tools import BIN, BNK, WAD, WPK

# WPK: 提取 WEM 文件
wpk = WPK("path/to/audio.wpk")
wem_files = wpk.extract_files()

# BNK: 提取内嵌 WEM 文件
bnk = BNK("path/to/audio.bnk")
bnk_wem_files = bnk.extract_files()

# WAD: 按已知资源路径提取
wad = WAD("path/to/archive.wad.client")
wad.extract(
    ["assets/sounds/vo/champions/gwen/skin01/vo_gwen_skin01_events.bnk"],
    out_dir=Path("./wad_output"),
)

# BIN: 读取音频组信息
bin_file = BIN("path/to/skin.bin")
audio_groups = bin_file.data
```

## 3. WAD 打包与替换

输出固定为 v3.4，详细行为见 [WAD 解析](formats_wad.md)。

```python
from league_tools import WAD, WADBuilder

# 从零创建 WAD
WADBuilder() \
    .add("plugins/demo/config.json", b'{"enabled": true}') \
    .save("demo.wad.client")

# 打开已有 WAD，替换其中的文件（output 省略则覆盖源文件）
wad = WAD("path/to/archive.wad.client")
wad.rebuild(
    {"plugins/demo/config.json": b'{"enabled": false}'},
    output="archive.modified.wad.client",
)
```

## 4. 日志控制（默认关闭）

库默认关闭 `league_tools` 命名空间日志输出。

```python
from league_tools import disable_logging, enable_logging, is_logging_enabled

print(is_logging_enabled())  # False
enable_logging()
print(is_logging_enabled())  # True
disable_logging()
```

## 5. 进阶文档

- [格式总览](formats_overview.md)
- [WAD 解析](formats_wad.md)
- [BIN 解析](formats_bin.md)
- [BNK 解析](formats_bnk.md)
- [WPK 解析](formats_wpk.md)
- [音频映射机制](audio_mapping.md)
- [音频 Bank 事件解释（开发）](audio_bank_parsing.md)
- [开发测试说明](development_testing.md)
- [发布维护流程](release_workflow.md)
