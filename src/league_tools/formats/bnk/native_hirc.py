"""从 BNK 读取 Rust 持有的 HIRC 图，按需生成兼容的 Python 对象视图。"""

from __future__ import annotations

from collections.abc import Iterable, Mapping
from dataclasses import dataclass, field
from os import PathLike
from pathlib import Path
from typing import Any, BinaryIO, ClassVar, NamedTuple

from league_tools import _native
from league_tools.core.binary import BinaryReader
from league_tools.utils.type_hints import DataSource

from .resolver import EventResult, PlaybackResult, resolve_event, resolve_playback
from .section.hierarchy import (
    Action,
    Event,
    LayerCntr,
    MusicRandomCntr,
    MusicSegmentCntr,
    MusicSwitchCntr,
    MusicTrack,
    RanSeqCntr,
    Sound,
    SwitchCntr,
)


class NativeHIRCError(Exception):
    """BNK 中的事件对象或其来源无法确认。"""


class HIRCFormatError(NativeHIRCError, _native.FormatError):
    """输入字节无法解析为事件图。"""


class HIRCFileNotFoundError(FileNotFoundError, NativeHIRCError):
    """保留旧的路径入口异常兼容性。"""


class PrefetchRef(NamedTuple):
    """事件库内一条 Sound 的预加载声明，不能据此推断媒体是否完整。"""

    sound_id: int
    media_id: int
    stream_type: int
    version: int
    bank_id: int | None


@dataclass
class NativeBank:
    """单个 BNK 的最小 HIRC 对象集合。"""

    filename: str
    path: str | None = None
    version: int | None = None
    events: dict[int, Event] = field(default_factory=dict)
    event_actions: dict[int, Action] = field(default_factory=dict)
    sounds: dict[int, Sound] = field(default_factory=dict)
    random_containers: dict[int, RanSeqCntr] = field(default_factory=dict)
    switch_containers: dict[int, SwitchCntr] = field(default_factory=dict)
    music_segments: dict[int, MusicSegmentCntr] = field(default_factory=dict)
    music_playlist_containers: dict[int, MusicRandomCntr] = field(default_factory=dict)
    music_switch_containers: dict[int, MusicSwitchCntr] = field(default_factory=dict)
    music_tracks: dict[int, MusicTrack] = field(default_factory=dict)
    layer_containers: dict[int, LayerCntr] = field(default_factory=dict)

    unknown_types: dict[int, int] = field(default_factory=dict)
    bank_id: int | None = None
    bank_type: int | None = None
    restored_crlf: int = 0

    # 不计入数据类字段，保持 dataclasses.asdict 的结果和 2.3.0 一致。
    _handle = None  # type: _native.Bank | None
    _tables: ClassVar[dict[str, tuple[int, type]]] = {
        "events": (4, Event),
        "event_actions": (3, Action),
        "sounds": (2, Sound),
        "random_containers": (5, RanSeqCntr),
        "switch_containers": (6, SwitchCntr),
        "music_segments": (10, MusicSegmentCntr),
        "music_playlist_containers": (13, MusicRandomCntr),
        "music_switch_containers": (12, MusicSwitchCntr),
        "music_tracks": (11, MusicTrack),
        "layer_containers": (9, LayerCntr),
        "unknown_types": (0, int),
    }

    @classmethod
    def _from_handle(
        cls, name: str, path: str | None, handle: _native.Bank
    ) -> NativeBank:
        """保留原始句柄，不为仅查询一次的图分配每个节点的数据类。"""
        bank = cls.__new__(cls)
        bank.filename = name
        bank.path = path
        bank.version, bank.bank_id, bank.bank_type, bank.restored_crlf = (
            handle.metadata()
        )
        bank._handle = handle
        return bank

    def __getattr__(self, name: str) -> Any:
        table = self._tables.get(name)
        if table is None or self._handle is None:
            raise AttributeError(name)
        value = self._handle.project(*table)
        setattr(self, name, value)
        return value

    def prefetch_refs(self) -> tuple[PrefetchRef, ...]:
        """按原始顺序查询 Sound 的预加载声明，不依赖命名事件。"""
        return _prefetch(_as_handle(self))

    def stats(self) -> dict[str, int]:
        """统计各类对象，不展开节点。"""
        counts = _as_handle(self).counts()
        return {
            "actions" if key == "event_actions" else key: counts[kind]
            for key, (kind, _) in self._tables.items()
            if kind
        }


