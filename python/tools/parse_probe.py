"""Parse queries and print Python's `ast:` / `parse error:` section of each.

Reads queries on stdin, one JSON string per line, and prints one JSON line per
query: `{"section": "ast" | "parse error", "text": ...}` with the section's
text as `describe` writes it, without the header, the indent and final line
breaks. `nql-conformance parse-probe` in the Rust spike reads and writes the
same formats.
"""

import json
import sys
from typing import TypedDict

from nql.error_format import format_error
from nql.errors import ParseError
from nql.planner.ast_format import format_ast
from nql.planner.parser import Parser


class Outcome(TypedDict):
    section: str
    text: str


def outcome(parser: Parser, source: str) -> Outcome:
    """Python's section for `source`, or `crash` where the parser raises
    anything but a `ParseError`."""
    try:
        text = format_ast(parser.parse(source))
        section = "ast"
    except ParseError as error:
        text = format_error(error, source)
        section = "parse error"
    except RecursionError:
        text = "RecursionError"
        section = "crash"
    except Exception as error:  # a crash of the Python parser
        text = f"{type(error).__name__}: {error}"
        section = "crash"
    return {"section": section, "text": text.rstrip("\n")}


def main() -> None:
    parser = Parser()
    for line in sys.stdin:
        if not line.strip():
            continue
        print(json.dumps(outcome(parser, json.loads(line)), ensure_ascii=False))


if __name__ == "__main__":
    main()
