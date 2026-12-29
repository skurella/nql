"""Differential test of the Rust port against Python on the queries
`querydiff.py` generates, comparing each query's whole outcome.

Run from `python/` after `cargo build --release -p nql-conformance` in `rust/`:

    uv run python tools/rust_diff.py [--generated N --numeric M --seed S]
        [--literals querydiff|i64-max]

Python (authoritative) runs in two processes; `nql-conformance outcomes` runs
the same queries in Rust. The queries are made twice (`--literals` picks one):
with querydiff's numeric literals, and with the literal beyond a float (`1`
followed by 400 zeros) replaced by the largest 64-bit int, so that arithmetic
near the range's end is exercised.

Each query falls in a bucket: identical (after the literal rule on Python's
plan text), a departure of `rust/SPIKE.md`, or unexplained. A departure is
accepted only if both sides' outcomes are what it produces:

- **The 64-bit oracle.** Python runs with its scalar kernels and aggregates'
  folds wrapped, and with the parser's int literal wrapped, so a query that
  touches an int outside the signed 64-bit range is flagged. A query with such
  a literal must be Rust's parse error for it. A query with such arithmetic
  must have the same type, plan, hovers and graph, and Rust's value must be
  `integer overflow`.
- **Parse differences.** Both parsers' sections are asked for and judged by
  `parse_diff.py`'s two-sided rules; each side's outcome must be that section.
  Where Rust reads a keyword as a name and goes on, its whole outcome must be
  Python's for the query with an ordinary name there.

A Rust crash or timeout is never a departure. The report is written to
`rust/target/querydiff/`, and the exit status is 1 if anything is unexplained.
"""

# pyright: reportPrivateUsage=false
from __future__ import annotations

import argparse
import json
import re
import signal
import subprocess
import sys
import time
from collections import defaultdict
from collections.abc import Callable
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path
from typing import Any, cast

from tools import parse_diff, querydiff
from tools.parse_probe import Outcome as Parse

OUT_DIR = parse_diff.ROOT / "rust/target/querydiff"

I64_MIN, I64_MAX = -(2**63), 2**63 - 1
# The literal of querydiff's numeric generator that no float holds.
BEYOND_FLOAT = "1" + "0" * 400
EXAMPLES = 5
WORKERS = 2

# What querydiff's `outcome` records.
type Outcome = list[Any]

# The bucket of equal outcomes, and the start of every unexplained one.
IDENTICAL = "identical"
UNEXPLAINED = "unexplained: "

OVERFLOW = "run-time error: integer overflow"
# Python's message where an int is too large to convert to a float.
TOO_LARGE = "run-time error: operand or result too large for a float"
BIG_INT = "int literal beyond 64 bits (decision 7)"

# --- The 64-bit oracle --------------------------------------------------------

# What the oracle saw in the current query: "literal" and/or "arithmetic".
FLAGS: set[str] = set()


def out_of_range(value: Any) -> bool:
    """Whether `value`, or an element of it, is an int outside 64 bits."""
    if isinstance(value, bool):
        return False
    if isinstance(value, int):
        return not (I64_MIN <= value <= I64_MAX)
    if isinstance(value, list):
        return any(out_of_range(item) for item in cast(list[Any], value))
    return False


def _flagging(apply: Callable[..., Any]) -> Callable[..., Any]:
    """`apply`, flagging a call with an operand or a result beyond 64 bits."""

    def wrapped(*operands: Any) -> Any:
        if any(out_of_range(operand) for operand in operands):
            FLAGS.add("arithmetic")
        result = apply(*operands)
        if out_of_range(result):
            FLAGS.add("arithmetic")
        return result

    return wrapped


