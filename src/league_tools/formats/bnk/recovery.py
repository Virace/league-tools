"""仅处理能由 DIDX、RIFF 和 Wwise Vorbis 分包边界共同约束的换行扩展。"""

import struct
from dataclasses import dataclass

import xxhash


@dataclass(frozen=True, slots=True)
class RecoveryIssue:
    """DIDX 的逻辑偏移、BNK 中的物理偏移和拒绝原因。"""

    media_id: int
    offset: int
    source_offset: int
    reason: str
    candidates: int | None = None


@dataclass(frozen=True, slots=True)
class _Span:
    start: int
    size: int
    checksum: int
    retained: tuple[int, ...]

    def read(self, reader):
        reader.seek(self.start, 0)
        raw = reader.bytes(self.size)
        if len(raw) != self.size or xxhash.xxh3_64_intdigest(raw) != self.checksum:
            raise ValueError(f"偏移 {self.start} 的媒体在建立目录后发生变化")
        return _restore(raw.replace(b"\r\n", b"\n"), self.retained)


def _restore(data: bytes, retained: tuple[int, ...]) -> bytes:
    if not retained:
        return data
    result = bytearray()
    start = 0
    for pos in retained:
        result.extend(data[start:pos])
        result.append(13)
        start = pos
    result.extend(data[start:])
    return bytes(result)


def expanded_directory(reader, size: int) -> tuple[bytes, int, int] | None:
    """优先保留正常布局。只在声明末尾错位时，按 DIDX 逻辑长度顺序消费 CRLF。"""
    start = reader.buffer.tell()
    end = start + size
    if not size or size % 12 or reader.end - end < 8:
        return None
    reader.seek(end, 0)
    tag = reader.bytes(4)
    reader.seek(start, 0)
    if tag in (b"DATA", b"HIRC", b"STID", b"BKHD"):
        return None
    try:
        # 不搜索 DATA。只有所有换行都转换，才能在此处唯一得到目录的物理末尾。
        prefix = reader.bytes(min(2 * size + 8, reader.end - start))
        pos = 0
        for _ in range(size):
            if prefix[pos : pos + 2] == b"\r\n":
                pos += 2
            elif prefix[pos : pos + 1] == b"\n":
                return None
            else:
                pos += 1
        if pos == size or prefix[pos : pos + 4] != b"DATA" or pos + 8 > len(prefix):
            return None
        length = struct.unpack_from("<I", prefix, pos + 4)[0]
        raw = prefix[:pos]
        directory = raw.replace(b"\r\n", b"\n")
        if len(directory) != size or b"\r\r\n" in raw:
            return None
    finally:
        reader.seek(start, 0)
    reader.seek(start + pos + 8, 0)
    return directory, length, pos - size


def _advance(run, left, found_max, maximum):
    """消费一段确定的字节。left 为包剩余长度，负值用按位取反保存跨段的长度低字节。"""
    pos = 0
    while pos < len(run):
        if left > 0:
            skip = min(left, len(run) - pos)
            pos += skip
            left -= skip
            continue
        if left < 0:
            low = ~left
        else:
            low = run[pos]
            pos += 1
            if pos == len(run):
                return ~low, found_max
        left = low | (run[pos] << 8)
        pos += 1
        if not 0 < left <= maximum:
            return None
        found_max |= left == maximum
    return left, found_max


def _packet_paths(data, start, first, maximum, required):
    """相同分包状态合并并累加路径数，只有最终计数为一时才使用记录的保留位置。"""
    # 每段从可选 CR 开始，长度字段本身也可能被换行扩展打断。
    states = {(0, first, False): (1, ())}
    pos = start
    while pos < len(data) and states:
        optional = data[pos] == 10
        end = data.find(b"\n", pos + 1)
        if end == -1:
            end = len(data)
        run = data[pos:end]
        following = {}
        for (used, left, found), (count, kept) in states.items():
            for retain in range(2 if optional and used < required else 1):
                result = _advance(b"\r" + run if retain else run, left, found, maximum)
                if result is None:
                    continue
                state = (used + retain, *result)
                if state in following:
                    paths, example = following[state]
                    following[state] = paths + count, example
                else:
                    following[state] = count, kept + (pos,) if retain else kept
        if len(following) > 4096:
            raise ValueError("分包候选状态过多，无法确认唯一性")
        states = following
        pos = end
    return states.get((required, 0, True), (0, ()))


