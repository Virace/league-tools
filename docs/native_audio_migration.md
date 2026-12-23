# 事件与媒体接口迁移

## Python 3.0.1 发布说明

修复 Wwise Silence 被当成音频文件的问题。仅有静音的事件仍能查到，状态为 `empty`。同一事件含其他声音时照常返回可播放文件。读取 Sound 原始对象时可用 `is_silence` 区分静音源。

## Python 3.0.0 发布说明

- Python 统一使用 Rust 原生扩展，移除纯 Python 后端及切换入口。安装包不再依赖 Python 的 xxhash 和 zstd。
- [WAD](formats_wad.md) 支持按区间读取和独立目录快照。比较时省略 `paths` 或传 `None` 选择全部，空列表不选任何路径，字符串表示单个路径。线程安全的区间源可声明 `concurrent_reads = True`。本地路径提供 `file_identity` 和 `requested_bytes`。
- `resolve_playback` 区分播放分支和控制动作。`EventResult.missing_banks` 和 `media_sources` 按边保留缺失引用与媒体声明，便于核对同号来源。
- 用 `league_tools.FormatError` 捕获格式错误。读取回调的异常原样传播，包括 HIRC 解析期间的来源错误。

## 从 2.3.0 迁移到 3.0

3.0 的 Python 包加载 Rust 扩展，Web 使用同一解析和求解核心。旧项目如依赖纯 Python、后端开关或直接编辑已解析的图，请在适配前固定 `league-tools==2.3.0`。

