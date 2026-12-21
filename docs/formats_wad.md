# WAD 文件格式解析

## 概述

WAD 文件是英雄联盟使用的资源存档格式，类似 ZIP 压缩包，用于打包游戏资源（模型、贴图、音频、配置等）。库提供两个方向的能力：

- **读取**：兼容 v1 / v2 / v3（含 v3.4）的解析与提取（`WAD`）。
- **写入**：从零打包（`WADBuilder`）与打开已有 WAD 替换条目（`WAD.rebuild`），输出固定为 **v3.4**。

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
    path_hash: int              # 路径哈希（xxh64）
    offset: int                 # 数据在文件中的偏移
    compressed_size: int        # 存储大小
    size: int                   # 解压后大小
    type: int                   # 存储类型（低4位）
    duplicate: bool = False     # 重复条目标志（v3.4 无此字段，恒为 False）
    first_subchunk_index: Optional[int] = None  # 子块起始索引
    sha256: Optional[int] = None                # 条目校验和（见下文哈希说明）

    # __post_init__ 派生
    subchunk_count: int         # 子块数量（type 字节高4位）
    path: Optional[str]         # 外部哈希表解析出的明文路径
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
- 同一个源需要固定版本。有 `version` 属性时，窗口在读前、读后及使用缓存时检查标识和长度。无版本标识时调用方保证内容稳定。远端适配器负责将 WAD 区间映射到清单中的块，校验网络响应和原始块，管理缓存。
- 类型 0 的 WPK 只需目录和所选位置。指定逻辑文件名可定位类型 4 的块表。WAD 子块及远端传输块的边界各自独立。全量导出和重建需要读取完整内容。
- 使用 `wad.find_entries(key)` 保留同路径哈希的所有记录。要求唯一目标时才用 `get_entry`。Web 用法见[异步区间源](../web/README.md#异步区间源)。

### 直接读取清单中的 WAD

已用本地开发版 `riotmanifest` 的公开 `Manifest.open` 接口验证。它返回的流带有逻辑文件名、`size` 和 `read_at`，可直接借给 `WAD.from_source`。只需要清单读取器，不依赖它的 WAD 提取扩展。下面的 `manifest` 由应用打开并固定版本。

```python
from league_tools import WAD, WPK

name = "DATA/FINAL/Champions/Yasuo.en_US.wad.client"
path = "assets/sounds/wwise2016/vo/en_us/characters/yasuo/skins/base/yasuo_base_vo_audio.wpk"
with manifest.open(name) as source, WAD.from_source(source) as wad:
    with WPK(wad.open_entry(wad.get_entry(path))) as pack:
        selected = pack.read_wem(133696230)
```

路径和 ID 取自清单 `71598DE0893FA296`。读取时保持外层清单和流打开。仅在调用方提供的源需要时才访问网络，清单下载量、Bundle 压缩正文和 WAD 逻辑读取量应分别统计。

### 解析与遍历

```python
from league_tools import WAD

wad = WAD('archive.wad.client')

print(f"版本: {wad.version}")        # 如 [3, 4]
print(f"条目数量: {wad.file_count}")
print(f"头部大小: {wad.header_size}")

for section in wad.files:
    print(f"{section.path_hash:016x} 类型={section.type} "
          f"大小={section.size}(存储 {section.compressed_size}) "
          f"子块={section.subchunk_count}")
```

### 按路径提取

```python
paths = [
    'assets/characters/ahri/skins/base/audio/ahri_base_vo_events.bnk',
    'plugins/rcp-be-lol-game-data/global/default/v1/champion-choose-vo/1.ogg',
]

# 落盘
wad.extract(paths, out_dir='extracted/')

# 或直接取字节（不落盘）
datas = wad.extract(paths, raw=True)   # 未命中的路径对应 None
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
        wad.extract_by_section(section, f'large/{section.path_hash:016x}.dat')
```

### 按哈希表提取

`extract_hash` 的键是**路径哈希的十进制字符串**，值是输出相对路径：

```python
hashtable = {
    '4364587749292437910': 'assets/sounds/music/champion_select.ogg',
}
extracted = wad.extract_hash(hashtable, out_dir='extracted_by_hash/')
```

### 路径哈希计算

```python
path = 'assets/characters/ahri/skins/base/audio/events.bnk'
path_hash = WAD.get_hash(path)   # 小写路径的 xxh64，所有版本一致

section = next((f for f in wad.files if f.path_hash == path_hash), None)
```

### 打包（WADBuilder）

从零创建 WAD，输出固定 v3.4：

```python
from league_tools import WADBuilder

builder = WADBuilder()
builder.add('plugins/demo/config.json', b'{"enabled": true}')
builder.add('assets/sounds/demo.bnk', 'local/demo.bnk')   # 也接受本地文件路径
builder.add_by_hash(0x1234567890ABCDEF, b'...')           # 明文路径未知时按哈希添加

builder.save('demo.wad.client')     # 写文件（临时文件 + 原子替换）
data = builder.to_bytes()           # 或直接取完整字节
```

写入行为：

- TOC 按 path_hash 升序；同一路径/哈希重复添加时后写覆盖。
- 压缩策略默认按扩展名：`.bnk`/`.wpk` 原样存储（type 0，Wwise 容器已压缩），其余 zstd（type 3）；`add(..., compression='raw'/'zstd')` 可显式指定。不生成 type 1/2/4。
- 相同存储内容只写一份数据，多个条目共享 offset。
- 头部 ECDSA 签名与校验和全零（客户端不校验，已在真实 LCU 环境验证）。

### 替换（WAD.rebuild）

打开已有 WAD，替换其中的条目后全量重写：

```python
wad = WAD('archive.wad.client')

wad.rebuild(
    {
        'plugins/demo/config.json': b'{"enabled": false}',  # 按路径
        0x9876543210FEDCBA: 'local/new_file.bin',           # 或按哈希，值也可为本地文件路径
    },
    output='archive.modified.wad.client',   # 省略则覆盖源文件（对象自动重新打开）
    strict=True,                            # 替换目标不存在时抛 KeyError；False 则跳过并告警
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
import struct

from league_tools import WAD
from league_tools.formats.wad.parser import MalformedSubchunkError

try:
    wad = WAD('archive.wad.client')
except ValueError as e:
    print(f'文件头或版本不支持: {e}')     # 非 RW 标识、主版本 > 3
except FileNotFoundError:
    print('文件不存在')

for section in wad.files:
    data = wad.extract_by_section(section, '', raw=True)
    # 解压失败、type 2 重定向均返回 None；子块损坏在内部以 MalformedSubchunkError 捕获
```

`rebuild` 相关异常：

- `KeyError`：`strict=True` 且替换目标不存在。
- `ValueError`：WAD 从 bytes/流打开且未指定 `output`。

## 总结

1. **读取** 兼容 v1/v2/v3（含 v3.4），支持无压缩、gzip、zstd、子块 zstd 与重定向条目。
2. **写入** 固定 v3.4：`WADBuilder` 从零打包，`WAD.rebuild` 替换已有条目，均保证 TOC 有序、数据去重、原子落盘。
3. **哈希**：路径哈希为小写路径 `xxh64`（全版本一致）；条目校验和为存储字节 `xxh3_64`（字段名 `sha256` 系历史命名）。
4. 明文路径还原依赖外部哈希表，WAD 本体只存哈希。
