"""Compare Python's parse with the Rust spike's `parse-probe` on generated queries.

Run from `python/` after `cargo build --release -p nql-conformance` in `rust/` (the
script stops if the binary is missing or older than a file under
`rust/crates`):

    uv run python tools/parse_diff.py [--count 50000] [--seed 1] [--show 3]

Queries come from three sources: random token sequences (including `,,`,
non-ASCII, tabs, CR, NBSP and other line breaks, comments, escapes), queries
built from the grammar, and mutations of the corpus queries and of both. Both
tools are run on all of them; after the literal rule (Python `True` / `'a'`,
Rust `true` / `"a"`), each remaining difference is matched against the
recorded departures of `rust/SPIKE.md` (decisions 3, 4, 5 and 7, and
`f(a: 1, b::c)`). A Rust panic
(section `panic`) is never a departure. A rule
accepts a difference only if both sides' texts (sections, messages, tokens,
positions, and the query at those positions) are exactly what the departure
produces; where a keyword before `:` lets Rust parse, Python parses the query
again with an ordinary name for the keyword and must give the same AST.
Recorded categories are counted and print up to `--show` examples
each; every other difference is printed verbatim, and the exit status is 1 if
there is any.
"""

import argparse
import ast
import collections
import functools
import json
import random
import re
import subprocess
import sys
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from nql.error_format import format_snippet
from nql.planner.parser import Parser
from nql.span import Span
from tools.parse_probe import Outcome, outcome

PYTHON_DIR = Path(__file__).resolve().parent.parent
ROOT = PYTHON_DIR.parent
RUST_BIN = ROOT / "rust/target/release/nql-conformance"
CORPUS = ROOT / "rust/corpus/corpus.json"

# Names that start with a keyword.
PREFIXED = ["order", "notes", "android", "trueish"]
IDENTS = ["a", "b", "x", "xs", "it", "students", "name", "_t9", "é", "日本", "ab1", "Z", *PREFIXED]
# Names of types, to cast to.
TYPES = ["int", "float", "text", "bool", "list", "type"]
KEYWORDS = ["and", "or", "not", "true", "false"]
NUMBERS = [
    "0",
    "1",
    "42",
    "007",
    "1.5",
    ".5",
    "1.",
    "1.e3",
    "1e3",
    "1E-2",
    "2.5e+7",
    "9223372036854775807",
    "9223372036854775808",
    "99999999999999999999",
    "1_000",
    "0x1f",
    "1e999",
    "١٢",
]
STRINGS = [
    '"a"',
    '"a b"',
    '""',
    '"\\n"',
    '"\\x41"',
    '"\\u00e9"',
    '"\\U0001F600"',
    '"\\101"',
    '"\\N{DASH}"',
    '"\\ud800"',
    '"\\q"',
    '"\\"',
    '"é"',
    '"a\tb"',
    '"unterminated',
    "'single'",
    '"\\\\"',
    '"\\\n"',
    '"\\x4"',
    '"\\8"',
    '"a\rb"',
    '"a\nb"',
    '"a\x00b"',
    '"\x0b\x0c\x1b\x85"',
    '"\\\r"',
    '"\\\x00"',
]
OPERATORS = [
    "+",
    "-",
    "*",
    "/",
    "//",
    "%",
    "=",
    "!=",
    "<",
    "<=",
    ">",
    ">=",
    "=>",
    "|",
    "??",
    "!",
    ".",
    ",",
    ",,",
    ":",
    "(",
    ")",
    "[",
    "]",
    "{",
    "}",
    "--",
    "->",
    "==",
    "&",
    "$",
    "?",
    "??",
    "? ?",
    "::",
    "::?",
    ":::",
    "::int",
    "::?text",
    "::int?",
    "@",
    ";",
    "..",
    "...",
    "!!",
    "\\",
]
SPACES = [
    " ",
    " ",
    " ",
    "",
    "",
    "\t",
    "\n",
    "\r",
    "\r\n",
    " ",
    "\x0c",
    "\x0b",
    "\x1c",
    "\x85",
    " ",
    " ",
    "​",
    "﻿",
    "  ",
]
COMMENTS = ["-- c\n", "--c", "-- é\n", "--\r", "--\r\n"]