def _candidates(raw: bytes, length: int) -> tuple[int, tuple[int, ...]]:
    """先移除所有 CRLF 中的 CR，再按 DIDX 确定必须放回几个，并验证可行位置。"""
    if raw.count(b"\n") != raw.count(b"\r\n") or b"\r\r\n" in raw:
        raise ValueError("媒体换行不符合单次 CRLF 扩展")
    data = raw.replace(b"\r\n", b"\n")
    required = length - len(data)
    if not 0 <= required <= raw.count(b"\n"):
        raise ValueError("物理长度与可移除的 CR 数量不符")
    if len(data) < 86 or data[8:16] != b"WAVEfmt ":
        raise ValueError("缺少 WAVE 或 fmt 区块")
    if struct.unpack_from("<IH", data, 16) != (66, 0xFFFF):
        raise ValueError("未验证的 Wwise Vorbis fmt 布局")
    if required and b"\n" in data[:86]:
        raise ValueError("格式头中存在无法定位的 CR")

    # 逐块到达末尾 data。原始与逻辑 data 起点之间的差额必须全部由头部扩展解释。
    pos = 86
    while pos + 8 <= len(data):
        tag, size = struct.unpack_from("<4sI", data, pos)
        if required and b"\n" in data[pos : pos + 8]:
            raise ValueError("RIFF 区块头存在歧义")
        pos += 8
        if tag == b"data":
            break
        pos += size + (size & 1)
    else:
        raise ValueError("RIFF 子区块边界无效")
    if pos + size != length or (required and data.count(b"data") != 1):
        raise ValueError("无法确认末尾 data 的唯一位置或长度")
    setup_size, audio_size = struct.unpack_from("<II", data, 48)
    setup, first, maximum = struct.unpack_from("<IIH", data, 60)
    if setup + setup_size != first or setup + audio_size != size or first >= size:
        raise ValueError("Vorbis 头部、首包或数据长度不符")
    count, kept = _packet_paths(data, pos, first, maximum, required)
    if count == 1:
        restored = _restore(data, kept)
        if setup_size < 2 or struct.unpack_from("<H", restored, pos + setup)[0] + 2 != setup_size:
            raise ValueError("Vorbis 配置包与首包位置不符")
        if kept:
            # 末包之后没有另一个包头作证，保留其中的 CR 也可能恰好掩盖截断。
            cursor = pos + first
            while cursor < length:
                last = cursor
                cursor += 2 + struct.unpack_from("<H", restored, cursor)[0]
            if kept[-1] + len(kept) - 1 >= last:
                raise ValueError("末包中的 CR 无后续包头佐证，无法排除截断")
    return count, kept


def _riff_records(reader, ordered, declared):
    """分段扫描，按 DIDX 逐一确认相邻起点和填充。遇到额外 RIFF 不尝试跳过。"""
    window = bytearray()
    pos = reader.buffer.tell()
    for i, entry in enumerate(ordered):
        last = i + 1 == len(ordered)
        next_offset = declared if last else ordered[i + 1].offset
        pad = next_offset - entry.offset - entry.length
        if pad < 0:
            raise ValueError(f"媒体 {entry.id} 的 DIDX 区间重叠")
        search = 4
        while (limit := window.find(b"RIFF", search)) == -1:
            if reader.is_end():
                if not last:
                    raise ValueError("RIFF 起点数少于 DIDX 记录数")
                limit = len(window)
                break
            if len(window) > 2 * entry.length + pad + 3:
                raise ValueError(f"媒体 {entry.id} 无法确定下一条 RIFF 边界")
            search = max(4, len(window) - 3)
            chunk = reader.bytes(min(65536, reader.end - reader.buffer.tell()))
            if not chunk:
                raise ValueError("DATA 截断")
            window.extend(chunk)
        end = limit - pad
        if end < 12 or any(window[end:limit]):
            raise ValueError(f"媒体 {entry.id} 边界或填充不符")
        if (
            window[:4] != b"RIFF"
            or window[8:12] != b"WAVE"
            or struct.unpack_from("<I", window, 4)[0] + 8 != entry.length
        ):
            raise ValueError(f"媒体 {entry.id} 的 RIFF 头与 DIDX 不符")
        yield entry, pos, bytes(window[:end])
        del window[:limit]
        pos += limit
    if window or not reader.is_end():
        raise ValueError("DATA 含额外的 RIFF 或尾随数据")


def recover_media(reader, entries, declared):
    """受损 DATA 需要扫描一次。只存物理范围与恢复方案，按需读取选中的媒体。"""
    start = reader.buffer.tell()
    if not entries or not declared <= reader.end - start <= 2 * declared:
        raise ValueError("DATA 物理长度不符合换行扩展")
    ordered = sorted(entries, key=lambda entry: entry.offset)
    if ordered[0].offset or ordered[-1].offset + ordered[-1].length != declared:
        raise ValueError("DIDX 首末范围与 DATA 声明不符")

    spans, issues = {}, []
    removed = 0
    for entry, pos, raw in _riff_records(reader, ordered, declared):
        count = None
        try:
            count, kept = _candidates(raw, entry.length)
            if count != 1:
                raise ValueError(f"符合分包边界的还原方案有 {count} 个")
        except ValueError as exc:
            issue = RecoveryIssue(entry.id, entry.offset, pos, str(exc), count)
            issues.append(issue)
            spans[entry.offset] = issue
            continue
        removed += len(raw) - entry.length
        spans[entry.offset] = _Span(pos, len(raw), xxhash.xxh3_64_intdigest(raw), kept)
    return spans, tuple(issues), removed
