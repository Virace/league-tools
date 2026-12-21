# WAD 文件格式解析

## 概述

WAD 文件是英雄联盟使用的资源存档格式，类似 ZIP 压缩包，用于打包游戏资源（模型、贴图、音频、配置等）。库提供两个方向的能力：

- **读取**：兼容 v1 / v2 / v3（含 v3.4）的解析与提取（`WAD`）。
- **写入**：从零打包（`WADBuilder`）与打开已有 WAD 替换条目（`WAD.rebuild`），输出固定为 **v3.4**。

### 本地文件的生命周期

传入路径时，Rust 为每个 WAD 持有一个只读文件句柄、一份 16 KiB 读取缓冲区和目录。条目窗口共用父文件，拥有各自的逻辑游标。顺序小读取可命中缓冲区，随机跳转可能放弃尚未使用的预读字节。关闭 WAD 释放句柄和读取缓冲区，并使已打开的窗口失效。已取得的 Python 目录对象仍可占用内存。

本地 `WAD(path)` 提供两个只读属性。借用区间源或普通流返回 `None`，关闭后访问抛出 `ValueError`，原位重建后对应新句柄。

- `file_identity` 每次从已打开的文件取得 `FileIdentity(dev, ino, size, mtime_ns)`，与当前 Python 的 `os.fstat` 对齐，不再查路径。Windows 用句柄副本临时创建 CRT 描述符，失败时传播异常。不同 Python 版本的设备号宽度可能不同。身份只反映查询时刻，不能保证文件内容未被原位改写。
- `requested_bytes` 从本次打开开始累计传给原生读取器的请求长度，含目录、重复读取、嵌套 WPK 和实际发起的失败请求，达到 u64 上限后饱和。按存储区间计，排除缓冲预读，不代表磁盘流量或解压后的长度。

同一 WAD 对共享文件游标的访问会串行执行。解析本地未压缩 WPK 的目录时，Rust 一次持有该 WAD 的读取锁并释放 Python GIL。其他线程可以处理别的文件，同一 WAD 上的读取、关闭或原位重建须等待这次解析结束。

Windows 下，路径输入沿用 Python `open` 的共享方式。文件打开期间允许其他读写句柄，常规重命名和替换会受阻。客户端更新前应关闭 WAD，更新后重新打开并查找条目。文件缓冲无法隔离其他进程的原地写入，使用期间应保持源文件稳定。需要自定义共享模式或缓冲区时，可以传入已打开的可定位二进制流。

## 文件结构

### 基本布局

```
WAD 文件
├── 文件头（含标识 RW、版本号、条目数量；v2/v3 另有签名与校验和字段）
├── 条目表 TOC（按 path_hash 升序，客户端依赖二分查找）
│   ├── 条目1（路径哈希、偏移、大小、类型、校验和等）
│   └── ...
└── 数据区
    ├── 条目数据（按类型可能压缩；重复内容可被多个条目共享）
    └── ...
```

### 头部版本差异

| 版本 | 头部内容 | 头部大小 | 条目大小 |
|------|----------|----------|----------|
| v1 | `RW` + 版本 + 条目表偏移(u16) + 条目大小(u16) + 数量(u32) | 12 | 24 |
| v2 | `RW` + 版本 + 变长 ECDSA 签名(84 字节区) + 校验和(u64) + 条目表偏移/大小 + 数量(u32) | 104 | 32 |
| v3.x | `RW` + 版本 + ECDSA 签名(256) + 校验和(u64) + 数量(u32) | 272 | 32 |

3.0 开发包在英文 16.22 和国服 16.24 客户端的 1,252 个 WAD 上核对了 Python 与 Web 目录，共 2,002,214 条。实物包括 1,249 个 v3.4、两份 v3.1 插件和一份空 v3.0。两份 v3.1 中的 7 个压缩条目逐条核对了原件及转写为 v3.4 后的内容。v1、v2、非空 v3.0、v3.2–3.3、gzip、重定向和大于 4 GiB 的输入还缺对应的实物验证。

