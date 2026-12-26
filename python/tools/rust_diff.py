"""Differential test of the Rust port against Python on the queries
`querydiff.py` generates.

Python (authoritative) runs in-process; `nql outcomes` runs the same
queries in Rust. Python's outcomes are rewritten by the departure rules of
`rust/SPIKE.md` and the two sides are bucketed: identical, an expected
departure, or unexplained. Run from `python/`:

    uv run python tools/rust_diff.py [--generated N --numeric M --seed S]

(after `cd ../rust && cargo build --release -p nql-cli`). Two numeric runs
are made: querydiff's own literals, and with the literal beyond 64 bits
(`1` followed by 400 zeros) replaced by the largest 64-bit int, so that
arithmetic near the range's end is exercised. The report goes to
`rust/target/querydiff/report.json`.

The 64-bit oracle: Python runs with its int kernels wrapped (operators,
and the numeric aggregates over their whole list), and with the parser's
int literal wrapped, so a query that touches an int outside the signed
64-bit range is flagged (a literal at parse time).
"""

# pyright: reportPrivateUsage=false
from __future__ import annotations

import argparse
import ast as pyast
import json
import re
import signal
import subprocess
import sys
from collections import defaultdict
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path
from typing import Any, cast

TOOLS_DIR = Path(__file__).resolve().parent
PYTHON_DIR = TOOLS_DIR.parent
RUST_DIR = PYTHON_DIR.parent / "rust"
OUT_DIR = RUST_DIR / "target" / "querydiff"
RUST_BIN = RUST_DIR / "target" / "release" / "nql"

I64_MIN, I64_MAX = -(2**63), 2**63 - 1
EXAMPLES = 5
WORKERS = 2

# What the oracle saw in the current query: "literal" and/or "arithmetic".
FLAGS: set[str] = set()


def out_of_range(value: Any) -> bool:
    """Whether `value`, or an element of it, is an int outside 64 bits."""
    if isinstance(value, bool):
        return False
    if isinstance(value, int):
        return not (I64_MIN <= value <= I64_MAX)
    if isinstance(value, list):
        return any(out_of_range(v) for v in cast(list[Any], value))
    return False


def _flagging(apply: Any) -> Any:
    """`apply`, flagging a call with an operand or a result beyond 64 bits."""

    def wrapped(*operands: Any) -> Any:
        if any(out_of_range(o) for o in operands):
            FLAGS.add("arithmetic")
        result = apply(*operands)
        if out_of_range(result):
            FLAGS.add("arithmetic")
        return result

    return wrapped


def install_oracle() -> None:
    """Wraps the int kernels, conversions and the parser's int literal, in this
    process."""
    from nql.functions import default_catalog as functions
    from nql.planner import parser as parser_module
    from nql.types import default_catalog as types

    def wrap(declarations: Any) -> None:
        for declaration in declarations:
            object.__setattr__(declaration, "apply", _flagging(declaration.apply))

    for function in functions.SCALAR_FUNCTIONS.values():
        wrap(function.signatures)
    for function in functions.LIST_FUNCTIONS.values():
        # Aggregates declared by signatures (sum, min, max, avg): the whole
        # list is the operand and the fold's result is checked, so `sum`
        # is flagged by its result (SPIKE.md decision 16), not per step.
        signatures = getattr(function, "signatures", None)
        if signatures is not None:
            wrap(signatures)
    wrap(types.TYPE_CATALOG.conversions)

    transformer = parser_module._Transformer
    original = transformer.int_literal

    def int_literal(self: Any, children: Any) -> Any:
        literal = original(self, children)
        if out_of_range(literal.value):
            FLAGS.add("literal")
        return literal

    transformer.int_literal = int_literal


def _worker_start() -> None:
    sys.path.insert(0, str(PYTHON_DIR))
    sys.path.insert(0, str(TOOLS_DIR))
    import querydiff

    install_oracle()
    signal.signal(signal.SIGALRM, querydiff._alarm)


def guarded(to_run: tuple[str, str]) -> tuple[str, str, list[Any], list[str]]:
    """Python's outcome for one query, and the oracle's flags."""
    import querydiff

    catalog, query = to_run
    FLAGS.clear()
    signal.alarm(querydiff.TIMEOUT_SECONDS)
    try:
        result: list[Any] = querydiff.outcome(catalog, query)  # type: ignore[arg-type]
    except querydiff._Timeout:
        result = ["timeout"]
    except Exception as error:
        result = ["crash", f"{type(error).__name__}: {error}"[:500]]
    finally:
        signal.alarm(0)
    return catalog, query, result, sorted(FLAGS)


