import pytest

from nql.error_format import EMPTY_SPAN_NOTE, format_snippet
from nql.span import Span

SOURCES = ["", "x", "abc", "\n", "a\nb", "ab\n\ncd\n", "a\tb\nc", "\n\nx\n"]


def decode_snippet(snippet: str, source: str) -> Span:
    """Recover the span from the underline alone (plus the source's line
    lengths), proving the snippet is a lossless rendering of the span."""
    line_lengths = [len(line) for line in source.split("\n")]
    rows = snippet.split("\n")
    marks: list[tuple[int, int]] = []  # (offset of first ^, offset past last ^)
    line_start = 0
    line_index = -1
    for row in rows:
        gutter, _, rest = row.partition(" |")
        body = rest[1:]  # drop the space after "|" (absent on an empty source row)
        if gutter.strip():
            # A source row: advance to that line.
            line_index = int(gutter) - 1
            line_start = sum(n + 1 for n in line_lengths[:line_index])
            continue
        if body.endswith(EMPTY_SPAN_NOTE):
            column = body.index("^")
            return Span(line_start + column, line_start + column)
        first = body.index("^")
        last = body.rindex("^")
        marks.append((line_start + first, line_start + last + 1))
    return Span(marks[0][0], marks[-1][1])


@pytest.mark.parametrize("source", SOURCES)
def test_snippet_is_lossless(source: str) -> None:
    for start in range(len(source) + 1):
        for end in range(start, len(source) + 1):
            span = Span(start, end)
            assert decode_snippet(format_snippet(span, source), source) == span


def test_snippet_shape() -> None:
    assert format_snippet(Span(1, 4), "ab\ncd") == "\n".join(
        [
            "1 | ab",
            "  |  ^^",
            "2 | cd",
            "  | ^",
        ]
    )
