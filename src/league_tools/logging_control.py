"""仅控制本包日志，不修改宿主的根日志配置。"""

import logging

_logger = logging.getLogger("league_tools")
_logger.propagate = False
_handler = logging.StreamHandler()
_handler.setFormatter(logging.Formatter("%(name)s %(levelname)s %(message)s"))


def enable_logging() -> None:
    """开启本库日志。"""
    _logger.addHandler(_handler)
    _logger.setLevel(logging.DEBUG)


def disable_logging() -> None:
    """关闭本库日志。"""
    _logger.setLevel(logging.CRITICAL + 1)
    _logger.removeHandler(_handler)


def is_logging_enabled() -> bool:
    return _handler in _logger.handlers


disable_logging()