def install_oracle() -> None:
    """Wraps the scalar kernels, the folds and the parser's int literal, in
    this process, which must not have built a parser or a plan yet."""
    from nql.functions import default_catalog
    from nql.functions.declarations import ScalarAggregateFunction
    from nql.planner import parser as parser_module

    # Operators, and aggregates declared by signatures: a fold takes the whole
    # list and its result is checked, so `sum` is flagged by its result, as
    # Rust checks only the final sum (decision 16).
    signatures: list[Any] = []
    for function in default_catalog.SCALAR_FUNCTIONS.values():
        signatures.extend(function.signatures)
    for function in default_catalog.LIST_FUNCTIONS.values():
        if isinstance(function, ScalarAggregateFunction):
            signatures.extend(function.signatures)
    for signature in signatures:
        object.__setattr__(signature, "apply", _flagging(signature.apply))

    transformer: Any = parser_module._Transformer
    original = transformer.int_literal

    def int_literal(self: Any, children: Any) -> Any:
        literal = original(self, children)
        if out_of_range(literal.value):
            FLAGS.add("literal")
        return literal

    transformer.int_literal = int_literal


def _worker_start() -> None:
    install_oracle()
    signal.signal(signal.SIGALRM, querydiff._alarm)


# A query's Python outcome, with the query and the oracle's flags.
type Row = tuple[querydiff.Catalog, str, Outcome, list[str]]


def guarded(to_run: querydiff.Query) -> Row:
    """Python's outcome for one query, and the oracle's flags."""
    catalog, query = to_run
    FLAGS.clear()
    signal.alarm(querydiff.TIMEOUT_SECONDS)
    try:
        result = querydiff.outcome(catalog, query)
    except querydiff._Timeout:
        result = ["timeout"]
    except Exception as error:
        result = ["crash", f"{type(error).__name__}: {error}"[:500]]
    finally:
        signal.alarm(0)
    return catalog, query, result, sorted(FLAGS)


# --- Departure rules ----------------------------------------------------------


def literal_rule(plan: str) -> str:
    """Python's plan text with each literal's and scan key's `repr` written as
    NQL writes it, as `nql-conformance`'s `departures.rs` does."""
    out: list[str] = []
    for line in plan.split("\n"):
        if m := re.match(r"^(%\d+ = literal )(True|False|['\"].*?)( : [^:]*)$", line):
            # `parse_diff`'s rule takes an AST line, which ends in a span.
            written = parse_diff.literal_rule(f"literal {m.group(2)} @0:0")
            line = m.group(1) + written.removeprefix("literal ").removesuffix(" @0:0") + m.group(3)
        if m := re.match(r"^(%\d+ = scan )'([^'\\]*)'( : .*)$", line):
            line = f'{m.group(1)}"{m.group(2)}"{m.group(3)}'
        out.append(line)
    return "\n".join(out)


def expected(py: Outcome) -> Outcome:
    """What Rust gives where it matches Python's `py`."""
    if py[0] != "ok":
        return py
    kind, type_text, plan, hovers, graph, value = py
    return [kind, type_text, literal_rule(plan), hovers, graph, value]


def differing(a: Outcome, b: Outcome) -> str:
    return ", ".join(querydiff.differing_parts(a, b))


def with_keywords(result: Outcome, keywords: dict[str, str]) -> Outcome:
    """`result` with each name of `keywords` written as its keyword."""
    text = json.dumps(result)
    for name, keyword in keywords.items():
        text = text.replace(name, keyword)
    return json.loads(text)


# --- Bucketing ----------------------------------------------------------------


def needs_parses(py: Outcome, rs: Outcome) -> bool:
    """Whether judging the difference takes both parsers' sections."""
    if expected(py) == rs:
        return False
    if rs[0] == "parse":
        return True
    return py[0] in ("parse", "crash")


def parse_is(result: Outcome, parse: Parse) -> bool:
    """Whether the outcome `result` is what the parser's section `parse` leads
    to."""
    match result[0]:
        case "parse":
            return parse == {"section": "parse error", "text": result[1].rstrip("\n")}
        case "crash":
            return True
        case _:
            return parse["section"] == "ast"


