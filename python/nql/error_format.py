from __future__ import annotations

from nql.errors import NqlError
from nql.span import Span

EMPTY_SPAN_NOTE = " (empty span)"


def format_error(error: NqlError, source: str) -> str:
    """The error message followed by the source with the error's span
    underlined. Shown to users (playground) and snapshotted in tests."""
    return f"{error}\n\n{format_snippet(error.span, source)}"


def format_snippet(span: Span, source: str) -> str:
    """Quote `source` with a line-number gutter and underline `span` with `^`.

    The underline is a lossless encoding of the span, so it can be checked by
    eye without listing offsets: offsets count characters, the underline on
    each line covers exactly the span's characters on that line, a newline
    inside the span is marked by a `^` one column past the line's last
    character, and a zero-width span is a single `^` at its position followed
    by EMPTY_SPAN_NOTE. Tabs are displayed as one space so columns stay
    aligned."""
    source_lines = source.split("\n")
    width = len(str(len(source_lines)))
    gutter = " " * width
    lines: list[str] = []
    line_start = 0
    for number, text in enumerate(source_lines, start=1):
        line_end = line_start + len(text)  # offset of this line's newline
        lines.append(f"{number:>{width}} | {text.replace('\t', ' ')}".rstrip())
        if span.start == span.end:
            # Each offset lies in exactly one line's [line_start, line_end].
            if line_start <= span.start <= line_end:
                lines.append(f"{gutter} | {' ' * (span.start - line_start)}^{EMPTY_SPAN_NOTE}")
        else:
            lo = max(span.start, line_start)
            hi = min(span.end, line_end + 1)  # + 1: the newline belongs to this line
            if lo < hi:
                lines.append(f"{gutter} | {' ' * (lo - line_start)}{'^' * (hi - lo)}")
        line_start = line_end + 1
    return "\n".join(lines)
