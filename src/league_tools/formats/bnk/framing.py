"""独立读取 Wwise 125 HIRC 正文的兼容入口。"""

from league_tools import _native
from league_tools.core.binary import BinaryReader


def read_hirc_125(
    reader: BinaryReader, size: int, error_type: type[Exception]
) -> tuple[bytes, int]:
    """从当前位置读入区块，返回还原后的正文及移除的 CR 数量。"""
    start = reader.buffer.tell()
    try:
        return _native.bnk_hirc_125(reader, start, size)
    except (ValueError, OverflowError) as exc:
        raise error_type(str(exc)) from exc
