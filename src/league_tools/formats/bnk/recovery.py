"""Wwise 125 媒体恢复诊断。还原方案与原始数据核对由 Rust 核心负责。"""

from dataclasses import dataclass


@dataclass(frozen=True, slots=True)
class RecoveryIssue:
    """DIDX 的逻辑偏移、BNK 中的物理偏移和拒绝原因。"""

    media_id: int
    offset: int
    source_offset: int
    reason: str
    candidates: int | None = None
