# BNK 音频目录与原生事件

[迁移说明与调用示例](native_audio_migration.md) · [开发对照](../tools/wwiser/README.md)

BNK 各区块包含四字节标识、小端 uint32 长度和对应正文。媒体和事件使用不同入口，均支持已有路径调用。主要验证 Wwise 145，保留 132、134 读取分支。125 的验证范围见下文。

- BNK 读取 BKHD 和 DIDX 并记录 DATA 范围。files 保持原始次序。find_media 返回同一 ID 的所有记录，read_wem 按唯一 ID 或目录记录读取。extract_files 保留批量填充语义。只有 DIDX 时仍可枚举，has_data 为假。
- NativeHIRC.from_stream 借用流并读取 BKHD 版本、Bank 身份及 HIRC。from_bnk 打开本地路径，旧缓存参数保留调用兼容。解析结果不持有来源。
- 音乐字段顺序曾参考 Neinndall/AssetsManager。播放列表、切换树和特殊动作由真实 BNK 及 wwiser v20260808 导出的独立字段核对。媒体归属与播放引用分开保存，见[事件映射](audio_mapping.md)。
- BNKHeaderError、BNKVersionError、BNKFormatError、BNKSectionError 位于 league_tools.formats.bnk.parser。原生 HIRC 的结构错误使用 league_tools.formats.bnk.native_hirc.NativeHIRCError。引用缺失等业务结果见 resolve_event 的 status。

## Wwise 125 的边界

16.22 Map12 的 9 对 Crepe 路径只有两种内容。原始 WAD 存储校验均通过。
事件库的末尾 HIRC 多出 30 字节。先检查原始对象边界，仅在所有换行都为 CRLF、
多出的字节数和换行数完全相等、还原后对象数和各对象长度恰好覆盖 HIRC 时才在内存中恢复。
`NativeBank.restored_crlf` 和 `BNK.restored_crlf` 记录恢复数量。普通布局为 0。
已与 wwiser 离线核对声音、动作、事件、随机及切换容器。其余 125 对象保留类型和 ID。

音频库 DIDX 声明 153 项，按区块长度应在 1880 开始下一块，实际 DATA 标记在 1890。
整份换行归一化后 DATA 仍少 32 字节。虽然 153 个 RIFF 标头的长度都与目录对应，无法定位哪些 CR 原本属于媒体。
原始损坏库抛出带位置的区块错误，禁止通过扫描 DATA 标记交付字节。单独验证过的 125 DIDX 可列目录，缺 DATA 时不可取声。

## 区块详解

### BKHD (Bank Header)
存储BNK文件的元数据：

```python
@dataclass
class BKHD:
    bank_version: int        # 资源库生成器版本 (如 145)
    soundbank_id: int        # 音频资源库ID
    language_id: int         # 语言ID
    alignment: int           # 对齐值 (通常16)
    device_allocated: bool   # 设备分配标志
    project_id: int          # 项目ID
    soundbank_type: int      # 音频资源库类型
    bank_hash: bytes         # 16字节哈希值
```

### DIDX (Data Index)
WEM文件的索引信息：

```python
@dataclass
class WemFile:
    id: int                  # WEM文件ID
    offset: int              # 在DATA区块中的偏移
    length: int              # 文件长度
    filename: str            # 文件名 (可选)
    data: bytes              # 文件数据 (从DATA区块读取)
```

### HIRC对象类型
音频层次结构中的对象类型：

```python
class HIRCType(IntEnum):
    SOUND = 2                      # 声音对象
    ACTION = 3                     # 动作对象
    EVENT = 4                      # 事件对象
    RANDOM_CONTAINER = 5           # 随机容器
    SWITCH_CONTAINER = 6           # 切换容器
    MUSIC_SEGMENT_CONTAINER = 10   # 音乐段容器
    MUSIC_TRACK = 11               # 音乐轨道
    MUSIC_SWITCH_CONTAINER = 12    # 音乐切换容器
    MUSIC_RANDOM_CONTAINER = 13    # 音乐随机容器
```

#### Sound对象
```python
@dataclass
class Sound:
    object_id: int          # 对象ID
    source_id: int          # 音频源ID (对应WEM文件ID)
    stream_type: int        # 流类型
```

#### Event对象
```python
@dataclass
class Event:
    object_id: int          # 事件ID
    event_ids: List[int]    # 关联的动作ID列表
```

#### Action对象
```python
@dataclass
class Action:
    object_id: int          # 动作ID
    action_type: int        # 动作类型
    id_ext: int            # 目标对象ID
    # 特殊类型的额外属性
    switch_group_id: int    # 切换组ID (SetSwitch类型)
    switch_state_id: int    # 切换状态ID (SetSwitch类型)
    state_group_id: int     # 状态组ID (SetState类型)
    target_state_id: int    # 目标状态ID (SetState类型)
```
