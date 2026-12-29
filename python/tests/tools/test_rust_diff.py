"""`bucket` on real differences and on fabricated outcomes of the Rust side.

The Python side of each case is what Python gives now, without the oracle,
whose flags the case states; the Rust side is what `nql-conformance outcomes`
writes, or what a broken port might.
"""

import json

import pytest

from tools import querydiff
from tools.parse_probe import Outcome as Parse
from tools.parse_probe import outcome as python_parse
from tools.rust_diff import (
    BIG_INT,
    IDENTICAL,
    OVERFLOW,
    UNEXPLAINED,
    Outcome,
    bucket,
    expected,
    needs_parses,
    run_python,
)

MAX = "9223372036854775807"
BIG = "9223372036854775808"


def on_university(query: str) -> Outcome:
    return querydiff.outcome("university", query)


def on_casts(query: str) -> Outcome:
    return querydiff.outcome("casts", query)


def like(py: Outcome, **changes: str) -> Outcome:
    """What Rust gives where it matches `py`, with the parts in `changes`
    replaced."""
    result = list(expected(py))
    for part, text in changes.items():
        result[querydiff.OK_PARTS.index(part)] = text
    return result


def judged(query: str, py: Outcome, rs: Outcome, flags: list[str]) -> str:
    assert not needs_parses(py, rs)
    return bucket(query, py, flags, rs, None, on_university)


# --- Without a parse difference -----------------------------------------------


def test_the_literal_rule_alone_is_identical() -> None:
    query = '{a: "x", b: true, c: students.name}'
    py = on_university(query)
    rs = like(py)

    assert rs != py
    assert judged(query, py, rs, []) == IDENTICAL


@pytest.mark.parametrize("part", [pytest.param(part, id=part) for part in querydiff.OK_PARTS[1:]])
def test_any_changed_part_is_unexplained(part: str) -> None:
    py = on_university("1 + 2")

    assert judged("1 + 2", py, like(py, **{part: "other"}), []).startswith(UNEXPLAINED)


def test_values_are_compared_exactly() -> None:
    py = on_university("2.0")

    assert judged("2.0", py, like(py, value="2"), []).startswith(UNEXPLAINED)


@pytest.mark.parametrize(
    "rs",
    [
        pytest.param(["crash", "panic: index out of bounds"], id="panic"),
        pytest.param(["timeout"], id="timeout"),
    ],
)
def test_a_rust_crash_is_never_explained(rs: Outcome) -> None:
    query = f"{MAX} + 1"
    py = on_university(query)

    assert bucket(query, py, ["arithmetic", "literal"], rs, None, on_university) == (
        f"{UNEXPLAINED}rust {rs[0]}"
    )


@pytest.mark.parametrize(
    ("query", "category"),
    [
        pytest.param(f"{MAX} + 1", "64-bit: integer overflow (explained)", id="overflow"),
        pytest.param(
            f"[{MAX} + 1, 1 // 0]",
            "64-bit: another error in Python, overflow in Rust (explained)",
            id="another error",
        ),
    ],
)
def test_arithmetic_beyond_64_bits_may_only_overflow(query: str, category: str) -> None:
    py = on_university(query)

    assert judged(query, py, like(py, value=OVERFLOW), ["arithmetic"]) == category


@pytest.mark.parametrize(
    ("rs_changes", "flags"),
    [
        pytest.param({"value": "-9223372036854775808"}, ["arithmetic"], id="wrapped around"),
        pytest.param({"value": OVERFLOW, "type": "float"}, ["arithmetic"], id="another type"),
        pytest.param({"value": OVERFLOW, "plan": "%0"}, ["arithmetic"], id="another plan"),
        pytest.param({"value": OVERFLOW}, [], id="not flagged"),
    ],
)
def test_a_fabricated_overflow_is_unexplained(rs_changes: dict[str, str], flags: list[str]) -> None:
    query = f"{MAX} + 1"
    py = on_university(query)

    assert judged(query, py, like(py, **rs_changes), flags).startswith(UNEXPLAINED)


def test_arithmetic_that_rust_rejects_is_unexplained() -> None:
    query = f"{MAX} + 1"
    py = on_university(query)

    assert judged(query, py, ["error", "no"], ["arithmetic"]).startswith(UNEXPLAINED)


