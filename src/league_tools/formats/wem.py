"""按 RIFF/WAVE 声明与目录边界核对 WEM 原件，不解码或拼接音频。"""

from __future__ import annotations

import struct
from dataclasses import dataclass
from operator import index
from typing import Literal

from league_tools._accelerator import get_native

Comparison = Literal["unknown", "length_mismatch", "different", "hash_only", "exact"]


@dataclass(frozen=True, slots=True)
class WemInfo:
    """length 是实际位置长度，declared_length 是 RIFF 声明的总字节数。"""

    length: int
    declared_length: int | None

    @property
    def status(self) -> Literal["unknown", "short", "complete", "overlong"]:
        """仅说明外层长度关系，不保证编码正文可用。"""
        if self.declared_length is None:
            return "unknown"
        if self.length < self.declared_length:
            return "short"
        return "complete" if self.length == self.declared_length else "overlong"


def _declared_size(data: bytes) -> int | None:
    if len(data) < 12 or data[:4] != b"RIFF" or data[8:12] != b"WAVE":
        return None
    size = struct.unpack_from("<I", data, 4)[0]
    return size + 8 if size >= 4 else None


def _position_length(data: bytes, length: int | None) -> int:
    if length is None:
        return len(data)
    length = index(length)
    if length < len(data):
        raise ValueError("前缀超出媒体位置")
    return length


def inspect_wem(data: bytes, *, length: int | None = None) -> WemInfo:
    """检查完整位置，或传入至少 12 字节的前缀并用 length 指定实际位置长度。"""
    length = _position_length(data, length)
    native = get_native()
    declared = native.wem_size(data) if native is not None else _declared_size(data)
    return WemInfo(length, declared)


def _hash_payload(data: bytes, declared: int) -> tuple[int, int] | None:
    """只细分能定位 fmt、完整 hash 块及可见 data 正文的差异。"""
    pos = 12
    has_format = False
    payload = None
    while pos + 8 <= len(data):
        tag, size = struct.unpack_from("<4sI", data, pos)
        pos += 8
        end = pos + size
        if end > declared:
            return None
        if tag == b"data":
            return payload if has_format and size and pos < len(data) else None
        if tag == b"fmt ":
            has_format = bool(size)
        elif tag == b"hash":
            if payload is not None:
                return None
            payload = pos, end
        pos = end + (size & 1)
    return None


def compare_wem(
    fragment: bytes, candidate: bytes, *, length: int | None = None
) -> Comparison:
    """比较短位置的全部原件与候选。仅给候选前缀时必须另传其实际总长。"""
    length = _position_length(candidate, length)
    native = get_native()
    if native is not None:
        return native.compare_wem(fragment, candidate, length)

    declared = _declared_size(fragment)
    if declared is None or declared <= len(fragment):
        return "unknown"
    if length != declared:
        return "length_mismatch"
    if len(candidate) < len(fragment):
        return "unknown"
    if candidate.startswith(fragment):
        return "exact"
    payload = _hash_payload(fragment, declared)
    if payload is not None:
        start, end = payload
        left, right = memoryview(fragment), memoryview(candidate)[: len(fragment)]
        if left[:start] == right[:start] and left[end:] == right[end:]:
            return "hash_only"
    return "different"
