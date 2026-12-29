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


def token_error(query: str, token: str) -> Outcome:
    """Rust's `unexpected token` error at the last `token` of the one-line
    `query`."""
    column = query.rindex(token)
    first = f"unexpected token '{token}' at line 1, column {column + 1}"
    line = f"1 | {query}".rstrip()
    return error(f"{first}\n\n{line}\n  | {' ' * column}{'^' * len(token)}")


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


def rust_error(message: str, query: str, marked: str, under: str) -> Outcome:
    """Rust's parse error at the text `under` of `query`, its snippet as written."""
    lines = f"1 | {query}\n  | {' ' * query.index(under)}{marked}"
    return error(f"{message}\n\n{lines}")


def escape_error(query: str, literal: str) -> Outcome:
    """Rust's decode error for the text literal `literal` of `query`."""
    message = "unsupported escape \\N{...}"
    if "\\N{" not in literal:
        message = "invalid escape in text literal"
    return rust_error(message, query, "^" * len(literal), literal)


NAMED = '"\\N{EM DASH}"'
SURROGATE = '{not: "\\ud800"}'
NOT_OPEN = "{not: 1} + ("
NOT_OPEN_ERROR = (
    "unexpected end of input at line 1, column 13\n\n"
    "1 | {not: 1} + (\n  |             ^ (empty span)"
)


@pytest.mark.parametrize(
    ("query", "rust", "category"),
    [
        pytest.param(
            "f(a: 1, b::c)",
            token_error("f(a: 1, b::c)", "::"),
            "`f(a: 1, b::c)`: another unexpected token",
            id="named argument cast",
        ),
        pytest.param(
            "a => b",
            token_error("a => b", "=>"),
            "=> one token (decision 3)",
            id="arrow",
        ),
        pytest.param(
            "x.1",
            token_error("x.1", ".1"),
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
            token_error("1 ordery", "ordery"),
            "keyword prefix of a name: `1 andy` (decision 3)",
            id="keyword prefix",
        ),
        pytest.param(
            "{not: 1 ordery}",
            token_error("{not: 1 ordery}", "ordery"),
            "keyword before ':' + keyword prefix of a name: `1 andy` (decision 3)",
            id="keyword prefix after a keyword name",
        ),
        pytest.param(
            "f(a: 0, true)",
            token_error("f(a: 0, true)", "true"),
            "keyword where only a name fits (decision 3)",
            id="keyword for name",
        ),
        pytest.param(
            "ab1 and : not ",
            token_error("ab1 and : not ", "and"),
            "keyword that does not fit before ':' (decision 3)",
            id="keyword then colon",
        ),
        pytest.param(DEEP, error(TOO_DEEP), "depth limit 256 (decision 5)", id="depth"),
        pytest.param(
            NAMED, escape_error(NAMED, NAMED), "text escapes (decision 4)", id="text escape"
        ),
        pytest.param(
            '"\\x4"',
            escape_error('"\\x4"', '"\\x4"'),
            "text escapes (decision 4)",
            id="escape Python crashes on",
        ),
        pytest.param(
            NOT_OPEN,
            error(NOT_OPEN_ERROR),
            "keyword before ':' (decision 3)",
            id="keyword name, then an error of both",
        ),
        pytest.param(
            "{not: 1} + 99999999999999999999",
            rust_error(
                "integer literal out of range",
                "{not: 1} + 99999999999999999999",
                "^" * 20,
                "9" * 20,
            ),
            "keyword before ':' + int literal beyond 64 bits (decision 7)",
            id="keyword name, then a big int",
        ),
        pytest.param(
            "{not: 1, true: 2, +}",
            token_error("{not: 1, true: 2, +}", "+"),
            "keyword before ':' (decision 3)",
            id="keyword names of two lengths, then an error",
        ),
        pytest.param(
            "f(false: not: 1)",
            token_error("f(false: not: 1)", ":"),
            "keyword before ':' (decision 3)",
            id="keyword name, then a keyword that is none",
        ),
        pytest.param(
            "{not: 1, a => b}",
            token_error("{not: 1, a => b}", "=>"),
            "keyword before ':' + => one token (decision 3)",
            id="keyword name, then an arrow",
        ),
        pytest.param(
            SURROGATE,
            escape_error(SURROGATE, '"\\ud800"'),
            "keyword before ':' + text escapes (decision 4)",
            id="keyword name, then a surrogate",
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
        pytest.param("x.andy", token_error("x.andy", "andy"), id="a name after a dot"),
        pytest.param("order +", token_error("order +", "order"), id="a name before the error"),
        pytest.param(
            "{true: 1}",
            ast(TRUE_FIELD.replace("literal 1", "literal 2")),
            id="keyword name with another AST",
        ),
        pytest.param("{true: 1}", panic(), id="panic"),
        pytest.param(
            "x + order",
            token_error("x + order", "order"),
            id="Python did not split the name",
        ),
        pytest.param(
            "x::not ]",
            token_error("x::not ]", "not"),
            id="keyword where more than a name fits",
        ),
        pytest.param("{not: 1}", token_error("{not: 1}", "not"), id="keyword that fits before ':'"),
        pytest.param(NOT_OPEN, error("unexpected token '+'"), id="keyword name, another error"),
        *(
            pytest.param("{true: 1, 2 +}", error(text), id=f"keyword name, {name}")
            for name, text in [
                ("another token", "unexpected token '+' at line 1, column 13"),
                ("another position", "unexpected end of input at line 7, column 1"),
                ("unlocated text", "garbage"),
            ]
        ),
        *(
            pytest.param(query, error(f"{first}\n\nWRONG SNIPPET"), id=f"wrong snippet of {query}")
            for query, first in [
                ("1 andy", "unexpected token 'andy' at line 1, column 3"),
                ("a => b", "unexpected token '=>' at line 1, column 3"),
            ]
        ),
        *(
            pytest.param('"\\ud800" + 1', error(text), id=f"escape error: {name}")
            for name, text in [
                ("another message", "invalid character in text literal"),
                ("wrong snippet", "unsupported escape \\N{...}\n\n1 | zzz"),
                ("no snippet", "invalid escape in text literal"),
            ]
        ),
        pytest.param(
            NOT_OPEN,
            error(NOT_OPEN_ERROR.replace("column 13", "column 40")),
            id="keyword name, a later error",
        ),
        pytest.param(
            "{not: 1}",
            error("integer literal out of range"),
            id="keyword name, no big int",
        ),
        pytest.param("{not: 1}", error("expression nested too deeply"), id="keyword name, shallow"),
        *(
            pytest.param(query, escape_error(query, literal), id=name)
            for name, query, literal in [
                ("plain escape", '"\\x41"', '"\\x41"'),
                ("escaped backslash before N", '"\\\\N"', '"\\\\N"'),
                ("code point in Unicode", '"\\U0001F600"', '"\\U0001F600"'),
                ("error at another literal", '["\\N{EM DASH}", "ok"]', '"ok"'),
                ("error at another literal of a crash", '["\\N{DASH}", "ok"]', '"ok"'),
                ("second faulty literal", '["\\ud800", "\\N{EM DASH}"]', '"\\N{EM DASH}"'),
                ("second faulty after a crash", '["\\x4", "\\N{EM DASH}"]', '"\\N{EM DASH}"'),
            ]
        ),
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
