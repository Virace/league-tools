# -*- coding: utf-8 -*-
# @Author  : Virace
# @Email   : Virace@aliyun.com
# @Site    : x-item.com
# @Software: Pycharm
# @Create  : 2021/3/4 20:43
# @Update  : 2025/5/4 6:42
# @Detail  : 

import io
import re
import os
import struct
from io import BytesIO
from typing import Optional, Any, BinaryIO, Union, cast

import logging

from league_tools.utils.type_hints import BinaryData, DataSource, StrPath


logger = logging.getLogger(__name__)


class BinaryReader:
    """
    二进制数据读取器，支持对流、文件的二进制操作
    """

    def __init__(self, file: DataSource, *, close_source: bool = True):
        """
        初始化二进制读取器
        
        :param file: 文件路径、字节数据或文件对象
        """
        # 先初始化_closed属性，确保在任何异常情况下都能安全地调用close方法
        self._close_source = close_source
        self._closed = False
        self.buffer = None
        self.end = 0
        self._search_block = (0, b"")

        try:
            if isinstance(file, (str, os.PathLike)):
                self.buffer = io.open(file, 'rb')
            elif isinstance(file, bytes):
                self.buffer = BytesIO(file)
            else:
                self.buffer = cast(BinaryIO, file)

            # 获取文件大小并重置指针
            self.end = self.buffer.seek(0, 2)
            self.buffer.seek(0)
        except FileNotFoundError as e:
            logger.error(f"文件未找到: {e}")
            # 确保关闭任何已打开的资源
            self.close()
            # 重新抛出异常
            raise

    def _unpack(self, fmt: str, one: bool = True) -> Any:
        """
        解包二进制数据
        
        :param fmt: 结构体格式字符串
        :param one: 是否只返回第一个元素
        :return: 解包后的数据
        """
        length = struct.calcsize(fmt)
        d1 = self.buffer.read(length)

        if length > len(d1):
            return None if one else []

        data = struct.unpack(fmt, d1)
        return data[0] if one else data

    def bytes(self, length: Optional[int] = None) -> bytes:
        """
        读取指定长度的字节
        
        :param length: 要读取的字节数，None表示读取所有剩余字节
        :return: 读取的字节数据
        """
        return self.buffer.read(length)

    def str(self, length: int, encoding: str = 'utf-8') -> str:
        """
        读取指定长度的字符串
        
        :param length: 要读取的字节数
        :param encoding: 字符编码
        :return: 解码后的字符串
        """
        data = self._unpack(f'{length}s')
        if data is None:
            return ""
        return data.decode(encoding)

    def string(self, encoding: str = 'utf-8') -> str:
        """
        读取字符串
        
        :param encoding: 字符编码
        :return: 解码后的字符串
        """
        length = self.customize('<H')
        return self.str(length)

    def customize(self, f: str, one: bool = True) -> Any:
        """
        自定义解包格式
        
        :param f: 结构体格式字符串
        :param one: 是否只返回第一个元素
        :return: 解包后的数据
        """
        return self._unpack(f, one)

    def binary(self, length: Optional[int] = None) -> 'BinaryReader':
        """
        读取指定长度数据并创建新的BinaryReader
        
        :param length: 要读取的字节数，None表示读取所有剩余字节
        :return: 新的BinaryReader实例
        """
        return BinaryReader(BytesIO(self.buffer.read(length)))

    def skip(self, length: int) -> int:
        """
        跳过指定字节数
        
        :param length: 要跳过的字节数
        :return: 跳过后的位置
        """
        if length < 0 or self.buffer.tell() + length > self.end:
            raise EOFError("跳过范围越界")
        return self.buffer.seek(length, 1)

    def window(self, length: int):
        """返回独立有界游标，父流仍归调用者持有，串行使用。"""
        from .window import EntryWindow

        start = self.buffer.tell()
        self.skip(length)
        def read_at(pos, count):
            saved = self.buffer.tell()
            try:
                self.buffer.seek(start + pos)
                data = self.buffer.read(count)
                if len(data) != count:
                    raise EOFError("区间数据截断")
                return data
            finally:
                self.buffer.seek(saved)
        return EntryWindow(length, read_at)

    def seek(self, offset: int, whence: int = 1) -> int:
        """
        移动文件指针位置
        
        :param offset: 偏移量
        :param whence: 位置参考：0=文件开始，1=当前位置，2=文件末尾
        :return: 移动后的位置
        """
        return self.buffer.seek(offset, whence)

    def find(self, sub: BinaryData, start: bool = False) -> int:
        """
        查找二进制子序列首次出现的位置
        
        :param sub: 要查找的二进制数据
        :param start: 是否从文件开始处查找
        :return: 找到的位置，未找到返回-1
        """
        # 统一转换为bytes
        if isinstance(sub, list):
            sub = bytes(bytearray(sub))
        elif isinstance(sub, bytearray):
            sub = bytes(sub)
        elif isinstance(sub, str):
            sub = bytes(sub.encode('utf-8'))

        # 从文件开始处查找
        if start:
            self.buffer.seek(0, 0)

        current = self.buffer.tell()
        point = self._search(bytes(sub), False)
        return point - current if point >= 0 else -1

    def find_by_signature(self, sub: BinaryData, start: bool = False) -> int:
        """搜索带 0x3F 单字节通配符的模式，返回命中末尾的绝对位置。"""
        if start:
            self.buffer.seek(0)
        pattern = sub.encode() if isinstance(sub, str) else bytes(sub)
        return self.buffer.tell() if self._search(pattern, True) >= 0 else -1

    def _search(self, pattern: bytes, wildcard: bool) -> int:
        start = self.buffer.tell()
        matcher = None
        if wildcard and b"?" in pattern:
            regex = b".".join(re.escape(part) for part in pattern.split(b"?"))
            matcher = re.compile(regex, re.DOTALL)

        # 流按只读来源处理。保留命中所在块，连续查找不重读预取的后缀。
        memory = isinstance(self.buffer, BytesIO)
        base, content = (0, self.buffer.getvalue()) if memory else self._search_block
        if not base <= start <= base + len(content):
            base, content = start, b""
        while True:
            if matcher is None:
                point = content.find(pattern, start - base)
            else:
                hit = matcher.search(content, start - base)
                point = hit.start() if hit else -1
            if point >= 0:
                self.buffer.seek(base + point + len(pattern))
                return base + point
            end = base + len(content)
            if memory or end >= self.end:
                self.buffer.seek(self.end)
                return -1
            # 只拼接上块尚有可能构成跨界匹配的尾部。
            start = max(start, end - len(pattern) + 1)
            self.buffer.seek(end)
            block = self.buffer.read(min(max(65536, len(pattern)), self.end - end))
            if not block:
                raise EOFError(f"搜索时在偏移 {end} 提前结束")
            content = content[start - base:] + block
            base = start
            self._search_block = base, content

    def is_end(self) -> bool:
        """
        检查是否到达文件末尾
        
        :return: 如果到达文件末尾返回True，否则返回False
        """
        return self.buffer.tell() == self.end

    def close(self) -> None:
        """
        关闭文件资源
        """
        if hasattr(self, 'buffer') and self.buffer is not None and not self._closed:
            try:
                if self._close_source:
                    self.buffer.close()
            except Exception as e:
                logger.error(f"关闭文件时出错: {e}")
            finally:
                self.buffer = None
                self._closed = True

    def __enter__(self) -> 'BinaryReader':
        """
        支持上下文管理器
        """
        return self

    def __exit__(self, exc_type, exc_val, exc_tb) -> None:
        """
        退出上下文管理器时关闭资源
        """
        self.close()

    def __del__(self) -> None:
        """
        析构函数，确保资源被释放
        """
        self.close()