def space(rng: random.Random) -> str:
    return rng.choice(SPACES)


def random_tokens(rng: random.Random) -> str:
    parts: list[str] = []
    for _ in range(rng.randint(1, 12)):
        kind = rng.random()
        if kind < 0.3:
            parts.append(rng.choice(IDENTS))
        elif kind < 0.4:
            parts.append(rng.choice(KEYWORDS))
        elif kind < 0.5:
            parts.append(rng.choice(NUMBERS))
        elif kind < 0.57:
            parts.append(rng.choice(STRINGS))
        elif kind < 0.62:
            parts.append(rng.choice(COMMENTS))
        else:
            parts.append(rng.choice(OPERATORS))
        parts.append(space(rng))
    return "".join(parts)


def sp(rng: random.Random) -> str:
    return rng.choice([" ", "", "\t", "\n", "  ", "\r\n", " "])


def binder(rng: random.Random, *names: str) -> str:
    """No binder, or `name =>` for one of `names`, `it` or a keyword."""
    name = rng.choice(["", "", "", *names, "it", rng.choice(KEYWORDS)])
    return f"{name} => " if name else ""


def expr(rng: random.Random, depth: int) -> str:
    """A query built from the grammar (mostly valid, sometimes not)."""
    if depth <= 0:
        return rng.choice(IDENTS[:7] + PREFIXED + NUMBERS[:9] + STRINGS[:5] + ["true", "false"])
    choice = rng.randrange(21)

    def sub() -> str:
        return expr(rng, depth - 1)

    match choice:
        case 0:
            return f"{sub()}{sp(rng)}{rng.choice(['+', '-', '*', '/', '//', '%'])}{sp(rng)}{sub()}"
        case 1:
            return f"{sub()} {rng.choice(['and', 'or'])} {sub()}"
        case 2:
            return f"not {sub()}"
        case 3:
            return f"{sub()} {rng.choice(['=', '!=', '<', '<=', '>', '>='])} {sub()}"
        case 4:
            return f"{sub()} ?? {sub()}"
        case 5:
            return f"{sub()}{sp(rng)}|{sp(rng)}{binder(rng, 'x')}{sub()}"
        case 6:
            return f"-{sub()}"
        case 7:
            return f"{sub()}.{rng.choice(IDENTS[:6])}"
        case 8:
            return f"{sub()}.{{{fields(rng, depth - 1)}}}"
        case 9:
            return f"{sub()}.({binder(rng, 'x')}{sub()})"
        case 10:
            return f"{sub()}[{binder(rng, 'x')}{sub()}]"
        case 11:
            return f"{sub()}!"
        case 12:
            return f"[{elements(rng, depth - 1)}]"
        case 13:
            return f"{{{binder(rng, 'x')}{fields(rng, depth - 1)}}}"
        case 14:
            return f"{rng.choice(['f', 'count', 'sum', 'group'])}({args(rng, depth - 1)})"
        case 15:
            return f"({sub()})"
        case 16:
            return f"{sub()}.{rng.choice(IDENTS[:4])}.{rng.choice(IDENTS[:4])}"
        case 17:
            return f"{sub()}{sp(rng)}?"
        case 18 | 19:
            return f"{sub()}{sp(rng)}{rng.choice(['::', '::?'])}{sp(rng)}{target(rng, depth - 1)}"
        case _:
            return f"{sub()}{rng.choice(['', ' -- c\n'])}"


def target(rng: random.Random, depth: int) -> str:
    """A cast target: mostly an atom and any number of `?`."""
    match rng.randrange(8):
        case 0:
            atom = f"list({target(rng, depth - 1) if depth > 0 else 'int'})"
        case 1:
            atom = f"{{a: {target(rng, depth - 1) if depth > 0 else 'int'}}}"
        case 2:
            atom = f"({expr(rng, depth)})"
        case 3:
            atom = expr(rng, depth)
        case 4:
            atom = rng.choice(KEYWORDS)
        case _:
            atom = rng.choice(TYPES)
    return atom + "".join(sp(rng) + "?" for _ in range(rng.choice([0, 0, 0, 1, 1, 2])))


def comma(rng: random.Random) -> str:
    return rng.choice([",", ",", ",", ", ", " , ", ",,", ",\n"])