def run_python(queries: list[tuple[str, str]], path: Path) -> list[Any]:
    if path.exists():
        return json.loads(path.read_text())
    with ProcessPoolExecutor(WORKERS, initializer=_worker_start) as pool:
        rows = [list(r) for r in pool.map(guarded, queries, chunksize=50)]
    path.write_text(json.dumps(rows))
    return rows


def run_rust(queries: list[tuple[str, str]], directory: Path) -> list[Any]:
    path = directory / "rust.json"
    queries_path = directory / "queries.json"
    queries_path.write_text(json.dumps(queries))
    if not path.exists():
        subprocess.run([str(RUST_BIN), "outcomes", str(queries_path), str(path)], check=True)
    return json.loads(path.read_text())


# --- Departure rules ----------------------------------------------------------


def literal_text(text: str) -> str:
    """Python's `repr` of a literal as NQL syntax."""
    if text == "True":
        return "true"
    if text == "False":
        return "false"
    if text[:1] in ("'", '"'):
        try:
            return json.dumps(pyast.literal_eval(text), ensure_ascii=False)
        except Exception:
            return text
    return text


def rule(plan: str) -> str:
    """The literal and scan-key rules, on `literal …` and `scan …` lines."""
    out: list[str] = []
    for line in plan.split("\n"):
        m = re.match(r"^(%\d+ = literal )(.*?)( : [^:]*)$", line)
        m = m or re.match(r"^(%\d+ = literal )(.*)()$", line)
        if m and (m.group(2) in ("True", "False") or m.group(2)[:1] in ("'", '"')):
            line = m.group(1) + literal_text(m.group(2)) + m.group(3)
        m = re.match(r"^(%\d+ = scan )('.*')( : .*)$", line)
        if m:
            line = m.group(1) + '"' + pyast.literal_eval(m.group(2)) + '"' + m.group(3)
        out.append(line)
    return "\n".join(out)


PARTS = ("kind", "type", "plan", "hovers", "graph", "value")
OVERFLOW = "run-time error: integer overflow"


def differing(a: list[Any], b: list[Any]) -> list[str]:
    return [name for name, x, y in zip(PARTS, a, b, strict=False) if x != y]


def location(message: str) -> str:
    m = re.search(r"at line \d+, column \d+", message)
    return m.group(0) if m else "\n".join(message.split("\n")[1:])


def first_line(message: str) -> str:
    return message.split("\n")[0]


KEYWORDS = r"(?:and|or|not|true|false|null|it|by|into)"
DECISION_3 = [
    ("=>", re.compile(r"=>")),
    ("x.5", re.compile(r"\.\d")),
    ("keyword glued", re.compile(r"\d" + KEYWORDS + r"[A-Za-z_]")),
    ("keyword before ':'", re.compile(r"\b" + KEYWORDS + r"\s*:")),
]


def decision_3(query: str) -> str | None:
    for name, pattern in DECISION_3:
        if pattern.search(query):
            return name
    return None


# --- Bucketing ----------------------------------------------------------------


def bucket(catalog: str, query: str, py: list[Any], flags: list[str], rs: list[Any]) -> str:
    if py[0] == "crash" or rs[0] == "crash":
        return f"crash: python {py[0]}, rust {rs[0]}"
    if py[0] == "timeout" or rs[0] == "timeout":
        return f"timeout: python {py[0]}, rust {rs[0]}"
    if py[0] == "ok":
        py = list(py)
        py[2] = rule(py[2])
    if flags:
        return flagged_bucket(query, py, flags, rs)
    if py == rs:
        return "identical"
    if py[0] == "parse" and rs[0] == "parse":
        if location(py[1]) == location(rs[1]):
            return "parse -> parse: same span, different message"
        if (pattern := decision_3(query)) is not None:
            return f"parse -> parse: different span, decision 3 ({pattern})"
        return "parse -> parse: different span (other)"
    if py[0] == "parse" and (pattern := decision_3(query)) is not None:
        return f"parse -> {rs[0]}, decision 3 ({pattern})"
    if py[0] == "ok" and rs[0] == "ok":
        return "ok -> ok differing " + ", ".join(differing(py, rs))
    if py[0] == rs[0]:
        return f"{py[0]} -> {rs[0]}: different message"
    return f"{py[0]} -> {rs[0]}"


