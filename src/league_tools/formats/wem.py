"""按 RIFF/WAVE 声明与目录边界核对 WEM 原件，不解码或拼接音频。"""

from __future__ import annotations

from dataclasses import dataclass
from operator import index
from typing import Literal

from league_tools import _native

Comparison = Literal["unknown", "length_mismatch", "different", "hash_only", "exact"]


@dataclass(frozen=True, slots=True)
class WemInfo:
    """length 是实际位置长度，declared_length 是 RIFF 声明的总字节数。"""

    length: int
    declared_length: int | None

    @property
    def status(self) -> Literal["unknown", "short", "complete", "overlong"]:
        """仅说明外层长度关系，不保证编码正文可用。"""
        return _native.wem_status(self.length, self.declared_length)


def _position_length(data: bytes, length: int | None) -> int:
    if length is None:
        return len(data)
    length = index(length)
    if length < len(data):
        raise ValueError("前缀超出媒体位置")
    return length


def inspect_wem(data: bytes, *, length: int | None = None) -> WemInfo:
    """检查完整位置，或传入至少 12 字节的前缀并用 length 指定实际位置长度。"""
    return WemInfo(_position_length(data, length), _native.wem_size(data))


def compare_wem(
    fragment: bytes, candidate: bytes, *, length: int | None = None
) -> Comparison:
    """比较短位置的全部原件与候选。仅给候选前缀时必须另传其实际总长。"""
    return _native.compare_wem(fragment, candidate, _position_length(candidate, length))
