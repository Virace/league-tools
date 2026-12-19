"""按需加载公开入口，避免只读一种格式时初始化其他模块。"""

from importlib import import_module
from typing import TYPE_CHECKING

from ._accelerator import RustBackendError, get_backend, is_rust_available, set_backend
from .logging_control import disable_logging, enable_logging, is_logging_enabled

if TYPE_CHECKING:
    from .formats.bin.parser import BIN
    from .formats.bnk.native_hirc import NativeHIRC
    from .formats.bnk.parser import BNK
    from .formats.wad.builder import WADBuilder
    from .formats.wad.parser import WAD
    from .formats.wem import compare_wem, inspect_wem
    from .formats.wpk.parser import WPK
    from .tools.audio_mapper import AudioEventMapper, AudioMapping, MappingAnalyzer
    from .tools.wem_match import match_wem

_EXPORTS = {
    "BIN": ".formats.bin.parser",
    "BNK": ".formats.bnk.parser",
    "NativeHIRC": ".formats.bnk.native_hirc",
    "WADBuilder": ".formats.wad.builder",
    "WAD": ".formats.wad.parser",
    "WPK": ".formats.wpk.parser",
    "AudioEventMapper": ".tools.audio_mapper",
    "AudioMapping": ".tools.audio_mapper",
    "MappingAnalyzer": ".tools.audio_mapper",
    "compare_wem": ".formats.wem",
    "inspect_wem": ".formats.wem",
    "match_wem": ".tools.wem_match",
}

__all__ = [
    "BIN",
    "BNK",
    "WAD",
    "WPK",
    "AudioEventMapper",
    "AudioMapping",
    "MappingAnalyzer",
    "NativeHIRC",
    "RustBackendError",
    "WADBuilder",
    "compare_wem",
    "disable_logging",
    "enable_logging",
    "get_backend",
    "inspect_wem",
    "is_logging_enabled",
    "is_rust_available",
    "match_wem",
    "set_backend",
]


def __getattr__(name):
    if name not in _EXPORTS:
        raise AttributeError(name)
    value = getattr(import_module(_EXPORTS[name], __name__), name)
    globals()[name] = value
    return value


def __dir__():
    return sorted(set(globals()) | set(__all__))