def parse_bucket(
    query: str,
    py: Outcome,
    flags: list[str],
    rs: Outcome,
    parses: tuple[Parse, Parse],
    run_python: Callable[[str], Outcome],
) -> str:
    """The bucket of a difference that starts in the parsers."""
    py_parse, rs_parse = parses
    kinds = f"{py[0]} -> {rs[0]}"
    if not parse_is(py, py_parse):
        return f"{UNEXPLAINED}{kinds}, python's outcome is not its parse"
    if not parse_is(rs, rs_parse):
        return f"{UNEXPLAINED}{kinds}, rust's outcome is not its parse"
    category = parse_diff.classify(query, py_parse, rs_parse)
    if category is None:
        return f"{UNEXPLAINED}{kinds}"
    if category == BIG_INT:
        if "literal" not in flags:
            return f"{UNEXPLAINED}{kinds}, a big literal the oracle did not see"
        return f"{BIG_INT} (explained)"
    if rs[0] != "parse":
        # Rust reads a keyword as a name and goes on.
        renamed = parse_diff.with_names_for_keywords(query, py_parse)
        if renamed is None:
            return f"{UNEXPLAINED}{kinds}, {category}"
        wanted = with_keywords(expected(run_python(renamed.query)), renamed.keywords)
        if wanted != rs:
            return f"{UNEXPLAINED}{kinds}, {category}, not the renamed query's outcome"
    return f"parse: {category} (explained)"


def overflow_bucket(py: Outcome, rs: Outcome) -> str:
    """The bucket of a difference on a query with arithmetic beyond 64 bits."""
    if py[0] != "ok" or rs[0] != "ok":
        return f"{UNEXPLAINED}64-bit arithmetic, {py[0]} -> {rs[0]}"
    wanted = expected(py)
    if wanted[:-1] != rs[:-1]:
        return f"{UNEXPLAINED}64-bit arithmetic, ok differing {differing(wanted, rs)}"
    value = py[-1]
    if rs[-1] != OVERFLOW:
        return f"{UNEXPLAINED}64-bit arithmetic, rust's value is no overflow"
    # Python's ints do not overflow, so another run-time error is the only one
    # it has; which of two errors is raised is the implementation's choice.
    if value != TOO_LARGE and value.startswith("run-time error: "):
        return "64-bit: another error in Python, overflow in Rust (explained)"
    return "64-bit: integer overflow (explained)"


def bucket(
    query: str,
    py: Outcome,
    flags: list[str],
    rs: Outcome,
    parses: tuple[Parse, Parse] | None,
    run_python: Callable[[str], Outcome],
) -> str:
    """The bucket of one query: `py` with the oracle's `flags`, and `rs`.
    `parses` are both parsers' sections where `needs_parses`, and `run_python`
    gives Python's outcome for another query on the same catalog."""
    if rs[0] in ("crash", "timeout"):
        return f"{UNEXPLAINED}rust {rs[0]}"
    if py[0] == "timeout":
        return f"{UNEXPLAINED}python timeout"
    if "literal" in flags and rs[0] != "parse":
        return f"{UNEXPLAINED}a literal beyond 64 bits, rust {rs[0]}"
    wanted = expected(py)
    if wanted == rs:
        return IDENTICAL
    if parses is not None:
        return parse_bucket(query, py, flags, rs, parses, run_python)
    if "arithmetic" in flags:
        return overflow_bucket(py, rs)
    if py[0] == rs[0] == "ok":
        return f"{UNEXPLAINED}ok differing {differing(wanted, rs)}"
    return f"{UNEXPLAINED}{py[0]} -> {rs[0]}"


# --- Running ------------------------------------------------------------------


def run_python(queries: list[querydiff.Query]) -> list[Row]:
    with ProcessPoolExecutor(WORKERS, initializer=_worker_start) as pool:
        return list(pool.map(guarded, queries, chunksize=50))


def run_rust(queries: list[querydiff.Query], directory: Path) -> list[Any]:
    queries_path = directory / "queries.json"
    queries_path.write_text(json.dumps(queries))
    path = directory / "rust.json"
    subprocess.run([str(parse_diff.RUST_BIN), "outcomes", str(queries_path), str(path)], check=True)
    return json.loads(path.read_text())


