"""将子区间内的位置映射到父数据源，关闭窗口不关闭父流。"""

from io import RawIOBase
from operator import index


class EntryWindow(RawIOBase):
    def __init__(self, size, read_at, *, validate=None):
        self._size = size
        self._read_at = read_at
        self._validate = validate
        self._pos = 0

    def close(self):
        super().close()
        self._read_at = self._validate = None

    def readable(self):
        return True

    def seekable(self):
        return True

    def tell(self):
        if self.closed:
            raise ValueError("条目已关闭")
        if self._validate is not None:
            self._validate()
        return self._pos

    def seek(self, offset, whence=0):
        if whence not in (0, 1, 2):
            raise ValueError("无效的定位方式")
        pos = (0, self.tell(), self._size)[whence] + index(offset)
        if pos < 0 or pos > self._size:
            raise ValueError("条目定位越界")
        self._pos = pos
        return pos

    def read(self, size=-1):
        remaining = self._size - self.tell()
        count = remaining if size is None or size < 0 else min(index(size), remaining)
        data = self._read_at(self._pos, count) if count else b""
        self._pos += len(data)
        return data

    def readinto(self, buffer):
        view = memoryview(buffer).cast("B")
        data = self.read(len(view))
        view[: len(data)] = data
        return len(data)