def flagged_bucket(query: str, py: list[Any], flags: list[str], rs: list[Any]) -> str:
    """The 64-bit departures, checked as SPIKE.md says."""
    prefix = "64-bit"
    if "literal" in flags:
        if rs[0] == "parse" and "integer literal out of range" in rs[1]:
            return f"{prefix}: literal -> parse error (explained)"
        return f"{prefix}: unexplained, flagged literal, rust {rs[0]}"
    # Arithmetic only.
    if py[0] != "ok" or rs[0] != "ok":
        return f"{prefix}: unexplained, flagged arithmetic, python {py[0]} rust {rs[0]}"
    wrong = [n for n in differing(py, rs) if n != "value"]
    py_value = py[5]
    if py_value.startswith("run-time error:") and "too large for a float" not in py_value:
        if wrong:
            parts = ", ".join(wrong)
            return f"{prefix}: unexplained, other run-time error first, rust differs in {parts}"
        if rs[5] == py_value:
            return "64-bit: other run-time error first, same error (explained)"
        if rs[5] == OVERFLOW:
            # Python's overflow is no error, so the other error is the only
            # one it has; Rust has both and reports the first reached.
            return "64-bit: other run-time error first, rust overflow reached first (explained)"
        return f"{prefix}: unexplained, other run-time error first, rust value {rs[5][:60]}"
    if wrong:
        return f"{prefix}: unexplained, flagged arithmetic, differs in {', '.join(wrong)}"
    if rs[5] == OVERFLOW:
        return f"{prefix}: arithmetic -> integer overflow (explained)"
    if rs[5] == py[5]:
        return f"{prefix}: arithmetic, no visible effect (identical)"
    return f"{prefix}: unexplained, flagged arithmetic, rust value {rs[5][:60]}"


def report(rows: list[Any], rust: list[Any], label: str) -> dict[str, Any]:
    assert len(rows) == len(rust)
    buckets: dict[str, list[dict[str, Any]]] = defaultdict(list)
    for (catalog, query, py, flags), (catalog2, query2, rs) in zip(rows, rust, strict=True):
        assert (catalog, query) == (catalog2, query2), (query, query2)
        key = bucket(catalog, query, py, flags, rs)
        buckets[key].append(
            {"catalog": catalog, "query": query, "python": py, "rust": rs, "flags": flags}
        )
    counts = {k: len(v) for k, v in sorted(buckets.items())}
    print(f"\n=== {label}: {len(rows)} queries ===")
    for key, count in counts.items():
        print(f"{count:7d}  {key}")
    for key, items in sorted(buckets.items()):
        if key == "identical":
            continue
        print(f"\n--- {key}: {len(items)}")
        if any(e in key for e in ("(explained)", "(identical)")):
            continue
        for item in items[:EXAMPLES]:
            print(f"  [{item['catalog']}] {item['query']!r}")
            print(f"    python: {short(item['python'])}")
            print(f"    rust:   {short(item['rust'])}")
    return {
        "label": label,
        "queries": len(rows),
        "counts": counts,
        "examples": {k: v[:EXAMPLES] for k, v in sorted(buckets.items())},
    }


def short(result: list[Any]) -> str:
    match result:
        case ["ok", type_text, *_, value]:
            return f"ok {type_text} = {str(value)[:100]}"
        case [kind, message] if isinstance(message, str):
            return f"{kind}: {message.splitlines()[0][:100] if message else ''}"
        case _:
            return str(result[0])


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--generated", type=int, default=5000)
    parser.add_argument("--numeric", type=int, default=2000)
    parser.add_argument("--seed", type=int, default=1)
    args = parser.parse_args()

    sys.path.insert(0, str(PYTHON_DIR))
    sys.path.insert(0, str(TOOLS_DIR))
    import querydiff

    big = "1" + "0" * 400
    max_literal = "9223372036854775807"
    reports: list[dict[str, Any]] = []
    for variant in ("querydiff literals", "10^400 -> i64 max"):
        index = [i for i, (text, _) in enumerate(querydiff.NUMERIC_LITERALS) if text == big]
        if variant != "querydiff literals":
            assert index, "NUMERIC_LITERALS has no literal beyond a float"
            querydiff.NUMERIC_LITERALS[index[0]] = (max_literal, "int")
        queries = querydiff.all_queries(args.generated, args.numeric, args.seed, True)
        suffix = "literals" if variant == "querydiff literals" else "max"
        tag = f"g{args.generated}-n{args.numeric}-s{args.seed}-{suffix}"
        directory = OUT_DIR / tag
        directory.mkdir(parents=True, exist_ok=True)
        pairs = [(c, q) for c, q in queries]
        print(f"{variant}: {len(pairs)} queries, running Python", flush=True)
        rows = run_python(pairs, directory / "python.json")
        print("running Rust", flush=True)
        rust = run_rust(pairs, directory)
        reports.append(report(rows, rust, f"{variant} ({tag})"))
        (OUT_DIR / "report.json").write_text(json.dumps(reports, indent=1))
    print(f"\nReport: {OUT_DIR / 'report.json'}")


if __name__ == "__main__":
    main()
