"""仅在压缩或解压时选择一次后端。正文错误不触发切换。"""

from functools import cache


@cache
def backend():
    try:
        from compression import zstd
    except ImportError:
        try:
            import zstd
        except ModuleNotFoundError as error:
            if error.name != "zstd":
                raise
            raise ImportError("缺少 Zstd 支持，请安装 league-tools[zstd]") from error
    return zstd
