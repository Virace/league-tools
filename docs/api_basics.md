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
    RustBackendError,
    get_backend,
    is_rust_available,
    set_backend,
    enable_logging,
    disable_logging,
    is_logging_enabled,
)
```

运行时 HIRC 统一使用 NativeHIRC。参阅[单事件和按需读取](native_audio_migration.md)及[预加载声明与 WEM 配对](audio_mapping.md#预加载声明与-wem-配对)。

### 选择加速后端

从 2.2.0 起，默认 `auto` 优先使用 Rust，扩展不可用或输入需要回退时使用 Python。`python` 跳过加速扩展。
如果批处理必须使用 Rust，在首次使用加速功能前选择 `rust`。以下示例让调用方明确获知失败原因。

```python
from league_tools import AudioEventMapper, RustBackendError, set_backend

try:
    set_backend("rust")
    result = AudioEventMapper.map_banks(["Play_Test"], {"sfx": "sfx_events.bnk"})
except RustBackendError as exc:
    raise SystemExit(f"无法用 Rust 完成映射：{exc}") from exc
```

也可在启动进程前设置 `LEAGUE_TOOLS_BACKEND`。设为 `rust` 时，缺少扩展会在导入包时就报错。
若要在应用内捕获加载错误，保留默认环境并在 `try` 中调用 `set_backend("rust")`。
API 可覆盖环境变量的初始值，首次使用加速功能后只能重复设置相同模式。切换模式请另开进程。

`get_backend()` 返回配置值。`auto` 下，同一批输入的不同操作可能使用不同实现。
`is_rust_available()` 会尝试导入扩展，即使在 `python` 模式下也可主动探测。它不锁定配置，也不保证具体输入能由 Rust 处理。
支持范围见[原生加速限制](development_testing.md#构建与验证原生加速包)。

## 2. 四种格式最小示例

```python
from pathlib import Path

from league_tools import BIN, BNK, WAD, WPK

# WPK: 提取 WEM 文件
wpk = WPK("path/to/audio.wpk")
wem_files = wpk.extract_files()

# BNK: 提取内嵌 WEM 文件
bnk = BNK("path/to/events.bnk")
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
