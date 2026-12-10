"""Parse queries and print Python's `ast:` / `parse error:` section of each.

Reads queries on stdin, one JSON string per line, and prints one JSON line per
query: `{"section": "ast" | "parse error", "text": ...}` with the section's
text as `describe` writes it (indented by two spaces, without the header).
`nql parse-probe` in the Rust spike reads and writes the same formats.
"""

import json
import sys
import textwrap

from nql.error_format import format_error
from nql.errors import ParseError
from nql.planner.ast_format import format_ast
from nql.planner.parser import Parser


def main() -> None:
    parser = Parser()
    for line in sys.stdin:
        if not line.strip():
            continue
        source = json.loads(line)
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
        indented = textwrap.indent(text.rstrip("\n"), "  ")
        print(json.dumps({"section": section, "text": indented}, ensure_ascii=False))


if __name__ == "__main__":
    main()