def elements(rng: random.Random, depth: int) -> str:
    n = rng.randint(0, 3)
    return "".join(expr(rng, depth) + comma(rng) for _ in range(n))[
        : -1 if n and rng.random() < 0.5 else None
    ]


def fields(rng: random.Random, depth: int) -> str:
    out: list[str] = []
    for _ in range(rng.randint(0, 3)):
        match rng.randrange(4):
            case 0:
                out.append("*")
            case 1:
                out.append(f"{rng.choice(IDENTS + KEYWORDS)}: {expr(rng, depth)}")
            case _:
                out.append(expr(rng, depth))
    return "".join(f + comma(rng) for f in out).rstrip(", ") + rng.choice(["", ",", ",,"])


def args(rng: random.Random, depth: int) -> str:
    out = [expr(rng, depth) for _ in range(rng.randint(0, 2))]
    out += [
        f"{rng.choice(IDENTS[:5] + KEYWORDS)}: {expr(rng, depth)}" for _ in range(rng.randint(0, 2))
    ]
    if rng.random() < 0.2:
        rng.shuffle(out)
    return rng.choice([", ", ",", ",,"]).join(out) + rng.choice(["", ",", ",,"])


def mutate(rng: random.Random, query: str) -> str:
    """Delete, duplicate, insert or swap characters or tokens."""
    if not query:
        return rng.choice(OPERATORS)
    for _ in range(rng.randint(1, 3)):
        if not query:
            break
        i = rng.randrange(len(query))
        match rng.randrange(7):
            case 0:
                query = query[:i] + query[i + 1 :]
            case 1:
                query = query[:i] + rng.choice(OPERATORS + SPACES + KEYWORDS) + query[i:]
            case 2:
                j = rng.randrange(len(query))
                query = query[:i] + query[j : j + rng.randint(1, 6)] + query[i:]
            case 3:
                query = query[:i] + "," + query[i:]
            case 4:
                query = query[:i] + ",," + query[i:]
            case 5:
                query = (
                    query[:i] + rng.choice(["é", "日", " ", "\t", "\r", "\n", "\x0c"]) + query[i:]
                )
            case _:
                query = query[:i]
    return query


def deep_queries() -> list[str]:
    return [
        "{x" + ".{a}" * 255 + "}",
        "{x.{a}" + "[1]" * 255 + "}",
        "+".join(["1"] * 257),
        "[" * 300 + "]" * 300,
        *(
            query
            for n in (255, 256, 100_000)
            for query in (
                "x" + "::int" * n,
                "x" + "::?int" * n,
                "x::(" * n + "int" + ")" * n,
                "x" + " ?" * n,
                "x::int" + " ?" * n,
            )
        ),
    ]


def corpus_queries(entry: dict[str, Any]) -> list[str]:
    """The queries of a family, or of the pairs of an equivalence list."""
    if "queries" in entry:
        return entry["queries"]
    return [query for pair in entry["pairs"] for query in pair]


def generate(count: int, seed: int) -> list[str]:
    rng = random.Random(seed)
    entries: list[dict[str, Any]] = json.loads(CORPUS.read_text())["corpus"]
    corpus: list[str] = [q for entry in entries for q in corpus_queries(entry)]
    queries = deep_queries()
    while len(queries) < count:
        source = rng.random()
        if source < 0.4:
            query = random_tokens(rng)
        elif source < 0.6:
            query = expr(rng, rng.randint(1, 5))
        elif source < 0.8:
            query = mutate(rng, rng.choice(corpus))
        else:
            query = mutate(rng, expr(rng, rng.randint(1, 5)))
        if any(0xD800 <= ord(c) <= 0xDFFF for c in query):
            continue
        queries.append(query)
    return queries


def probe(command: list[str], cwd: Path, queries: list[str]) -> list[Outcome]:
    stdin = "".join(json.dumps(q) + "\n" for q in queries)
    done = subprocess.run(
        command, cwd=cwd, input=stdin, capture_output=True, text=True, check=False
    )
    lines: list[Outcome] = [json.loads(line) for line in done.stdout.split("\n") if line.strip()]
    if len(lines) != len(queries):
        sys.exit(
            f"{command}: {len(lines)} outputs for {len(queries)} queries\n{done.stderr[-2000:]}"
        )
    return lines