| 2.x 用法 | 3.0 处理 |
| --- | --- |
| `set_backend`、`get_backend`、`is_rust_available`、`RustBackendError`、`LEAGUE_TOOLS_BACKEND` | 删除选择、探测和回退逻辑。原生模块无法加载时检查安装平台及导入路径。使用[平台 wheel 或源码构建](development_testing.md#构建与验证原生包)。 |
| `league-tools[zstd]`，或借用库的 xxhash、zstd 依赖 | 解压和哈希已在原生扩展内。应用自身直接导入的包需要自行声明。 |
| 修改 `graph.banks[name].sounds`、动作字典或子节点列表后重新求解 | 已解析的图由 Rust 持有。Python 数据类按需投影，改动只影响视图。请从新字节重建图，或用 `add_bank` 追加不同名字的来源。 |
| 反复读取完整 WAD 或自行拼接临时文件 | `WAD.from_source` 接收固定版本的区间源。`RangeSource`、`EntryWindow` 已可从包顶层导入。 |
| 应用分别解释控制动作、嵌套事件和配套库 | 保留 `resolve_event` 兼容现有查询。新入口 `resolve_playback` 一次返回详细结果及播放证据。 |

`BIN.data` 仍可编辑。将 `BIN` 交给 `AudioEventMapper` 时，访问过的视图会使用当前的事件名和哈希。`EventResult` 和 `PlaybackResult` 是可用 `dataclasses.asdict` 序列化的数据类。源流由谁关闭见[格式说明](formats_overview.md)。

### 从事件到可播放候选

```python
from league_tools import NativeHIRC

graph = NativeHIRC.from_stream(sfx, name="sfx")
graph.add_bank(NativeHIRC.from_stream(vo, name="vo").banks["vo"])
result = graph.resolve_playback(event_id, bank="sfx")
if result.control_only:
    print("只有控制动作")
elif result.play.status == "complete":
    print(result.play.media_ids)
else:
    print(result.play.status, result.play.missing_ids, result.unresolved_events)
```

- `resolution` 与对同一组 Bank 调用 `resolve_event` 一致。`play` 在混合动作和嵌套 PlayEvent 时单独追踪播放分支，其余情况复用 `resolution`。部分命中、空分支、未知动作与来源歧义都保留。
- `control_only` 要求同库动作链可解释且没有播放动作。`nested_events` 列出已跟随的事件 ID，`unresolved_events` 记录没有展开或找不到的事件。循环和未知类型另查 `play.unsupported_ids`。
- `bank` 指定声明来源，图中其他库仍可作为显式 Play 的目标。若业务需要保留单库原始诊断，请先在单库上查询，再向图中添加已确认的来源。跨库解析后，引用、边和缺失 ID 可能改变。
- 已核对物理目录后，可传 `missing_media=[...]` 复查缺少位置的媒体。`companions` 以 `(库名, 媒体 ID 元组)` 返回旁证。仅在两个完整事件的所有边与动作类型顺序一致、且对应媒体边属于候选库时返回。调用方需先将图限定在同一资源声明范围，仍须在匹配的媒体目录里选择具体记录。对应 Web 入口为 `graph.resolvePlayback`。

## 从 1.x 迁移到 2.0

2.0.0 使用 `NativeHIRC` 直接解析事件。依赖 `WwiserHIRC` 或 `WwiserManager` 的项目在完成迁移前请将依赖限定为 `league-tools<2`。下表以 Lol Audio Unpack 的调用为例，说明如何按需读取媒体并追踪事件来源。

## 接口替换顺序

| 主仓位置 | 使用本库公开接口 | 主仓继续负责 |
|---|---|---|
| resources.Archive | `wad.find_entries(path_or_hash)` 保留重复记录，`wad.open_entry(entry)` 返回有界流 | 跨包来源唯一性、请求生命期、读量计数 |
| query 的皮肤声明 | `BIN(stream).data`，保留分类、bank_path、事件原文和 event.hash | 选择英雄、语言、皮肤和声明，拒绝歧义 |
| resources.candidates | `NativeHIRC.from_stream(stream, name=path)` 加 `graph.resolve_event(event.hash, bank=path)` | 保留动作和问题，按状态决定是否允许交付 |
| SectionReader、DataRange、BankIndex | `BNK(stream)`、`files`、`has_data`、`find_media(id)`、`read_wem(record)` | 选择已确认唯一的一条，持有容器至读取完成 |
| WPK 目录 | 同样使用 files、find_media 和 read_wem，默认严格检查目录 | 文件名匹配规则、跨容器冲突和缺来源 |
| 音频交付 | 获得独立 bytes | 调用解码库并决定输出，不将设备和解码配置传入格式层 |

## 典型调用

以下函数的条目由主仓在各自的 WAD 内唯一定位。媒体来源可能跨包，需先汇总全部匹配再选。只列媒体时无需构建事件图。

~~~python
from contextlib import ExitStack
from league_tools import BNK, WPK, NativeHIRC


def candidates(wad, entry, path, event):
    with wad.open_entry(entry) as stream:
        graph = NativeHIRC.from_stream(stream, name=path)
    result = graph.resolve_event(event.hash, bank=path)
    return result, [a.action_type for a in result.actions]


def selected_bytes(sources, media_id):
    with ExitStack() as stack:
        matches = []
        for wad, entry, path in sources:
            kind = WPK if path.lower().endswith(".wpk") else BNK
            archive = stack.enter_context(kind(wad.open_entry(entry)))
            if kind is WPK and len(archive.files) != archive.file_count:
                raise ValueError(f"WPK 目录不完整 {path}")
            if kind is BNK and archive.files and not archive.has_data:
                raise ValueError(f"缺少 DATA {path}")
            for item in archive.find_media(media_id):
                if kind is WPK and item.filename.lower() != f"{media_id}.wem":
                    continue
                matches.append((archive, item))
        if len(matches) != 1:
            raise ValueError(f"媒体 {media_id} 有 {len(matches)} 个位置")
        archive, item = matches[0]
        return archive.read_wem(item)
~~~

实际查询中可把已打开的容器放入同一请求的 ExitStack，直接保存记录和读取回调，避免选中时重开。WAD、BNK、WPK 接管输入流，子流关闭不会关闭父归档。BIN 会消费其输入。from_stream 借用可定位的完整 BNK，重置到开头，返回后不再使用它，不承诺恢复当前位置。不同 WAD 条目游标可独立读取，同一媒体目录串行读取。按记录读取不写入 data，已有 extract_files() 仍会填充全量数据。DIDX 偏移仅相对于 DATA。

## 单事件结果

- `complete` 表示播放引用完整且有媒体。仍需检查实际媒体位置。结果为可能的引用集合，不模拟实时条件。
- `partial` 表示有候选但存在缺失、未知或空分支。展示已知结果和问题，不能当作完整查询。建议来源或事件路径未决时阻止自动交付。
- `missing_event`、`missing_target`、`empty` 分别表示指定来源无该事件、引用无法解析、事件或容器没有有效媒体。`ambiguous` 时从 sources 选择声明所在的 Bank 重新查询。
- `unsupported` 包括非纯 Play 动作和不支持的目标。混合动作不会交付 media_ids。库保留 actions 的原始顺序，按 `action_type >> 8 == 4` 判断播放动作。未知 Bank 版本、截断和越界属于读取错误，向调用者报告。
- `media_ids` 为可展示的播放候选。`referenced_ids` 是兼容简表的动作目标引用集合，可能含停止等动作。`structural_ids` 记录仅从子对象归属可达的额外媒体。edges 保留来源 ID、关系和目标 ID。missing_ids、empty_ids、unsupported_ids 分别记录三类诊断。按 Bank 分开解析，避免同一整数 ID 跨来源覆盖。
- 例子为萨勒芬妮皮肤 1 的事件 2881943060 和 2266925585。播放列表各有 21 条候选，结构额外包含 505893510、886699463，可经媒体浏览定位。单独加载佐伊皮肤 1 SFX 时，146588662 返回 18 条候选，另报告缺失目标 615736971。厄加特 2390703845 指向空容器 791072726。

## 完整性与生命周期

BIN 和 WPK 默认严格。旧代码若依靠无效输入返回空列表，改为捕获 BINFormatError 或 WPKError，或仅在诊断流程中显式传 strict=False 和 source=资源路径。容错返回的 complete 为假时，按 diagnostics 的 source、offset、reason 查错。offset 是当前逻辑文件的字节位置。合法空结果的 complete 为真。示例见 [BIN](formats_bin.md) 与 [WPK](formats_wpk.md)。

WAD 条目只属于一次打开的目录。关闭、原位重建或原位替换失败后重新打开时，请丢弃旧窗口并重新选择条目。类型 4 的局部读取只校验访问的块。需要检查所有块时使用 read_entry。输出到不同文件不会更换源目录。写回规则见 [WAD](formats_wad.md)。

## 跨 Bank 播放引用

单库无法解析时，查看动作的 bank_id、bank_type 和 id_ext。调用方可将已确认属于同一资源范围的目标库显式加入图。只有 Play 声明指定的 Bank 身份唯一匹配才跨库。不会自行扫描磁盘、猜测语言或按对象 ID 搜索其他库。

~~~python
graph = NativeHIRC.from_stream(sfx_stream, name=sfx_path)
vo = NativeHIRC.from_stream(vo_stream, name=vo_path)
graph.add_bank(vo.banks[vo_path])
result = graph.resolve_event(146588662, bank=sfx_path)
for edge, owners in zip(result.edges, result.edge_banks):
    print(owners, edge)
~~~

`EventResult` 的两个只读属性按原始边顺序返回元组。每条记录的 `edge_index` 都可直接索引 `edges` 和 `edge_banks`，从 0 开始。

- `missing_banks` 返回 `MissingBankRef(edge_index, bank, action_id, target_id, bank_id, bank_type)`。`bank` 是动作来源，末两项是显式引用的目标身份。类型可为 `None`。库内缺对象仍查 `missing_ids`，多个匹配查 `ambiguous_banks`。
- `media_sources` 返回 `MediaSource(edge_index, bank, object_id, media_id)`，覆盖每条 media 边，含结构引用、同号多库及多对象。它说明哪个 Bank 中的对象声明了媒体。播放候选仍看 `play.media_ids`，WPK 或 DATA 中的物理位置由应用核对。
- Wwise Silence（`0x00650002`）产生静音，保留 Sound 原始 `source_id`。Python 对象可查 `is_silence`。简表、播放候选和预加载声明都不把该源编号当成媒体。仅播放静音时返回 `empty`，与正常声音混用时静音分支不产生缺口。

佐伊皮肤 1 的动作 1010273614 指向 Bank 2741854553 中的 615736971。显式加入基础 VO 库后，候选从 18 增至 30。两个库都声明此事件，查询时须传入原始 Bank 名。sources 列出参与解析的库，edge_banks 与 edges 逐项对应，未确认的目标库为 None。目标库有多个同身份来源时，status 为 ambiguous，ambiguous_banks 保留动作 ID 和可选库名。非播放动作仍不产生可交付的 media_ids。

Wwise 125 的 Map12 Crepe 音频库现在可列出全部 153 项。打开这种错位库会扫描一次 DATA。`has_data` 为真时仍应查看 `BNK.recovery_issues`。其中 141 项可以按记录读取，另外 12 项调用 `read_wem` 时抛出 `BNKFormatError`。有恢复问题时 `extract_files()` 在批量填充前失败。逐条处理示例、事件布局与恢复限制见 [BNK](formats_bnk.md)。

混合动作默认仍返回完整诊断和空的 `media_ids`。需要单独查询播放分支时，再调用 `graph.resolve_event(event_id, bank=path, play_only=True)`。Wwise 134 和 145 的 `0x2103` PlayEvent 在本库内沿 `event` 边继续查找，嵌套 Play 仍按显式 Bank 身份求值。缺失动作、循环、缺失事件和未验证版本的 PlayEvent 都保留未决。此时 `complete` 只适用于播放分支，不能推断完整事件的触发或控制行为。不要直接把 `referenced_ids` 当播放列表。

## 兼容边界

保留 NativeHIRC.from_bnk、旧缓存参数（无磁盘缓存）、AudioEventMapper 批量简表及既有 WAD 写回。WwiserHIRC、WwiserManager、XML 和缓存模块已移出发行包，没有 wwiser extra。需要原始字段对照时按[开发工具说明](../tools/wwiser/README.md)执行。
