# -*- coding: utf-8 -*-
# @Author  : Virace
# @Email   : Virace@aliyun.com
# @Site    : x-item.com
# @Software: Pycharm
# @Create  : 2025/4/26 3:13
# @Update  : 2025/4/26 3:14
# @Detail  : 


from league_tools._accelerator import native


def str_fnv_32(name: str) -> int:
    """按 Wwise 的 FNV-1 顺序先乘后异或，保留非 ASCII 名称的逐字符小写语义。"""
    h = 0x811c9dc5
    if name.isascii():
        if native is not None and type(name) is str:
            return native.fnv_ascii(name)
        for value in name.lower().encode("ascii"):
            h = (h * 0x01000193 & 0xFFFFFFFF) ^ value
        return h
    for c in name:
        h = (h * 0x01000193 & 0xFFFFFFFF) ^ ord(c.lower())
    return h