def literal_rule(text: str) -> str:
    """Python's `literal 'a'` / `True` as the Rust AST writes them."""
    out: list[str] = []
    for line in text.split("\n"):
        m = re.match(r"^(\s*literal )(.*)( @\d+:\d+)$", line, re.S)
        if m:
            try:
                value: object = ast.literal_eval(m.group(2))
            except (ValueError, SyntaxError):
                out.append(line)
                continue
            if isinstance(value, bool):
                shown = "true" if value else "false"
            elif isinstance(value, str):
                shown = json.dumps(value, ensure_ascii=False)
            else:
                shown = repr(value)
            line = m.group(1) + shown + m.group(3)
        out.append(line)
    return "\n".join(out)


KEYWORD_WORDS = ("and", "or", "not", "true", "false")
KEYWORD_PREFIXED = re.compile(r"(?:and|or|not|true|false)\w+")
# A keyword, then only whitespace and comments (Lark's `%ignore`d terminals).
KEYWORD_THEN_SKIPPED = re.compile(r"(?<![\w.])(?:and|or|not|true|false)(?:\s+|--[^\r\n]*)*\Z")
ESCAPE_ERRORS = (
    "invalid escape in text literal",
    "unsupported escape \\N{...}",
    "invalid character in text literal",
)
DEPTH_ERROR = "expression nested too deeply"
BIG_INT_ERROR = "integer literal out of range"
TRANSFORMER_CRASH = "VisitError: Error trying to process rule "
TEXT_LITERAL_CRASH = TRANSFORMER_CRASH + '"text_literal"'
I64_MAX = 2**63 - 1
MAX_DEPTH = 256
MAX_CODE_POINT = 0x10FFFF
# A comma, then the name that ends the text, with only whitespace and comments
# between and after.
SKIPPED = r"(?:\s|--[^\r\n]*[\r\n])*"
ARGUMENT_NAME = re.compile(rf",{SKIPPED}[A-Za-z_]\w*{SKIPPED}\Z")

LOCATED = re.compile(
    r"unexpected (?:token|character) '(.*)' at line (\d+), column (\d+)"
    r"|unexpected end of input at line (\d+), column (\d+)"
)


class Located:
    """A parse error with a position: `unexpected token 'T' at line L, column C`,
    `unexpected character 'C' at ...` (the token is the character) or
    `unexpected end of input at ...` (the token is empty)."""

    def __init__(self, token: str, line: int, column: int) -> None:
        self.token = token
        self.line = line
        self.column = column

    @property
    def position(self) -> tuple[int, int]:
        return (self.line, self.column)


def message(outcome: Outcome) -> str:
    """The first line of a parse error without its location."""
    first = outcome["text"].split("\n")[0].strip()
    return re.sub(r" at line \d+, column \d+$", "", first)


def located(outcome: Outcome) -> Located | None:
    """The unexpected token of a parse error, or None for any other outcome."""
    if outcome["section"] != "parse error":
        return None
    m = LOCATED.fullmatch(outcome["text"].split("\n")[0].strip())
    if m is None:
        return None
    if m.group(2) is None:
        return Located("", int(m.group(4)), int(m.group(5)))
    return Located(m.group(1), int(m.group(2)), int(m.group(3)))


def deferred(outcome: Outcome) -> bool:
    """A parse error without a position: raised by the transformer (Python) or the
    deferred check (Rust), so only for a query whose parse succeeded."""
    first = outcome["text"].split("\n")[0].strip()
    return (
        outcome["section"] == "parse error" and located(outcome) is None and first != "empty input"
    )


def source_at(query: str, line: int, column: int) -> str:
    """The query from a 1-based line (counting `\\n` only) and code-point column."""
    lines = query.split("\n")
    if not 1 <= line <= len(lines):
        return ""
    return lines[line - 1][column - 1 :] + "".join("\n" + rest for rest in lines[line:])


def source_before(query: str, line: int, column: int) -> str:
    lines = query.split("\n")
    if not 1 <= line <= len(lines):
        return ""
    return "\n".join([*lines[: line - 1], lines[line - 1][: column - 1]])