def _as_handle(bank: NativeBank) -> _native.Bank:
    """文件读取的图直接共用。手工构造的旧式输入在查询时转换为 Rust 图。"""
    handle = getattr(bank, "_handle", None)
    if handle is not None:
        return handle
    return _native.import_bank(
        getattr(bank, "version", None),
        getattr(bank, "bank_id", None),
        getattr(bank, "bank_type", None),
        [
            (kind, dict(objects))
            for name, (kind, _) in NativeBank._tables.items()
            if (objects := getattr(bank, name, None))
        ],
    )


def _prefetch(handle: _native.Bank) -> tuple[PrefetchRef, ...]:
    version, bank_id, _, _ = handle.metadata()
    return tuple(
        PrefetchRef(*row, version, bank_id) for row in handle.prefetch_sounds()
    )


def _parse(source: DataSource, name: str) -> _native.Bank:
    """仅借用调用者的流。路径由本次调用打开并关闭，内存字节可直接交给 Rust。"""
    if isinstance(source, bytes):
        return _native.bank_from_bytes(source, name)
    with BinaryReader(
        source, close_source=isinstance(source, (str, PathLike))
    ) as reader:
        return _native.read_bank(reader, name)


class NativeHIRC:
    """可追加 Bank 的事件图。已解析的节点视图与 Rust 内部对象相互独立。"""

    __slots__ = ("banks",)

    def __init__(
        self,
        file_path: str | Path | None = None,
        cache_dir: str | Path | None = None,
        use_cache: bool = True,
    ) -> None:
        self.banks: dict[str, NativeBank] = {}
        if file_path is not None:
            self.load_file(file_path)

    @classmethod
    def from_bnk(
        cls,
        bnk_file: str | Path,
        cache_dir: str | Path | None = None,
        use_cache: bool = True,
    ) -> NativeHIRC:
        """从文件创建事件图。旧缓存选项保留调用兼容性。"""
        return cls(bnk_file, cache_dir=cache_dir, use_cache=use_cache)

    @classmethod
    def from_stream(cls, stream: BinaryIO | bytes, *, name: str) -> NativeHIRC:
        """借用可定位的 BNK 流或完整字节。返回的图不再依赖来源。"""
        graph = cls()
        graph.add_bank(NativeBank._from_handle(name, None, _parse(stream, name)))
        return graph

    def resolve_event(
        self, event_id: int, *, bank: str | None = None, play_only: bool = False
    ) -> EventResult:
        """解析完整事件。play_only 仅求解 Play 及已验证版本的同库 PlayEvent。"""
        return resolve_event(self.banks, event_id, bank=bank, play_only=play_only)

    def resolve_playback(
        self,
        event_id: int,
        *,
        bank: str | None = None,
        missing_media: Iterable[int] = (),
    ) -> PlaybackResult:
        """保留原始查询，另给出播放分支和证据。missing_media 限定待核对的配套库媒体。"""
        return resolve_playback(
            self.banks, event_id, bank=bank, missing_media=missing_media
        )

    def add_bank(self, bank: NativeBank) -> None:
        """按来源追加已解析的 Bank，同名来源必须先消歧。"""
        if bank.filename in self.banks:
            raise NativeHIRCError(f"重复 Bank 名称 {bank.filename}")
        self.banks[bank.filename] = bank

    def load_file(self, file_path: str | Path) -> None:
        """从本地路径追加一个 Bank。"""
        path = Path(file_path)
        try:
            handle = _parse(path, path.name)
        except FileNotFoundError as exc:
            raise HIRCFileNotFoundError(*exc.args, exc.filename) from exc
        self.add_bank(NativeBank._from_handle(path.name, str(path), handle))

    @staticmethod
    def _parse_sources(
        sources: Mapping[str, DataSource],
        *,
        prefetch: dict[str, tuple[PrefetchRef, ...]] | None = None,
    ) -> list[_native.Bank]:
        """直接映射不分配 Python 图，也不需要额外遍历媒体。"""
        handles = [_parse(data, name) for name, data in sources.items()]
        if prefetch is not None:
            prefetch.update(
                (name, _prefetch(handle))
                for name, handle in zip(sources, handles, strict=True)
            )
        return handles
