"""统一选择加速后端，首次使用后固定本进程的配置。"""

import os
from importlib import import_module
from threading import Lock
from types import ModuleType
from typing import Literal

Backend = Literal["auto", "rust", "python"]


class RustBackendError(RuntimeError):
    """强制 Rust 时扩展无法加载，或当前输入需要回退到 Python。"""


_lock = Lock()
_backend: Backend = "auto"
_started = False
_native: ModuleType | None = None


def _load_rust(*, required: bool) -> ModuleType | None:
    try:
        return import_module("._native", __package__)
    except (ImportError, OSError) as exc:
        if required:
            raise RustBackendError(
                "无法加载 league_tools._native，请安装匹配当前平台的原生 wheel"
            ) from exc
        return None


def is_rust_available() -> bool:
    """显式尝试加载扩展，不改变所选模式，也不锁定配置。"""
    return _load_rust(required=False) is not None


def get_backend() -> Backend:
    """返回配置的模式。auto 下各操作可根据输入选择不同实现。"""
    return _backend


def set_backend(backend: Backend) -> None:
    """在首次使用加速功能前选择模式，覆盖 LEAGUE_TOOLS_BACKEND 的初始值。"""
    global _backend, _native
    if backend not in ("auto", "rust", "python"):
        raise ValueError(
            f"无效的 LEAGUE_TOOLS_BACKEND 值 {backend!r}，请选择 auto、rust 或 python"
        )
    with _lock:
        if backend == _backend:
            return
        if _started:
            raise RuntimeError(
                f"已开始使用 {_backend} 后端，请在首次使用加速功能前设置模式"
            )
        _native = _load_rust(required=True) if backend == "rust" else None
        _backend = backend


def get_native() -> ModuleType | None:
    """仅首次选择实现时加锁，避免模块导入顺序影响配置。"""
    global _started, _native
    if not _started:
        with _lock:
            if not _started:
                if _backend == "auto":
                    _native = _load_rust(required=False)
                _started = True
    return _native


def check_fallback(reason: str) -> None:
    """在进入可替代的 Python 实现前检查强制 Rust 约束。"""
    if not _started:
        get_native()
    if _backend == "rust":
        raise RustBackendError(f"强制 Rust 模式禁止回退到 Python：{reason}")


set_backend(os.environ.get("LEAGUE_TOOLS_BACKEND", "auto"))