def arrow_departure(query: str, py: Outcome, rs: Outcome) -> bool:
    """`=>` is one token in Rust; Python reads `=` then `>`."""
    p, r = located(py), located(rs)
    if p is None or r is None or r.token != "=>":
        return False
    if not source_at(query, r.line, r.column).startswith("=>"):
        return False
    # Python reads `=>=` as `=` then `>=`.
    if p.token in (">", ">="):
        if not source_at(query, p.line, p.column).startswith(p.token):
            return False
        return p.line == r.line and p.column == r.column + 1
    if p.token == "=":
        return p.line == r.line and p.column == r.column
    return False


def number_split_departure(query: str, py: Outcome, rs: Outcome) -> bool:
    """Rust lexes `.1` as one number; Python lexes `.` then `1`."""
    p, r = located(py), located(rs)
    if p is None or r is None:
        return False
    if len(r.token) < 2 or r.token[0] != "." or not r.token[1].isdigit():
        return False
    # Python's token is Rust's without the dot (or that and more: `5.` for `.5`).
    if not p.token.startswith(r.token[1:]) or p.line != r.line or p.column != r.column + 1:
        return False
    return source_at(query, p.line, p.column).startswith(p.token)


@functools.cache
def python_parser() -> Parser:
    return Parser()


def keyword_before_colon(query: str, py: Outcome) -> re.Match[str] | None:
    """The keyword, as a match in `query`, whose `:` Python fails at."""
    p = located(py)
    if p is None or p.token != ":":
        return None
    after = source_at(query, p.line, p.column)
    if not after.startswith(":") or after.startswith("::"):
        return None
    return KEYWORD_THEN_SKIPPED.search(source_before(query, p.line, p.column))


def unused_name(query: str, length: int) -> str | None:
    """A name of `length` characters that is no keyword and not in `query`."""
    names = ("z" * (length - 1) + str(digit) for digit in range(10))
    return next((name for name in names if name not in query), None)


@dataclass(frozen=True)
class Renamed:
    """A query with an ordinary name for each keyword whose `:` Python fails
    at."""

    query: str
    # From each name to the keyword it stands for.
    keywords: dict[str, str]
    # Python's parse of `query`.
    parse: Outcome


def with_names_for_keywords(query: str, py: Outcome) -> Renamed | None:
    """`query` with an ordinary name of the same length for each keyword whose
    `:` Python fails at, and Python's parse of it; or None if a keyword cannot
    be renamed."""
    renamed: dict[str, str] = {}
    while (match := keyword_before_colon(query, py)) is not None:
        keyword = match.group().split()[0].split("--")[0]
        name = unused_name(query, len(keyword))
        if name is None:
            return None
        # A keyword inside a comment is not the token before the `:`.
        if query[match.start() : match.start() + len(keyword)] != keyword:
            return None
        query = query[: match.start()] + name + query[match.start() + len(keyword) :]
        renamed[name] = keyword
        previous = located(py)
        py = outcome(python_parser(), query)
        # Each renaming must move Python's error forward.
        current = located(py)
        stuck = (
            previous is not None and current is not None and current.position <= previous.position
        )
        if stuck:
            return None
    return Renamed(query, renamed, py)


def python_with_names_for_keywords(query: str, py: Outcome) -> str | None:
    """Python's AST text for `query` with an ordinary name for each keyword
    whose `:` Python fails at, written back as the keyword; or None if Python
    does not parse that query."""
    renamed = with_names_for_keywords(query, py)
    if renamed is None or renamed.parse["section"] != "ast":
        return None
    text = literal_rule(renamed.parse["text"])
    for name, keyword in renamed.keywords.items():
        text = text.replace(f'"{name}"', f'"{keyword}"')
    return text