class BinaryWriter:
    """
    二进制数据写入器，与 BinaryReader 对称。

    target 为 None 时写入内存(BytesIO)，可用 getvalue() 取回全部字节；
    为路径时创建/截断文件写入；为文件对象时直接写入。
    close() 统一关闭底层 buffer，与 BinaryReader 行为一致。
    """

    def __init__(self, target: Union[StrPath, BinaryIO, None] = None):
        """
        初始化二进制写入器

        :param target: None(内存)、文件路径或可写文件对象
        """
        self._closed = False
        self.buffer = None

        if target is None:
            self.buffer = BytesIO()
        elif isinstance(target, (str, os.PathLike)):
            self.buffer = io.open(target, 'wb+')
        else:
            self.buffer = cast(BinaryIO, target)

    def customize(self, fmt: str, *values: Any) -> int:
        """
        按 struct 格式打包并写入

        :param fmt: 结构体格式字符串
        :param values: 与格式对应的值
        :return: 写入的字节数
        """
        data = struct.pack(fmt, *values)
        return self.buffer.write(data)

    def bytes(self, data: bytes) -> int:
        """
        写入原始字节

        :param data: 要写入的字节数据
        :return: 写入的字节数
        """
        return self.buffer.write(data)

    def seek(self, offset: int, whence: int = 0) -> int:
        """
        移动写入指针位置

        :param offset: 偏移量
        :param whence: 位置参考：0=文件开始，1=当前位置，2=文件末尾
        :return: 移动后的位置
        """
        return self.buffer.seek(offset, whence)

    def tell(self) -> int:
        """
        当前写入位置
        """
        return self.buffer.tell()

    def getvalue(self) -> bytes:
        """
        取回内存模式下已写入的全部字节

        :raises TypeError: 非内存(BytesIO)模式调用时
        """
        if not isinstance(self.buffer, BytesIO):
            raise TypeError('仅内存写入模式支持 getvalue')
        return self.buffer.getvalue()

    def close(self) -> None:
        """
        关闭底层资源
        """
        if hasattr(self, 'buffer') and self.buffer is not None and not self._closed:
            try:
                self.buffer.close()
            except Exception as e:
                logger.error(f"关闭文件时出错: {e}")
            finally:
                self.buffer = None
                self._closed = True

    def __enter__(self) -> 'BinaryWriter':
        return self

    def __exit__(self, exc_type, exc_val, exc_tb) -> None:
        self.close()

    def __del__(self) -> None:
        self.close()
