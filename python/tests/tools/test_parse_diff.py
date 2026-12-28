"""`classify` on real differences and on fabricated outcomes of the Rust side.

The Python side of each case is what Python gives now; the Rust side is text as
`nql-conformance parse-probe` writes it, or as a broken parser might.
"""

import pytest

from nql.planner.parser import Parser
from tools.parse_diff import classify
from tools.parse_probe import Outcome, outcome

PARSER = Parser()


def ast(text: str) -> Outcome:
    return {"section": "ast", "text": text}


def error(text: str) -> Outcome:
    return {"section": "parse error", "text": text}


def panic() -> Outcome:
    return {"section": "panic", "text": "panicked: index out of bounds"}


def classified(query: str, rust: Outcome) -> str | None:
    return classify(query, outcome(PARSER, query), rust)


TRUE_FIELD = 'struct @0:9\n  named_field "true" @1:8\n    literal 1 @7:8'
NOT_AND_OR_FIELDS = (
    'struct @0:15\n  named_field "not" @1:7\n    literal 1 @6:7\n'
    '  named_field "or" @9:14\n    literal 2 @13:14'
)
DEEP = "+".join(["1"] * 257)
TOO_DEEP = f"expression nested too deeply\n\n1 | {DEEP}\n  | {'^' * len(DEEP)}"
BIG = "1 + 99999999999999999999"


@pytest.mark.parametrize(
    ("query", "rust", "category"),
    [
        pytest.param(
            "f(a: 1, b::c)",
            error("unexpected token '::' at line 1, column 10"),
            "`f(a: 1, b::c)`: another unexpected token",
            id="named argument cast",
        ),
        pytest.param(
            "a => b",
            error("unexpected token '=>' at line 1, column 3"),
            "=> one token (decision 3)",
            id="arrow",
        ),
        pytest.param(
            "x.1",
            error("unexpected token '.1' at line 1, column 2"),
            "x.1 token split (decision 3)",
            id="number split",
        ),
        pytest.param(
            "{true: 1}", ast(TRUE_FIELD), "keyword before ':' (decision 3)", id="keyword name"
        ),
        pytest.param(
            "{not: 1, or: 2}",
            ast(NOT_AND_OR_FIELDS),
            "keyword before ':' (decision 3)",
            id="two keyword names",
        ),
        pytest.param(
            "1 ordery",
            error("unexpected token 'ordery' at line 1, column 3"),
            "keyword prefix of a name: `1 andy` (decision 3)",
            id="keyword prefix",
        ),
        pytest.param(
            "f(a: 0, true)",
            error("unexpected token 'true' at line 1, column 9"),
            "keyword where only a name fits (decision 3)",
            id="keyword for name",
        ),
        pytest.param(
            "ab1 and : not ",
            error("unexpected token 'and' at line 1, column 5"),
            "keyword that does not fit before ':' (decision 3)",
            id="keyword then colon",
        ),
        pytest.param(DEEP, error(TOO_DEEP), "depth limit 256 (decision 5)", id="depth"),
        pytest.param(
            '"\\N{EM DASH}"',
            error("unsupported escape \\N{...}"),
            "text escapes (decision 4)",
            id="text escape",
        ),
        pytest.param(
            BIG,
            error(f"integer literal out of range\n\n1 | {BIG}\n  |     {'^' * 20}"),
            "int literal beyond 64 bits (decision 7)",
            id="big int",
        ),
    ],
)
def test_a_recorded_departure_has_its_category(query: str, rust: Outcome, category: str) -> None:
    assert classified(query, rust) == category


@pytest.mark.parametrize(
    ("query", "rust"),
    [
        pytest.param(
            "{true: 1}",
            ast(TRUE_FIELD.replace("literal 1", "literal 2")),
            id="keyword name with another AST",
        ),
        pytest.param("{true: 1}", panic(), id="panic"),
        pytest.param(
            "x + order",
            error("unexpected token 'order' at line 1, column 5"),
            id="Python did not split the name",
        ),
        pytest.param(
            "x::not ]",
            error("unexpected token 'not' at line 1, column 4"),
            id="keyword where more than a name fits",
        ),
        pytest.param('"\\x41"', error("invalid escape in text literal"), id="plain escape"),
        pytest.param("x.a.b", error("expression nested too deeply"), id="shallow"),
        pytest.param(
            BIG,
            error(f"integer literal out of range\n\n1 | {BIG}\n  | ^"),
            id="big int error at another span",
        ),
    ],
)
def test_a_fabricated_outcome_is_not_classified(query: str, rust: Outcome) -> None:
    assert classified(query, rust) is None
