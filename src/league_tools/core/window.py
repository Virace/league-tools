"""将子区间内的位置映射到父数据源，关闭窗口不关闭父流。"""

from __future__ import annotations

from collections.abc import Callable
from io import RawIOBase
from operator import index
from typing import Protocol


class RangeSource(Protocol):
    """固定版本的文件。可额外提供 version 标识供窗口在读取前后检查。"""

    @property
    def size(self) -> int:
        """整个逻辑文件的字节数。"""
        ...

    def read_at(self, offset: int, length: int) -> bytes:
        """精确读取 [offset, offset + length)，无法满足时抛出异常。"""
        ...


class EntryWindow(RawIOBase):
    """为借用的数据源提供独立游标，关闭窗口不会关闭数据源。"""

    def __init__(
        self,
        size: int,
        read_at: Callable[[int, int], bytes],
        *,
        validate: Callable[[], None] | None = None,
    ) -> None:
        self._size = index(size)
        if not 0 <= self._size < 1 << 64:
            raise ValueError("逻辑文件长度超出 64 位无符号整数范围")
        self._read_at = read_at
        self._validate = validate
        self._pos = 0

    @classmethod
    def from_source(cls, source: RangeSource) -> EntryWindow:
        """固定此刻的长度和可选版本，拒绝在同一查询中混用新旧内容。"""
        version = getattr(source, "version", None)
        size = index(source.size)

        def check() -> None:
            if getattr(source, "version", None) != version or source.size != size:
                raise OSError("区间数据源的版本或长度已改变")

        return cls(size, source.read_at, validate=check)

    def close(self) -> None:
        super().close()
        self._read_at = self._validate = None

    def readable(self) -> bool:
        return True

    def seekable(self) -> bool:
        return True

    def tell(self) -> int:
        if self.closed:
            raise ValueError("条目已关闭")
        if self._validate is not None:
            self._validate()
        return self._pos

    def seek(self, offset: int, whence: int = 0) -> int:
        if whence not in (0, 1, 2):
            raise ValueError("无效的定位方式")
        pos = (0, self.tell(), self._size)[whence] + index(offset)
        if pos < 0 or pos > self._size:
            raise ValueError("条目定位越界")
        self._pos = pos
        return pos

    def read(self, size: int | None = -1) -> bytes:
        remaining = self._size - self.tell()
        count = remaining if size is None or size < 0 else min(index(size), remaining)
        data = self._read_at(self._pos, count) if count else b""
        if self._validate is not None:
            self._validate()
        if len(data) != count:
            raise OSError(f"区间长度不符 @ {self._pos}，请求 {count}，收到 {len(data)}")
        self._pos += count
        return data

    def readinto(self, buffer: bytearray | memoryview) -> int:
        view = memoryview(buffer).cast("B")
        data = self.read(len(view))
        view[: len(data)] = data
        return len(data)
