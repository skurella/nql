"""`nq`: query a JSON document with NQL, as `jq` does with its own language.

    nq --json orders.json 'orders.id'
    nq --json events.json 'it[(amount::?float ?? 0.0) > 10.0].{id::int}'
    cat events.json | nq 'count(it)'

The document is bound as `it` and as `doc` (docs/2026-11-28
semi-structured.md). A JSON array is a list of dynamic values; anything
else is one dynamic value, whose fields are in scope: a name nothing else
defines falls back to a field of it. `--jsonl` reads one JSON value per
line, as one array.
"""

import argparse
import json
import math
import re
import sys
from typing import NoReturn, TextIO

from nql.catalog import SchemaCatalog
from nql.error_format import format_error
from nql.errors import ExecutionError, NqlError
from nql.exec.executor import Executor
from nql.planner import lqp
from nql.planner.lqp.builder import Builder
from nql.planner.lqp.format import TypeFormatter, format_lqp
from nql.planner.parser import Parser
from nql.types import DynamicType, NqlType
from nql.types.cardinality import Alignment, Axis, CatalogEntry
from nql.values import Value

# The catalog key of the document: not a name a query can write.
_INPUT_KEY = "$input"

# The names of the document: `it`, and `doc` where `it` names something
# else, as inside a struct literal.
_ROOT_NAMES = ("doc", "it")

# A name a query can write (the grammar's IDENT).
_NAME = re.compile(r"[a-zA-Z_][a-zA-Z0-9_]*")

# Words the grammar reserves.
_KEYWORDS = frozenset({"true", "false", "and", "or", "not"})
_USAGE_ERROR = 2
_QUERY_ERROR = 3
_EXECUTION_ERROR = 5


def main(argv: list[str] | None = None) -> int:
    args = _parser().parse_args(argv)
    document = _read_document(args)
    document_type = _document_type(document)
    catalog = SchemaCatalog()
    catalog.register(_INPUT_KEY, document_type, document)
    names = [name for name, _ in [*args.arg, *args.argjson]]
    for name in names:
        if names.count(name) > 1:
            _fail(f"cannot bind {name!r} twice")
    for name, value in args.arg:
        catalog.register(_arg_name(name), NqlType(DynamicType(), optional=False), value)
    for name, text in args.argjson:
        value = _parse_json(text, name)
        if value is None:
            _fail(f"--argjson {name} is null; nq needs a value")
        catalog.register(_arg_name(name), NqlType(DynamicType(), optional=False), value)

    query: str = args.query
    root = lqp.ScanNode(output_type=document_type, key=_INPUT_KEY)
    try:
        plan = Builder(catalog).build(Parser().parse(query), root, _ROOT_NAMES)
    except NqlError as error:
        print(f"nq: {format_error(error, query)}", file=sys.stderr)
        return _QUERY_ERROR

    type_formatter = TypeFormatter()
    if args.plan:
        sys.stdout.write(format_lqp(plan, type_formatter=type_formatter))
        return 0
    if args.type:
        print(type_formatter.format(plan.output_type))
        return 0
    try:
        result = Executor(catalog).execute(plan)
    except ExecutionError as error:
        print(f"nq: {error}", file=sys.stderr)
        return _EXECUTION_ERROR
    try:
        _write(result, sys.stdout, compact=args.compact, raw=args.raw)
    except ValueError as error:
        # Too large a number, or an infinity from arithmetic.
        print(f"nq: the result is not JSON: {error}", file=sys.stderr)
        return _EXECUTION_ERROR
    return 0


def _document_type(document: Value) -> NqlType:
    """The type nq declares for the document, as a catalog declares an
    entry: a JSON array is a list of dynamic values, whose elements may be
    null where one is; anything else is one dynamic value."""
    if isinstance(document, list):
        axis = Axis(Alignment(CatalogEntry(_INPUT_KEY)), optional=False)
        has_null = any(element is None for element in document)
        return NqlType(DynamicType(), (axis,), optional=has_null)
    return NqlType(DynamicType(), optional=False)


