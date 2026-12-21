# @Author  : Virace
# @Email   : Virace@aliyun.com
# @Site    : x-item.com
# @Software: PyCharm
# @Create  : 2021/3/9 19:27
# @Update  : 2025/5/4 3:47
# @Detail  : 目前存放BNK不同部分解析类

import sys

from . import bank_header, hierarchy, media_data, media_index

BKHD = bank_header.BKHD
DATA = media_data.DATA
DIDX = media_index.DIDX
HIRC = hierarchy

# 保留 2.x 的大写子模块导入和历史 pickle 路径，包级前三个名称仍是类。
sys.modules[f"{__name__}.BKHD"] = bank_header
sys.modules[f"{__name__}.DATA"] = media_data
sys.modules[f"{__name__}.DIDX"] = media_index
sys.modules[f"{__name__}.HIRC"] = hierarchy

__all__ = ["BKHD", "DATA", "DIDX"]
