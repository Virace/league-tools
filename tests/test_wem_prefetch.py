"""国服 16.24 预加载故障的缩减输入。只验证声明、媒体边界和候选关系。"""

import struct
from io import BytesIO

from league_tools import WPK, compare_wem, inspect_wem, match_wem


def _wem(digest: bytes, audio: bytes) -> bytes:
    """把 hash 放在不同于 Map22 样本的偏移，确保使用分块边界。"""
    body = b"WAVEfmt " + struct.pack("<I", 16) + bytes(16)
    body += b"hash" + struct.pack("<I", len(digest)) + digest
    body += b"data" + struct.pack("<I", len(audio)) + audio
    return b"RIFF" + struct.pack("<I", len(body)) + body


def test_only_identical_original_prefix_is_exact() -> None:
    full = _wem(bytes(16), b"abcdef")
    fragment = full[:-3]
    assert inspect_wem(fragment).status == "short"
    assert inspect_wem(full[:12], length=len(full)).status == "complete"
    assert inspect_wem(full[:11]).status == "unknown"
    assert inspect_wem(full + b"x").status == "overlong"
    assert compare_wem(fragment, full) == "exact"
    assert compare_wem(fragment, full + b"x") == "length_mismatch"
    assert compare_wem(fragment, fragment[:-1], length=len(full)) == "unknown"
    assert compare_wem(fragment, _wem(b"X" * 16, b"abcdef")) == "hash_only"
    assert compare_wem(fragment, _wem(b"X" * 16, b"abZdef")) == "different"
    assert not match_wem(7, fragment, {}).matches


def test_same_id_preserves_physical_matches_and_limits_reads() -> None:
    """同号的两份完整前缀都要保留。长度不符时不读取该候选的正文。"""
    full = _wem(bytes(16), b"abcdef")
    fragment = full[:-3]
    # r3d2 的三条目录记录都指向 7.wem，描述符各占 22 字节。
    table = struct.pack("<4sII3I", b"r3d2", 1, 3, 24, 46, 68)
    entries = (full, full[:-1], full)
    offset = 90
    for data in entries:
        table += struct.pack("<III", offset, len(data), 5) + "7.wem".encode("utf-16le")
        offset += len(data)

    class Source(BytesIO):
        read_bytes = 0

        def read(self, size: int = -1) -> bytes:
            data = super().read(size)
            self.read_bytes += len(data)
            return data

    stream = Source(table + b"".join(entries))
    with WPK(stream) as archive:
        before = stream.read_bytes
        result = match_wem(7, fragment, {"music": archive})
        assert [c.status for c in result.candidates] == [
            "exact",
            "length_mismatch",
            "exact",
        ]
        assert [c.record for c in result.matches] == [
            archive.files[0],
            archive.files[2],
        ]
        assert stream.read_bytes - before == 2 * len(fragment)
        assert all(record.data is None for record in archive.files)
        assert archive.read_wem(result.matches[1].record) == full
