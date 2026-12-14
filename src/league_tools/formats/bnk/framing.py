"""Wwise 125 事件库的区块边界与换行扩展检查。"""

import struct


def _framed(data: bytes) -> bool:
    if len(data) < 4:
        return False
    count = struct.unpack_from("<I", data)[0]
    pos = 4
    for _ in range(count):
        if pos + 9 > len(data):
            return False
        size = struct.unpack_from("<I", data, pos + 1)[0]
        if size < 4:
            return False
        pos += size + 5
    return pos == len(data)


def read_hirc_125(reader, size, error_type):
    """只恢复末尾 HIRC。所有 LF 都必须配对，长度差和对象边界均须吻合。"""
    start = reader.buffer.tell()
    data = reader.bytes(size)
    if len(data) == size and _framed(data):
        return data, 0
    extra = reader.end - start - size
    if 0 < extra <= size and b"\r\n" in data:
        raw = data + reader.bytes(extra)
        if len(raw) == size + extra and raw.count(b"\n") == raw.count(b"\r\n") == extra:
            restored = raw.replace(b"\r\n", b"\n")
            if _framed(restored):
                return restored, extra
    raise error_type(f"BNK 125 HIRC @ {start} 声明长度 {size} 与对象边界不符，无法无歧义恢复")