def _parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="nq",
        description="Query a JSON document with NQL. The document is bound as `it` and "
        "`doc`, and a name nothing else defines is read as a field of it.",
    )
    parser.add_argument("query", help="the NQL query")
    source = parser.add_mutually_exclusive_group()
    source.add_argument("--json", metavar="FILE", help="a JSON file (default: standard input)")
    source.add_argument(
        "--jsonl", metavar="FILE", help="a file of JSON values, one per line, read as an array"
    )
    parser.add_argument(
        "--arg",
        nargs=2,
        action="append",
        default=[],
        metavar=("NAME", "TEXT"),
        help="bind NAME to the text TEXT, a dynamic value",
    )
    parser.add_argument(
        "--argjson",
        nargs=2,
        action="append",
        default=[],
        metavar=("NAME", "JSON"),
        help="bind NAME to the JSON value JSON, a dynamic value",
    )
    parser.add_argument("-c", "--compact", action="store_true", help="print JSON on one line")
    parser.add_argument(
        "-r",
        "--raw",
        action="store_true",
        help="print text without quotes, and a list one element per line",
    )
    output = parser.add_mutually_exclusive_group()
    output.add_argument(
        "--type", action="store_true", help="print the query's type, not its result"
    )
    output.add_argument(
        "--plan", action="store_true", help="print the query's plan, not its result"
    )
    return parser


def _arg_name(name: str) -> str:
    """`name`, which an --arg or --argjson binds: a name a query can write,
    other than the document's."""
    if not _NAME.fullmatch(name) or name in _ROOT_NAMES or name in _KEYWORDS:
        _fail(f"cannot bind {name!r}: not a name, a keyword, or one of {', '.join(_ROOT_NAMES)}")
    return name


def _read_document(args: argparse.Namespace) -> Value:
    if args.jsonl is not None:
        with _open(args.jsonl) as file:
            return [
                _parse_json(line, f"{args.jsonl}:{number}")
                for number, line in enumerate(file, start=1)
                if line.strip()
            ]
    path = args.json if args.json is not None else "-"
    with _open(path) as file:
        document = _parse_json(file.read(), path)
    if document is None:
        _fail(f"{path} is null; nq needs a value")
    return document


def _open(path: str) -> TextIO:
    if path == "-":
        return sys.stdin
    try:
        return open(path, encoding="utf-8")  # noqa: SIM115 -- closed by the caller's `with`
    except OSError as error:
        _fail(f"cannot read {path}: {error.strerror}")


def _parse_json(text: str, where: str) -> Value:
    try:
        value: Value = json.loads(text, parse_constant=_reject_constant, parse_float=_finite_float)
    except (json.JSONDecodeError, ValueError) as error:
        _fail(f"{where} is not JSON: {error}")
    return value


def _finite_float(text: str) -> float:
    """A JSON number with a fraction or exponent, which must fit a float."""
    number = float(text)
    if math.isinf(number):
        raise ValueError(f"{text} is too large")
    return number


def _reject_constant(constant: str) -> NoReturn:
    """`NaN` and `Infinity`, which Python's JSON reader accepts, are not JSON."""
    raise ValueError(f"{constant} is not a JSON value")


def _fail(message: str) -> NoReturn:
    print(f"nq: {message}", file=sys.stderr)
    sys.exit(_USAGE_ERROR)


def _write(result: Value, out: TextIO, *, compact: bool, raw: bool) -> None:
    if raw and isinstance(result, list):
        for element in result:
            out.write(_format(element, compact=True, raw=True) + "\n")
        return
    out.write(_format(result, compact=compact, raw=raw) + "\n")


def _format(value: Value, *, compact: bool, raw: bool) -> str:
    if raw and isinstance(value, str):
        return value
    if compact:
        return json.dumps(value, ensure_ascii=False, separators=(",", ":"), allow_nan=False)
    return json.dumps(value, ensure_ascii=False, indent=2, allow_nan=False)


if __name__ == "__main__":
    sys.exit(main())
