"""BIN 与 WPK 共用的完整性报告。"""

from dataclasses import dataclass
from os import PathLike


@dataclass(frozen=True, slots=True)
class ParseDiagnostic:
    source: str
    offset: int
    reason: str


class Integrity:
    """严格解析遇错抛异常，显式容错时保留同一组诊断信息。"""

    def __init__(self, data, *, strict: bool = True, source: str | None = None):
        stream = getattr(data, "buffer", data)
        name = (
            data
            if isinstance(data, (str, PathLike))
            else getattr(stream, "source", None) or getattr(stream, "name", None)
        )
        self.source = str(source or name or f"<{type(stream).__name__}>")
        self.strict = strict
        self.diagnostics: list[ParseDiagnostic] = []
        super().__init__(data)

    @property
    def complete(self) -> bool:
        return not self.diagnostics

    def _report(self, offset: int, reason: str, error_type=None):
        diagnostic = ParseDiagnostic(self.source, offset, reason)
        if self.strict:
            error = (error_type or self.format_error)(
                f"{self.source} @ {offset}: {reason}"
            )
            error.diagnostic = diagnostic
            raise error
        self.diagnostics.append(diagnostic)