def keyword_before_colon_departure(query: str, py: Outcome, rs: Outcome) -> bool:
    """Rust reads a keyword as a name before `:`. Python fails at that `:`; Rust
    gives the outcome Python gives with an ordinary name there, AST or error, or
    one of Rust's own errors for that query."""
    if keyword_before_colon(query, py) is None:
        return False
    if rs["section"] == "ast":
        return python_with_names_for_keywords(query, py) == rs["text"]
    if rs["section"] != "parse error":
        return False
    renamed = with_names_for_keywords(query, py)
    if renamed is None:
        return False
    if renamed.parse["section"] == "parse error":
        text = renamed.parse["text"]
        for name, keyword in renamed.keywords.items():
            text = text.replace(name, keyword)
        if text == rs["text"]:
            return True
    # The renaming keeps every offset, so Rust's spans are read in `query`.
    if depth_departure(renamed.parse, rs):
        return True
    if text_decode_departure(query, renamed.parse, rs):
        return True
    return big_int_departure(query, renamed.parse, rs)


def offset(query: str, line: int, column: int) -> int:
    return len(source_before(query, line, column))


def keyword_prefix_departure(query: str, py: Outcome, rs: Outcome) -> bool:
    """Python lexes `1 andy` as `1 and y`; Rust lexes the name `andy`. Rust fails
    at that name; Python parses, with no node of that name there, or fails
    later."""
    r = located(rs)
    if r is None or KEYWORD_PREFIXED.fullmatch(r.token) is None:
        return False
    if not source_at(query, r.line, r.column).startswith(r.token):
        return False
    if py["section"] == "ast":
        start = offset(query, r.line, r.column)
        return f'"{r.token}" @{start}:' not in py["text"]
    if deferred(py):
        return True
    if py["section"] == "crash" and py["text"].strip().startswith(TEXT_LITERAL_CRASH):
        return True
    p = located(py)
    return p is not None and p.position > r.position


# A string, a comment, or a single character that is not whitespace.
PIECE = re.compile(r""""(?:[^"\\]|\\.)*"|--[^\r\n]*|\w+|::|\S""", re.S)


def in_name_only_position(before: str) -> bool:
    """Whether what follows `before` is where only a name fits in a call: after
    a `,` of its arguments, past a named argument."""
    pieces = [piece for piece in PIECE.findall(before) if not piece.startswith("--")]
    if not pieces or pieces[-1] != ",":
        return False
    # For each open bracket: whether it is a call's `(`, and has a named argument.
    stack: list[list[bool]] = []
    previous = ""
    for piece in pieces:
        if piece in ("(", "[", "{"):
            is_call = piece == "(" and re.fullmatch(r"[A-Za-z_]\w*", previous) is not None
            stack.append([is_call, False])
        elif piece in (")", "]", "}"):
            if stack:
                stack.pop()
        elif piece == ":" and stack:
            stack[-1][1] = True
        previous = piece
    return bool(stack) and all(stack[-1])


def keyword_at_both(query: str, py: Outcome, rs: Outcome) -> Located | None:
    """Rust's error, where it is at a keyword and Python's is later."""
    p, r = located(py), located(rs)
    if p is None or r is None or r.token not in KEYWORD_WORDS:
        return None
    if not source_at(query, r.line, r.column).startswith(r.token):
        return None
    return r if p.position > r.position else None


def keyword_for_name_departure(query: str, py: Outcome, rs: Outcome) -> bool:
    """Where only a name fits (`f(a: 0, true)`), Python reads a keyword as a name
    and fails later; Rust fails at the keyword (decision 3)."""
    r = keyword_at_both(query, py, rs)
    return r is not None and in_name_only_position(source_before(query, r.line, r.column))


def keyword_then_colon_departure(query: str, py: Outcome, rs: Outcome) -> bool:
    """Rust fails at a keyword that does not fit, though a `:` follows; Python
    reads it as a name and fails at that `:`."""
    p, r = located(py), keyword_at_both(query, py, rs)
    if p is None or r is None or p.token != ":":
        return False
    before = keyword_before_colon(query, py)
    return before is not None and before.start() == offset(query, r.line, r.column)


# A text literal, or a comment, which hides any quote in it.
TEXT_OR_COMMENT = re.compile(r""""(?:[^"\\]|\\.)*"|--[^\r\n]*""", re.S)
# An escape of a text literal: `\N`, `\u` or `\U` with its digits, or any other
# character, an escaped backslash among them.
ESCAPE = re.compile(r"\\(?:(N)|u([0-9a-fA-F]{4})|U([0-9a-fA-F]{8})|.)", re.S)