### 条目布局

v1（24 字节）：`path_hash(u64) + offset(u32) + compressed_size(u32) + size(u32) + type(u32)`

v3.0–3.3（32 字节）：

```
path_hash(u64) + offset(u32) + compressed_size(u32) + size(u32)
+ type字节(低4位类型/高4位子块数) + duplicate(u8) + subchunk_index(u16) + checksum(u64)
```

v3.4（32 字节，当前游戏使用）：

```
path_hash(u64) + offset(u32) + compressed_size(u32) + size(u32)
+ type字节(低4位类型/高4位子块数) + subchunk_index(24位混合端序) + checksum(u64)
```

v3.4 与 v3.0–3.3 的关键差异：**没有 duplicate 标志字节**，该字节并入了 24 位 subchunk_index（磁盘字节序 `[hi][lo][mi]`）；重复内容仅表现为多个条目共享同一 offset。

## 数据结构

### WADSection（文件条目）

```python
@dataclass
class WADSection:
    path_hash: int  # 路径哈希（xxh64）
    offset: int  # 数据在文件中的偏移
    compressed_size: int  # 存储大小
    size: int  # 解压后大小
    type: int  # 存储类型（低4位）
    duplicate: bool = False  # 重复条目标志（v3.4 无此字段，恒为 False）
    first_subchunk_index: Optional[int] = None  # 子块起始索引
    sha256: Optional[int] = None  # 条目校验和（见下文哈希说明）

    # __post_init__ 派生
    subchunk_count: int  # 子块数量（type 字节高4位）
    path: Optional[str]  # 外部哈希表解析出的明文路径
```

### 存储类型

| 值 | 含义 | 说明 |
|----|------|------|
| 0 | 无压缩 | 原样存储 |
| 1 | gzip | 旧版使用，现已淘汰 |
| 2 | 文件重定向 | 数据区存目标路径字符串，提取时返回 `None` |
| 3 | zstd | 当前主流压缩方式 |
| 4 | 子块 zstd | 独立 .subchunktoc 自 first_subchunk_index 起连续取 subchunk_count 条，每条小端 <IIQ> 为存储长度、逻辑长度、存储字节 xxh3_64。等长为原始块。 |

从客户端 DATA/FINAL 路径打开时自动定位块表。复制、重命名或内存输入时可先设置 `wad.subchunk_toc = wad.read_entry(wad.get_entry("data/final/champions/aatrox.wad.subchunktoc"))`（按实际资源路径调整）。

## 哈希说明

WAD 涉及两种不同用途的哈希，不要混淆：

- **路径哈希**（条目标识）：小写路径的 `xxh64`，**所有版本一致**。即 `WAD.get_hash(path)`。
- **条目校验和**（`WADSection.sha256` 字段）：条目**存储字节**的 `xxh3_64`。字段名 `sha256` 为历史命名，实际不是 SHA-256。

WAD 内部只保存路径哈希，不保存明文路径；按目录还原真实路径依赖外部哈希表（如 CommunityDragon 的 hashes 文件）。

## 使用方法

### 区间源与条目窗口

只持有部分文件时，调用 `WAD.from_source(source, name=logical_name)`。也可以直接传入已解压的 `subchunktoc=table`。源对象由调用方管理，关闭 WAD 会使其窗口失效，仍可复用源对象。使用路径或二进制流直接构造 WAD 时，WAD 会接管输入流。

```python
from league_tools import WAD, WPK


class Source:
    def __init__(self, size, version, read):
        self.size = size
        self.version = version
        self.read_at = read


source = Source(wad_length, manifest_id, read_exact_range)
with WAD.from_source(source, name="DATA/FINAL/Champions/Yasuo.en_US.wad.client") as wad:
    entry = wad.get_entry(wpk_path)
    with WPK(wad.open_entry(entry)) as pack:
        selected = pack.read_wem(media_id)
```

