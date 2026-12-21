"""按需加载公开入口，避免只读一种格式时初始化其他模块。"""

from importlib import import_module
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from league_tools.formats.bin.models import StringHash
    from league_tools.formats.bin.parser import BIN
    from league_tools.formats.bnk.native_hirc import NativeHIRC
    from league_tools.formats.bnk.parser import BNK
    from league_tools.formats.wad.parser import WAD, WadHeaderAnalyzer
    from league_tools.formats.wpk.parser import WPK

_EXPORTS = {
    "BIN": "league_tools.formats.bin.parser",
    "StringHash": "league_tools.formats.bin.models",
    "BNK": "league_tools.formats.bnk.parser",
    "NativeHIRC": "league_tools.formats.bnk.native_hirc",
    "WAD": "league_tools.formats.wad.parser",
    "WadHeaderAnalyzer": "league_tools.formats.wad.parser",
    "WPK": "league_tools.formats.wpk.parser",
}

__all__ = ["BIN", "BNK", "WAD", "WPK", "NativeHIRC", "StringHash", "WadHeaderAnalyzer"]


def __getattr__(name):
    if name not in _EXPORTS:
        raise AttributeError(name)
    value = getattr(import_module(_EXPORTS[name], __name__), name)
    globals()[name] = value
    return value


def __dir__():
    return sorted(set(globals()) | set(__all__))