def parse_sections(queries: list[str]) -> dict[str, tuple[Parse, Parse]]:
    """Each query's section from Python's parser and from Rust's."""
    python = parse_diff.probe(
        [sys.executable, "-m", "tools.parse_probe"], parse_diff.PYTHON_DIR, queries
    )
    rust = parse_diff.probe([str(parse_diff.RUST_BIN), "parse-probe"], parse_diff.ROOT, queries)
    return dict(zip(queries, zip(python, rust, strict=True), strict=True))


def compare(rows: list[Row], rust: list[Any]) -> dict[str, list[dict[str, Any]]]:
    """The queries of each bucket."""
    results: list[Outcome] = []
    for (catalog, query, _, _), (rust_catalog, rust_query, rs) in zip(rows, rust, strict=True):
        assert (catalog, query) == (rust_catalog, rust_query), (query, rust_query)
        results.append(rs)
    to_parse = [
        query for (_, query, py, _), rs in zip(rows, results, strict=True) if needs_parses(py, rs)
    ]
    parses = parse_sections(list(dict.fromkeys(to_parse)))

    buckets: dict[str, list[dict[str, Any]]] = defaultdict(list)
    for (catalog, query, py, flags), rs in zip(rows, results, strict=True):

        def on_this_catalog(other: str, catalog: querydiff.Catalog = catalog) -> Outcome:
            return querydiff.outcome(catalog, other)

        key = bucket(
            query,
            py,
            flags,
            rs,
            parses[query] if needs_parses(py, rs) else None,
            on_this_catalog,
        )
        buckets[key].append(
            {"catalog": catalog, "query": query, "python": py, "rust": rs, "flags": flags}
        )
    return dict(sorted(buckets.items()))


def print_report(buckets: dict[str, list[dict[str, Any]]], label: str) -> None:
    total = sum(len(items) for items in buckets.values())
    print(f"\n=== {label}: {total} queries ===")
    for key, items in buckets.items():
        print(f"{len(items):7d}  {key}")
    for key, items in buckets.items():
        if not key.startswith(UNEXPLAINED):
            continue
        print(f"\n--- {key}: {len(items)}")
        for item in items[:EXAMPLES]:
            print(f"  [{item['catalog']}] {item['query']!r}")
            print(f"    python: {querydiff.short(item['python'])}")
            print(f"    rust:   {querydiff.short(item['rust'])}")


def run(generated: int, numeric: int, seed: int, literals: str) -> bool:
    """Compares one set of queries; whether everything is explained."""
    # The queries, with the literal no float holds replaced for `i64-max`.
    if literals == "i64-max":
        index = [text for text, _ in querydiff.NUMERIC_LITERALS].index(BEYOND_FLOAT)
        querydiff.NUMERIC_LITERALS[index] = (str(I64_MAX), "int")
    queries = querydiff.all_queries(generated, numeric, seed, True)
    label = f"g{generated}-n{numeric}-s{seed}-{literals}"
    directory = OUT_DIR / label
    directory.mkdir(parents=True, exist_ok=True)

    # Both sides, timed.
    started = time.monotonic()
    rows = run_python(queries)
    print(f"Python: {len(queries)} queries in {time.monotonic() - started:.0f} s", flush=True)
    started = time.monotonic()
    rust = run_rust(queries, directory)
    print(f"Rust: {len(queries)} queries in {time.monotonic() - started:.0f} s", flush=True)

    buckets = compare(rows, rust)
    print_report(buckets, label)
    report = directory / "report.json"
    report.write_text(json.dumps(buckets, indent=1))
    print(f"\nReport: {report}")
    return not any(key.startswith(UNEXPLAINED) for key in buckets)


def main() -> None:
    parser = argparse.ArgumentParser(description="Compare Rust's outcomes with Python's.")
    parser.add_argument("--generated", type=int, default=5000)
    parser.add_argument("--numeric", type=int, default=2000)
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--literals", choices=["querydiff", "i64-max"], default="querydiff")
    args = parser.parse_args()

    parse_diff.check_binary()
    if not run(args.generated, args.numeric, args.seed, args.literals):
        sys.exit(1)


if __name__ == "__main__":
    main()
