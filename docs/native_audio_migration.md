# 从 league-tools 1.x 迁移到 2.0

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

佐伊皮肤 1 的动作 1010273614 指向 Bank 2741854553 中的 615736971。显式加入基础 VO 库后，候选从 18 增至 30。两个库都声明此事件，查询时须传入原始 Bank 名。sources 列出参与解析的库，edge_banks 与 edges 逐项对应，未确认的目标库为 None。目标库有多个同身份来源时，status 为 ambiguous，ambiguous_banks 保留动作 ID 和可选库名。非播放动作仍不产生可交付的 media_ids。

Wwise 125 的 Map12 Crepe 音频库现在可列出全部 153 项。打开这种错位库会扫描一次 DATA。`has_data` 为真时仍应查看 `BNK.recovery_issues`。其中 141 项可以按记录读取，另外 12 项调用 `read_wem` 时抛出 `BNKFormatError`。有恢复问题时 `extract_files()` 在批量填充前失败。逐条处理示例、事件布局与恢复限制见 [BNK](formats_bnk.md)。

混合动作默认仍返回完整诊断和空的 `media_ids`。需要单独查询播放分支时，再调用 `graph.resolve_event(event_id, bank=path, play_only=True)`。Wwise 134 和 145 的 `0x2103` PlayEvent 在本库内沿 `event` 边继续查找，嵌套 Play 仍按显式 Bank 身份求值。缺失动作、循环、缺失事件和未验证版本的 PlayEvent 都保留未决。此时 `complete` 只适用于播放分支，不能推断完整事件的触发或控制行为。不要直接把 `referenced_ids` 当播放列表。

## 兼容边界

保留 NativeHIRC.from_bnk、旧缓存参数（无磁盘缓存）、AudioEventMapper 批量简表及既有 WAD 写回。WwiserHIRC、WwiserManager、XML 和缓存模块已移出发行包，没有 wwiser extra。需要原始字段对照时按[开发工具说明](../tools/wwiser/README.md)执行。
