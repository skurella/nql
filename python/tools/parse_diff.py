"""Compare Python's parse with the Rust spike's `nql parse-probe` on generated queries.

Run from `python/` after `cargo build --release` in `rust/`:

    uv run python tools/parse_diff.py [--count 50000] [--seed 1] [--show 3]

Queries come from three sources: random token sequences (including `,,`,
non-ASCII, tabs, CR, NBSP and other line breaks, comments, escapes), queries
built from the grammar, and mutations of the corpus queries and of both. Both
tools are run on all of them; after the literal rule (Python `True` / `'a'`,
Rust `true` / `"a"`), each remaining difference is classified into the
recorded categories of `rust/SPIKE.md` (decision 3, "Departures", decisions 4,
5 and 7) from both sides' sections and the query. Differences matching no
category are printed verbatim; the exit status is 1 if there are any.
"""

import argparse
import ast
import collections
import json
import random
import re
import subprocess
import sys
from pathlib import Path

PYTHON_DIR = Path(__file__).resolve().parent.parent
ROOT = PYTHON_DIR.parent
RUST_BIN = ROOT / "rust/target/release/nql"
CORPUS = ROOT / "rust/corpus/corpus.json"

IDENTS = ["a", "b", "x", "xs", "it", "students", "name", "_t9", "é", "日本", "ab1", "Z"]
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


def space(rng):
    return rng.choice(SPACES)


def random_tokens(rng):
    parts = []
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


def sp(rng):
    return rng.choice([" ", "", "\t", "\n", "  ", "\r\n", " "])


def expr(rng, depth):
    """A query built from the grammar (mostly valid, sometimes not)."""
    if depth <= 0:
        return rng.choice(IDENTS[:7] + NUMBERS[:9] + STRINGS[:5] + ["true", "false"])
    choice = rng.randrange(18)
    sub = lambda: expr(rng, depth - 1)  # noqa: E731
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
            return f"{sub()}{sp(rng)}|{sp(rng)}{rng.choice(['', 'x => ', 'it => '])}{sub()}"
        case 6:
            return f"-{sub()}"
        case 7:
            return f"{sub()}.{rng.choice(IDENTS[:6])}"
        case 8:
            return f"{sub()}.{{{fields(rng, depth - 1)}}}"
        case 9:
            return f"{sub()}.({rng.choice(['', 'x => '])}{sub()})"
        case 10:
            return f"{sub()}[{rng.choice(['', 'x => '])}{sub()}]"
        case 11:
            return f"{sub()}!"
        case 12:
            return f"[{elements(rng, depth - 1)}]"
        case 13:
            return f"{{{rng.choice(['', 'x => '])}{fields(rng, depth - 1)}}}"
        case 14:
            return f"{rng.choice(['f', 'count', 'sum', 'group'])}({args(rng, depth - 1)})"
        case 15:
            return f"({sub()})"
        case 16:
            return f"{sub()}.{rng.choice(IDENTS[:4])}.{rng.choice(IDENTS[:4])}"
        case _:
            return f"{sub()}{rng.choice(['', ' -- c\n'])}"


def comma(rng):
    return rng.choice([",", ",", ",", ", ", " , ", ",,", ",\n"])


def elements(rng, depth):
    n = rng.randint(0, 3)
    return "".join(expr(rng, depth) + comma(rng) for _ in range(n))[
        : -1 if n and rng.random() < 0.5 else None
    ]


def fields(rng, depth):
    out = []
    for _ in range(rng.randint(0, 3)):
        match rng.randrange(4):
            case 0:
                out.append("*")
            case 1:
                out.append(f"{rng.choice(IDENTS + KEYWORDS)}: {expr(rng, depth)}")
            case _:
                out.append(expr(rng, depth))
    return "".join(f + comma(rng) for f in out).rstrip(", ") + rng.choice(["", ",", ",,"])


def args(rng, depth):
    out = [expr(rng, depth) for _ in range(rng.randint(0, 2))]
    out += [
        f"{rng.choice(IDENTS[:4] + KEYWORDS)}: {expr(rng, depth)}" for _ in range(rng.randint(0, 2))
    ]
    if rng.random() < 0.2:
        rng.shuffle(out)
    return rng.choice([", ", ",", ",,"]).join(out) + rng.choice(["", ",", ",,"])


def mutate(rng, query):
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


def deep_queries():
    return [
        "{x" + ".{a}" * 255 + "}",
        "{x.{a}" + "[1]" * 255 + "}",
        "+".join(["1"] * 257),
        "[" * 300 + "]" * 300,
    ]


def generate(count, seed):
    rng = random.Random(seed)
    corpus = [q for family in json.loads(CORPUS.read_text())["families"] for q in family["queries"]]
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