- `size` 是逻辑文件字节数。同步 `read_at(offset, length)` 返回从 offset 起的 length 个字节，缺块、短读、版本变化或越界都应报告。长度与偏移可使用 64 位无符号整数。Rust 决定目录、块表和目标读取区间，宿主负责取回数据。
- 仅在 `read_at` 无共享游标、允许多线程同时调用且长度和版本检查也线程安全时，在源上声明 `concurrent_reads = True`。打开时读取该标记。不同条目可同时请求，普通流和未声明的源仍串行。同一条目窗口的游标不可并发使用。关闭不取消已经发出的回调，成功返回的字节须再次通过打开状态、条目归属和版本检查。调用方应等待在途请求退出后再释放底层源。显式加载整张块表和重建仍使用独占锁。
- 同一个源需要固定版本。有 `version` 属性时，窗口在读前、读后及使用缓存时检查标识和长度。无版本标识时调用方保证内容稳定。远端适配器负责将 WAD 区间映射到清单中的块，校验网络响应和原始块，管理缓存。
- 类型 0 的 WPK 只需目录和所选位置。指定逻辑文件名可定位类型 4 的块表。WAD 子块及远端传输块的边界各自独立。全量导出和重建需要读取完整内容。
- 使用 `wad.find_entries(key)` 保留同路径哈希的所有记录。要求唯一目标时才用 `get_entry`。Web 用法见[异步区间源](../web/README.md#异步区间源)。

### 直接读取清单中的 WAD

两个 3.0 包可独立安装。需要读取 RMAN 中的 WAD 时，应用打开固定版本的 `riotmanifest.Manifest`，把 `manifest.open(name)` 返回的区间源借给 `WAD.from_source`。该源提供逻辑文件名、`size`、`read_at` 和可检查有效性的 `version`。

```python
from league_tools import WAD, WPK

name = "DATA/FINAL/Champions/Yasuo.en_US.wad.client"
path = "assets/sounds/wwise2016/vo/en_us/characters/yasuo/skins/base/yasuo_base_vo_audio.wpk"
with manifest.open(name) as source, WAD.from_source(source) as wad:
    with WPK(wad.open_entry(wad.get_entry(path))) as pack:
        selected = pack.read_wem(133696230)
```

路径和 ID 取自清单 `71598DE0893FA296`。读取时保持外层清单和流打开。仅在调用方提供的源需要时才访问网络，清单下载量、Bundle 压缩正文和 WAD 逻辑读取量应分别统计。

配套的 RiotManifest 3.0 开发版可用 `pair.game.open()` 打开已配对的清单。文件源的 `version` 会检查当前窗口、父源和清单。任一上层关闭后，再查活动目录、导出新快照或读取已解压窗口都会抛出原来的 `ManifestError`，即使内容已缓存。换版时重新打开文件。由应用保留清单 ID 和文件名。

### 比较只读目录

用本地旧包和清单中的新包作比较。下例只需要两份目录，可以在关闭 WAD 和文件源后运行比较。

```python
from league_tools import WAD

with WAD(old_path) as wad:
    old = wad.snapshot()
with manifest.open(wad_name) as source, WAD.from_source(source) as wad:
    new = wad.snapshot()

report = old.diff(new, paths=["data/characters/yasuo/skins/skin0.bin"])
for group in report.entries:
    print(group.path_hash, group.status, group.old_sections, group.new_sections)
print(report.missing_paths)
```

- `WADSnapshot` 从原始目录导出，保留 `version`、`file_count`、`header_size`。更改活动的 `wad.files` 列表或其中的 Python 对象不会改写快照。每次访问 `snapshot.files` 都按原序展开不可变记录。只查一个路径或整数哈希时用 `snapshot.find_entries(key)`。快照记录带原始序号 `ordinal` 和位置，不能交给活动 WAD 读取。
- 省略 `paths` 或传 `None` 时比较全部记录。空序列或空迭代器返回空结果，字符串按单个路径处理。结果按路径哈希升序分组，`status` 为 `added`、`removed`、`changed` 或 `unchanged`。两侧签名各自保留原序，判断相等时忽略顺序，保留每种签名的出现次数。指定路径在两侧均缺失时，列入 `missing_paths`。哈希命中不能消除同名或碰撞歧义。
- `record.signature` 包含路径哈希、逻辑长度、存储长度、类型、子块数、重复标志和目录里的 `checksum` 原值。仅移动存储位置或首个子块索引不算变化。重新压缩可能改变签名，旧格式可能缺少校验和，零值也不提供校验证据。判断逻辑内容是否一致，需要读取并比较相应条目。

浏览器端使用 [Web 目录快照与比较](../web/README.md#目录快照与比较)。

### 解析与遍历

```python
from league_tools import WAD

wad = WAD("archive.wad.client")

print(f"版本: {wad.version}")  # 如 [3, 4]
print(f"条目数量: {wad.file_count}")
print(f"头部大小: {wad.header_size}")

for section in wad.files:
    print(
        f"{section.path_hash:016x} 类型={section.type} "
        f"大小={section.size}(存储 {section.compressed_size}) "
        f"子块={section.subchunk_count}"
    )
```

### 按路径提取

```python
paths = [
    "assets/characters/ahri/skins/base/audio/ahri_base_vo_events.bnk",
    "plugins/rcp-be-lol-game-data/global/default/v1/champion-choose-vo/1.ogg",
]

# 落盘
wad.extract(paths, out_dir="extracted/")

# 或直接取字节（不落盘）
datas = wad.extract(paths, raw=True)  # 未命中的路径对应 None
```

同一个 `WAD` 可用于多个线程的只读提取：条目的 `seek/read` 使用每个对象独立的锁，
解压和输出不持有读取锁。`WAD.thread_safe_reads` 为 `True` 时声明此能力，旧版本未提供该属性。
多个线程写同一输出路径仍由调用方协调。
路径哈希索引按对象复用。只读使用目录和条目。不同条目有独立游标，同一游标串行使用。
按目录序号和对象身份检查归属，传入其他包、复制构造或上一版目录的条目会抛出 `ValueError`。
关闭、原位重建或原位替换失败后重新打开时，旧窗口也失效。另存到不同文件保留当前目录。

`open_entry` 对类型 0 只读请求范围，类型 1、3 一次解压，类型 4 先验证块表范围和长度合计，
再按实际访问的块核对存储校验和与解压长度。每个窗口最多复用两个解压块，首次访问可能另读一次块表。
局部读取成功只证明所读块通过校验。需要检查整条内容时用 `read_entry`。

### 按条目提取

```python
for section in wad.files:
    if section.size > 1024 * 1024:
        wad.extract_by_section(section, f"large/{section.path_hash:016x}.dat")
```

### 按哈希表提取

`extract_hash` 的键是**路径哈希的十进制字符串**，值是输出相对路径：

```python
hashtable = {
    "4364587749292437910": "assets/sounds/music/champion_select.ogg",
}
extracted = wad.extract_hash(hashtable, out_dir="extracted_by_hash/")
```

### 路径哈希计算

```python
path = "assets/characters/ahri/skins/base/audio/events.bnk"
path_hash = WAD.get_hash(path)  # 小写路径的 xxh64，所有版本一致

section = next((f for f in wad.files if f.path_hash == path_hash), None)
```

### 打包（WADBuilder）

从零创建 WAD，输出固定 v3.4：

```python
from league_tools import WADBuilder

builder = WADBuilder()
builder.add("plugins/demo/config.json", b'{"enabled": true}')
builder.add("assets/sounds/demo.bnk", "local/demo.bnk")  # 也接受本地文件路径
builder.add_by_hash(0x1234567890ABCDEF, b"...")  # 明文路径未知时按哈希添加

builder.save("demo.wad.client")  # 写文件（临时文件 + 原子替换）
data = builder.to_bytes()  # 或直接取完整字节
```

写入行为：

- TOC 按 path_hash 升序；同一路径/哈希重复添加时后写覆盖。
- 压缩策略默认按扩展名：`.bnk`/`.wpk` 原样存储（type 0，Wwise 容器已压缩），其余 zstd（type 3）；`add(..., compression='raw'/'zstd')` 可显式指定。不生成 type 1/2/4。
- 相同存储内容只写一份数据，多个条目共享 offset。
- 头部 ECDSA 签名与校验和全零（客户端不校验，已在真实 LCU 环境验证）。

### 替换（WAD.rebuild）

打开已有 WAD，替换其中的条目后全量重写：

```python
wad = WAD("archive.wad.client")

wad.rebuild(
    {
        "plugins/demo/config.json": b'{"enabled": false}',  # 按路径
        0x9876543210FEDCBA: "local/new_file.bin",  # 或按哈希，值也可为本地文件路径
    },
    output="archive.modified.wad.client",  # 省略则覆盖源文件（对象自动重新打开）
    strict=True,  # 替换目标不存在时抛 KeyError；False 则跳过并告警
)
```

替换行为：

- 未替换条目按存储字节原样搬运（不解压重压），type/subchunk/校验和保留，仅重算 offset；共享数据的条目在新文件中继续共享。
- 替换条目沿用**原条目的存储方式**（原条目未压缩则原样存储，其余按扩展名策略压缩），重算大小与校验和，subchunk 字段清零。
- 输出版本恒为 v3.4（输入可为任意可读版本）。
- `rebuild` 拒绝重复哈希目标，也拒绝路径与整数键指向同一替换目标。`strict=False` 只允许跳过未命中项。
- `save` 和 `rebuild` 使用同目录独占临时文件，成功关闭后才原子替换。不会占用既有的 `<目标>.tmp`。
  原位替换前会释放源句柄。替换失败时重新打开原包并向调用者抛错，重新打开也失败时对象保持关闭。

注意：游戏客户端更新/修复会按清单校验并还原被修改的 WAD，这是客户端行为，与文件格式无关。

## 错误处理

```python
from league_tools import WAD, WADFormatError

try:
    with WAD("archive.wad.client") as wad:
        data = wad.read_entry(wad.get_entry(inner_path))
except WADFormatError as e:
    print(f"WAD 格式或校验失败: {e}")
except FileNotFoundError:
    print("文件不存在")
```

`WADFormatError` 继承 `league_tools.FormatError`（`ValueError` 子类），覆盖目录解析、条目范围、存储校验和解压错误。原有的 `MalformedSubchunkError` 是其子类。路径缺失抛出 `KeyError`，歧义、条目归属不符或 WAD 已关闭抛出 `ValueError`。源回调抛出的异常保留原类型和上下文，区间短读或版本改变会报告 `OSError`。旧的 `extract_by_section` 遇到重定向或 WAD 解码失败仍返回 `None`，需要错误细节时用 `read_entry`。

`rebuild` 相关异常：

- `KeyError`：`strict=True` 且替换目标不存在。
- `ValueError`：WAD 从 bytes/流打开且未指定 `output`。

## 总结

1. **读取** 兼容 v1/v2/v3（含 v3.4），支持无压缩、gzip、zstd、子块 zstd 与重定向条目。
2. **写入** 固定 v3.4：`WADBuilder` 从零打包，`WAD.rebuild` 替换已有条目，均保证 TOC 有序、数据去重、原子落盘。
3. **哈希**：路径哈希为小写路径 `xxh64`（全版本一致）；条目校验和为存储字节 `xxh3_64`（字段名 `sha256` 系历史命名）。
4. 明文路径还原依赖外部哈希表，WAD 本体只存哈希。