def holds_rejected_escape(literal: str) -> bool:
    r"""Whether the text literal has an escape Python's `literal_eval` decodes, or
    fails on, and Rust rejects: `\N`, a surrogate or `\U` beyond Unicode."""
    for escape in ESCAPE.finditer(literal):
        if escape.group(1) is not None:
            return True
        digits = escape.group(2) or escape.group(3)
        if digits is None:
            continue
        code = int(digits, 16)
        if 0xD800 <= code <= 0xDFFF:
            return True
        if code > MAX_CODE_POINT:
            return True
    return False


def python_fails_on(literal: str) -> bool:
    try:
        ast.literal_eval(literal)
    except (SyntaxError, ValueError):
        return True
    return False


def text_literal_at_error(query: str, rs: Outcome) -> str | None:
    """The text literal of `query` that Rust's error underlines, or None."""
    for piece in TEXT_OR_COMMENT.finditer(query):
        if not piece.group().startswith('"'):
            continue
        snippet = format_snippet(Span(piece.start(), piece.end()), query)
        if rs["text"] == f"{message(rs)}\n\n{snippet}".rstrip("\n"):
            return piece.group()
    return None


def text_decode_departure(query: str, py: Outcome, rs: Outcome) -> bool:
    """A text literal Python accepts (a surrogate, `\\N{NAME}`) or crashes on
    (`VisitError` in `text_literal`); Rust gives a decode error at it
    (decision 4)."""
    if rs["section"] != "parse error" or message(rs) not in ESCAPE_ERRORS:
        return False
    literal = text_literal_at_error(query, rs)
    if literal is None:
        return False
    if py["section"] == "ast":
        return holds_rejected_escape(literal)
    if py["section"] != "crash" or not py["text"].strip().startswith(TEXT_LITERAL_CRASH):
        return False
    # The crash may be at another literal than Rust's.
    if holds_rejected_escape(literal):
        return True
    return python_fails_on(literal)


def big_int_departure(query: str, py: Outcome, rs: Outcome) -> bool:
    """Python accepts an int beyond 64 bits (decision 7); Rust's error is at the
    first such literal."""
    if rs["section"] != "parse error" or message(rs) != BIG_INT_ERROR:
        return False
    if py["section"] != "ast":
        return False
    for m in re.finditer(r"^\s*literal (\d+) @(\d+):(\d+)$", py["text"], re.M):
        if int(m.group(1)) > I64_MAX:
            snippet = format_snippet(Span(int(m.group(2)), int(m.group(3))), query)
            return rs["text"] == f"{BIG_INT_ERROR}\n\n{snippet}".rstrip("\n")
    return False


def depth_departure(py: Outcome, rs: Outcome) -> bool:
    """Rust's depth limit of 256 (decision 5); Python parses an AST deeper than
    that, or hits RecursionError."""
    if rs["section"] != "parse error" or message(rs) != DEPTH_ERROR:
        return False
    if py["section"] == "ast":
        # Each level of the AST's text is indented by 2.
        indents = (len(line) - len(line.lstrip(" ")) for line in py["text"].split("\n"))
        return max(indents) // 2 + 1 > MAX_DEPTH
    if py["section"] != "crash":
        return False
    text = py["text"].strip()
    if text == "RecursionError":
        return True
    # Raised in a transformer callback, Lark wraps it.
    if not text.startswith(TRANSFORMER_CRASH):
        return False
    return text.endswith("maximum recursion depth exceeded")


def named_argument_cast_departure(query: str, py: Outcome, rs: Outcome) -> bool:
    """After a named argument, `b::c` where only `b:` fits: Python reads the
    first `:` as the argument's and fails just after it; Rust reads `::` or
    `::?` and fails at it."""
    p, r = located(py), located(rs)
    if p is None or r is None or r.token not in ("::", "::?"):
        return False
    if p.line != r.line or p.column != r.column + 1:
        return False
    if not source_at(query, r.line, r.column).startswith(r.token):
        return False
    if not p.token.startswith(":") or not source_at(query, p.line, p.column).startswith(p.token):
        return False
    before = source_before(query, r.line, r.column)
    if ":" not in before:
        return False
    return ARGUMENT_NAME.search(before) is not None