def probe(command, cwd, queries):
    stdin = "".join(json.dumps(q) + "\n" for q in queries)
    done = subprocess.run(
        command, cwd=cwd, input=stdin, capture_output=True, text=True, check=False
    )
    lines = [json.loads(line) for line in done.stdout.split("\n") if line.strip()]
    if len(lines) != len(queries):
        sys.exit(
            f"{command}: {len(lines)} outputs for {len(queries)} queries\n{done.stderr[-2000:]}"
        )
    return lines


def literal_rule(text):
    """Python's `literal 'a'` / `True` as the Rust AST writes them."""
    out = []
    for line in text.split("\n"):
        m = re.match(r"^(\s*literal )(.*)( @\d+:\d+)$", line, re.S)
        if m:
            try:
                value = ast.literal_eval(m.group(2))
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


def head(side):
    first = side["text"].split("\n")[0].strip()
    return re.sub(r" at line \d+, column \d+", "", first)


KEYWORD_PREFIX = re.compile(r"(?<![A-Za-z_])(and|or|not|true|false)[A-Za-z0-9_]")
KEYWORD_COLON = re.compile(r"\b(and|or|not|true|false)\s*(--[^\r\n]*[\r\n]\s*)*:")
BIG_INT = re.compile(r"(?<![A-Za-z0-9_.])\d{19,}")


LINE_BREAKS = "\x0b\x0c\x1c\x1d\x1e\x85\u2028\u2029"


def classify(query, py, rs, python_text):
    """The recorded category of a difference, or None."""
    p, r = py["section"], rs["section"]
    if (
        p == r == "ast"
        and any(c in query for c in LINE_BREAKS)
        and python_text.replace(" ", "") == rs["text"].replace(" ", "")
    ):
        return (
            "line break inside a literal: Rust writes it raw, Python's repr escapes it (decision 2)"
        )
    if p == "crash":
        return "python crash (decision 5)"
    if r == "parse error" and rs["text"].lstrip().startswith("expression nested too deeply"):
        return "depth limit 256 (decision 5)"
    if (
        p == r == "parse error"
        and head(rs) in {f"unexpected token '{k}'" for k in ("and", "or", "not", "true", "false")}
        and head(py) != head(rs)
    ):
        return "keyword where only a name fits, Lark's contextual lexer (decision 3)"
    if p == "parse error" and r == "parse error" and "=>" in query:
        return "=> one token (decision 3)"
    if p == "parse error" and r == "parse error" and re.search(r"\.\d", query):
        return "x.1 token split (decision 3)"
    if KEYWORD_PREFIX.search(query):
        return "keyword prefix of a name: `1 andy` (decision 3)"
    if KEYWORD_COLON.search(query):
        return "keyword before ':' (decision 3)"
    if "\\" in query and (
        (p == "ast" and r == "parse error")
        or (p == "parse error" and r == "ast")
        or (p == r == "parse error")
    ):
        return "text escapes (decision 4)"
    if BIG_INT.search(query) and (p == "ast" or p == "parse error") and r == "parse error":
        return "int literal beyond 64 bits (decision 7)"
    return None


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--count", type=int, default=50000)
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--show", type=int, default=2, help="examples per category")
    parser.add_argument("--chunk", type=int, default=5000)
    args = parser.parse_args()

    queries = generate(args.count, args.seed)
    py, rs = [], []
    for start in range(0, len(queries), args.chunk):
        chunk = queries[start : start + args.chunk]
        py += probe(["uv", "run", "python", "tools/parse_probe.py"], PYTHON_DIR, chunk)
        rs += probe([str(RUST_BIN), "parse-probe"], ROOT, chunk)

    same = both_ok = 0
    categories = collections.defaultdict(list)
    unclassified = collections.defaultdict(list)
    for query, p, r in zip(queries, py, rs, strict=True):
        if p["section"] == "ast" and r["section"] == "ast":
            both_ok += 1
        text = literal_rule(p["text"]) if p["section"] == "ast" else p["text"]
        if p["section"] == r["section"] and text == r["text"]:
            same += 1
            continue
        category = classify(query, p, r, text)
        entry = (query, text, r["text"])
        key = f"{p['section']} / {r['section']}"
        if category is None:
            unclassified[key].append(entry)
        else:
            categories[category].append(entry)

    print(
        f"{len(queries)} queries: {same} identical ({both_ok} parse in both), "
        f"{sum(map(len, categories.values()))} in recorded categories, "
        f"{sum(map(len, unclassified.values()))} unclassified"
    )
    for category, entries in sorted(categories.items(), key=lambda kv: -len(kv[1])):
        print(f"  {len(entries):6}  {category}")
    for key, entries in sorted(unclassified.items(), key=lambda kv: -len(kv[1])):
        print(f"UNCLASSIFIED {len(entries)} (python / rust: {key})")
        for query, python_text, rust_text in entries[: args.show * 5]:
            print(f"  query  {json.dumps(query)}")
            print(f"  python {json.dumps(python_text)}")
            print(f"  rust   {json.dumps(rust_text)}")
    sys.exit(1 if unclassified else 0)


if __name__ == "__main__":
    main()