# --- Parse differences --------------------------------------------------------


def parsed(section: str, text: str) -> Parse:
    return {"section": section, "text": text}


def judged_parse(query: str, rs: Outcome, rs_parse: Parse, flags: list[str]) -> str:
    py = on_university(query)
    assert needs_parses(py, rs)
    parses = (python_parse(querydiff.parser(), query), rs_parse)
    return bucket(query, py, flags, rs, parses, on_university)


def rust_error(text: str) -> tuple[Outcome, Parse]:
    return ["parse", text], parsed("parse error", text)


ARROW = "unexpected token '=>' at line 1, column 3\n\n1 | a => b\n  |   ^^"
BIG_ERROR = f"integer literal out of range\n\n1 | {BIG}\n  | {'^' * len(BIG)}"
TRUE_AST = 'struct @0:9\n  named_field "true" @1:8\n    literal 1 @7:8'


def test_a_recorded_parse_departure_is_explained() -> None:
    rs, rs_parse = rust_error(ARROW)

    assert judged_parse("a => b", rs, rs_parse, []) == (
        "parse: => one token (decision 3) (explained)"
    )


def test_a_parse_error_elsewhere_is_unexplained() -> None:
    rs, rs_parse = rust_error("unexpected token 'b' at line 1, column 6")

    assert judged_parse("a => b", rs, rs_parse, []).startswith(UNEXPLAINED)


def test_an_outcome_that_is_not_rusts_parse_is_unexplained() -> None:
    rs_parse = parsed("parse error", ARROW)

    assert judged_parse("a => b", ["parse", "another"], rs_parse, []).startswith(UNEXPLAINED)


def test_a_big_literal_is_rusts_parse_error() -> None:
    rs, rs_parse = rust_error(BIG_ERROR)

    assert judged_parse(BIG, rs, rs_parse, ["literal"]) == f"{BIG_INT} (explained)"


@pytest.mark.parametrize(
    ("rs", "rs_parse", "flags"),
    [
        pytest.param(*rust_error(BIG_ERROR), [], id="not flagged"),
        pytest.param(*rust_error("integer literal out of range"), ["literal"], id="no span"),
    ],
)
def test_a_fabricated_big_literal_error_is_unexplained(
    rs: Outcome, rs_parse: Parse, flags: list[str]
) -> None:
    assert judged_parse(BIG, rs, rs_parse, flags).startswith(UNEXPLAINED)


def test_a_big_literal_rust_runs_is_unexplained() -> None:
    py = on_university(BIG)

    assert judged(BIG, py, like(py), ["literal"]).startswith(UNEXPLAINED)


def test_a_keyword_name_gives_the_outcome_of_an_ordinary_name() -> None:
    renamed = on_university("{zzz0: 1}")
    rs: Outcome = json.loads(json.dumps(expected(renamed)).replace("zzz0", "true"))
    rs_parse = parsed("ast", TRUE_AST)

    assert judged_parse("{true: 1}", rs, rs_parse, []) == (
        "parse: keyword before ':' (decision 3) (explained)"
    )

    rs[5] = "{'true': 2}"
    assert judged_parse("{true: 1}", rs, rs_parse, []).startswith(UNEXPLAINED)


# --- The oracle ---------------------------------------------------------------


@pytest.mark.parametrize(
    ("query", "flags"),
    [
        pytest.param("1 + 1", [], id="in range"),
        pytest.param(f"{MAX} + 1", ["arithmetic"], id="result"),
        pytest.param(f"-(-{MAX} - 1)", ["arithmetic"], id="negation"),
        pytest.param(f"sum([{MAX}, 1])", ["arithmetic"], id="sum"),
        pytest.param(f"sum([{MAX}, 1, -1])", [], id="sum back in range"),
        pytest.param(BIG, ["literal"], id="literal"),
    ],
)
def test_the_oracle_flags_ints_beyond_64_bits(query: str, flags: list[str]) -> None:
    # In a worker process, so this process's kernels stay as they are.
    [(_, _, _, found)] = run_python([("casts", query)])

    assert found == flags
    assert on_casts("1 + 1")[5] == "2"
