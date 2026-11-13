from __future__ import annotations

from nql.errors import NqlError


def format_error(error: NqlError, source: str) -> str:
    """Render an error with its span: the error class and message, the span's
    offsets and covered text, then the source lines it touches with the span
    underlined, so attribution can be checked by eye.

    A zero-width span (e.g. end of input) gets a single caret at its position."""
    span = error.span
    lines = [
        f"{type(error).__name__}: {error}",
        f"span: {span!r} {source[span.start : span.end]!r}",
        "",
    ]

    source_lines = source.split("\n")
    width = len(str(len(source_lines)))
    line_start = 0
    marked = False
    for number, text in enumerate(source_lines, start=1):
        line_end = line_start + len(text)
        lines.append(f"{number:>{width}} | {text}".rstrip())
        if span.start == span.end:
            # Zero width: mark the first line containing the position (which may
            # sit one past the line's last character).
            if not marked and line_start <= span.start <= line_end:
                lines.append(f"{'':>{width}} | {' ' * (span.start - line_start)}^")
                marked = True
        else:
            lo = max(span.start, line_start)
            hi = min(span.end, line_end)
            if lo < hi:
                lines.append(f"{'':>{width}} | {' ' * (lo - line_start)}{'^' * (hi - lo)}")
        line_start = line_end + 1  # skip the newline
    return "\n".join(lines)