def classify(query: str, py: Outcome, rs: Outcome) -> str | None:
    """The recorded category of a difference, or None. Each rule checks both
    sides' texts."""
    if rs["section"] == "panic":
        return None
    if named_argument_cast_departure(query, py, rs):
        return "`f(a: 1, b::c)`: another unexpected token"
    if arrow_departure(query, py, rs):
        return "=> one token (decision 3)"
    if number_split_departure(query, py, rs):
        return "x.1 token split (decision 3)"
    if keyword_before_colon_departure(query, py, rs):
        return "keyword before ':' (decision 3)"
    if keyword_prefix_departure(query, py, rs):
        return "keyword prefix of a name: `1 andy` (decision 3)"
    if keyword_for_name_departure(query, py, rs):
        return "keyword where only a name fits (decision 3)"
    if keyword_then_colon_departure(query, py, rs):
        return "keyword that does not fit before ':' (decision 3)"
    if depth_departure(py, rs):
        return "depth limit 256 (decision 5)"
    if text_decode_departure(query, py, rs):
        return "text escapes (decision 4)"
    if big_int_departure(query, py, rs):
        return "int literal beyond 64 bits (decision 7)"
    return None


def check_binary() -> None:
    """Stop unless the Rust binary exists and is newer than every Rust source."""
    if not RUST_BIN.exists():
        sys.exit(
            f"{RUST_BIN} does not exist: run `cd rust && cargo build --release -p nql-conformance`"
        )
    built = RUST_BIN.stat().st_mtime
    newer = [
        path
        for path in (ROOT / "rust/crates").rglob("*")
        if path.is_file() and path.stat().st_mtime > built
    ]
    if newer:
        sys.exit(
            f"{RUST_BIN} is older than {newer[0]} (and {len(newer) - 1} more): "
            "run `cd rust && cargo build --release -p nql-conformance`"
        )


Entry = tuple[str, str, str]


def main() -> None:
    parser = argparse.ArgumentParser(description=(__doc__ or "").split("\n")[0])
    parser.add_argument("--count", type=int, default=50000)
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--show", type=int, default=2, help="examples per recorded category")
    parser.add_argument("--chunk", type=int, default=5000)
    args = parser.parse_args()

    check_binary()
    queries = generate(args.count, args.seed)
    py: list[Outcome] = []
    rs: list[Outcome] = []
    for start in range(0, len(queries), args.chunk):
        chunk = queries[start : start + args.chunk]
        py += probe(["uv", "run", "python", "tools/parse_probe.py"], PYTHON_DIR, chunk)
        rs += probe([str(RUST_BIN), "parse-probe"], ROOT, chunk)

    same = both_ok = 0
    categories: dict[str, list[Entry]] = collections.defaultdict(list)
    unclassified: list[tuple[str, Entry]] = []
    for query, p, r in zip(queries, py, rs, strict=True):
        if p["section"] == "ast" and r["section"] == "ast":
            both_ok += 1
        text = literal_rule(p["text"]) if p["section"] == "ast" else p["text"]
        if p["section"] == r["section"] and text == r["text"]:
            same += 1
            continue
        category = classify(query, p, r)
        entry = (query, text, r["text"])
        if category is None:
            unclassified.append((f"{p['section']} / {r['section']}", entry))
        else:
            categories[category].append(entry)

    print(
        f"{len(queries)} queries: {same} identical ({both_ok} parse in both), "
        f"{sum(map(len, categories.values()))} in recorded categories, "
        f"{len(unclassified)} unclassified"
    )
    for category, entries in sorted(categories.items(), key=lambda kv: -len(kv[1])):
        print(f"  {len(entries):6}  {category}")
        for query, python_text, rust_text in entries[: args.show]:
            print(f"          query  {json.dumps(query)}")
            print(f"          python {json.dumps(python_text)}")
            print(f"          rust   {json.dumps(rust_text)}")
    for key, (query, python_text, rust_text) in unclassified:
        print(f"UNCLASSIFIED (python / rust: {key})")
        print(f"  query  {json.dumps(query)}")
        print(f"  python {json.dumps(python_text)}")
        print(f"  rust   {json.dumps(rust_text)}")
    sys.exit(1 if unclassified else 0)


if __name__ == "__main__":
    main()
