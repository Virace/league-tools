"""在调用方已确认的声明范围内，按目录位置核对同号 WEM。"""

from collections.abc import Mapping
from dataclasses import dataclass

from league_tools.core.section import MediaArchive, WemFile
from league_tools.formats.wem import Comparison, WemInfo, compare_wem, inspect_wem


@dataclass(frozen=True, slots=True)
class WemCandidate:
    """保留具体来源和目录记录，允许同一容器内有多份同号媒体。"""

    archive: str
    record: WemFile
    status: Comparison


@dataclass(frozen=True, slots=True)
class WemMatch:
    """短位置与所有同号候选的证据，不持有流或替调用方选择来源。"""

    media_id: int
    info: WemInfo
    candidates: tuple[WemCandidate, ...]

    @property
    def matches(self) -> tuple[WemCandidate, ...]:
        """按来源与目录顺序返回所有严格匹配。"""
        return tuple(c for c in self.candidates if c.status == "exact")


def match_wem(
    media_id: int, data: bytes, archives: Mapping[str, MediaArchive]
) -> WemMatch:
    """传入一个位置的全部原件及同声明的候选容器。只为长度吻合的同号记录读取前缀。"""
    info = inspect_wem(data)
    if not media_id or info.status != "short":
        return WemMatch(media_id, info, ())

    candidates = []
    for name, archive in archives.items():
        for record in archive.find_media(media_id):
            status: Comparison = "length_mismatch"
            if record.length == info.declared_length:
                prefix = archive.read_wem(record, limit=len(data))
                status = compare_wem(data, prefix, length=record.length)
            candidates.append(WemCandidate(name, record, status))
    return WemMatch(media_id, info, tuple(candidates))
