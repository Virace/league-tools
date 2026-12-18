"""平台 wheel 内置加速模块，通用 wheel 和源码安装沿用 Python 实现。"""

try:
    from . import _native as native
except ImportError:
    native = None
