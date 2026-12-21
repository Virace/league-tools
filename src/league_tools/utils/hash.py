"""Wwise 事件名哈希。"""

from league_tools import _native


def str_fnv_32(name: str) -> int:
    """按 FNV-1 顺序先乘后异或，保留非 ASCII 名称的逐字符小写语义。"""
    return _native.fnv_32(name)
