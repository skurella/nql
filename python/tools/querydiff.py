"""Differential query testing: run the same queries on two revisions and
report every query whose outcome differs.

It does not know the right answer to any query; it finds where two
versions disagree. For a refactor the target is no difference; for a
behaviour change every difference is accounted for (AGENTS.md: "A semantic
change reports a before/after comparison").

The queries are the test corpus (every short string literal under
`tests/`, run on the university catalog, and the families and equivalence
lists of `tests/queries.py` whose catalog is the optional or the casts one,
each run on its catalog as the tests run them) plus queries generated at
random, with a fixed seed:

- over the university catalog's schema: projections, value projections,
  filters, pipes, `group` with `by:` and `into:`, `single`, struct literals,
  list literals, `*`, and binders, often named like a field, at several depths;
- over the casts catalog: arithmetic, comparisons (of numbers, text, bools,
  NaN and structs), `??`, `!`, aggregates and `sort`, mixing ints, floats
  and optional ints, at top level and inside projections, filters, `group`
  keys and `into:`, pipes, struct literals and binders, with literals that
  include ints above 2^53.

Each generator tracks types, so most queries are well typed and reach deep
code; a few are deliberately wrong, to exercise errors.

Run from `python/`:

    uv run python tools/querydiff.py compare origin/main
    uv run python tools/querydiff.py compare origin/main --generated 20000 --numeric 5000 --seed 3

`compare` needs a base with the optional catalog (#122 or later), and,
unless `--no-casts` leaves out the casts catalog's queries, one with the
casts catalog. It checks the base revision out in a temporary git worktree,
runs this script there with that worktree's own environment, runs it here,
and prints the differences: for each change of outcome kind (`ok`, `error`,
`parse`, `crash`, `timeout`) a count and some examples; a query that
succeeds on both is grouped by the parts of its outcome that differ
(`ok -> ok [plan, value]`). The full report is
written as JSON. `generate` and `run` are its steps, usable on their own.
"""

from __future__ import annotations

import argparse
import ast as pyast
import functools
import importlib
import importlib.util
import json
import os
import random
import signal
import subprocess
import sys
import tempfile
from collections import Counter, defaultdict
from collections.abc import Callable
from concurrent.futures import ProcessPoolExecutor
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Literal

PYTHON_DIR = Path(__file__).resolve().parent.parent

# --- Queries ------------------------------------------------------------------


def corpus_queries() -> list[str]:
    """Every short string literal in the test files: the queries the tests
    run, plus some strings that are not queries, which parse as errors."""
    queries: set[str] = set()
    for path in (PYTHON_DIR / "tests").rglob("*.py"):
        for node in pyast.walk(pyast.parse(path.read_text())):
            match node:
                case pyast.Constant(value=str(text)) if 0 < len(text) < 300:
                    if text.count("\n") < 6:
                        queries.add(text)
                case _:
                    pass
    return sorted(queries)


# The catalog a query runs on, and a query to run: its catalog and its text.
type Catalog = Literal["university", "optional", "casts"]
type Query = tuple[Catalog, str]


def family_queries(casts: bool) -> list[Query]:
    """The queries the tests run on the optional catalog and, with `casts`,
    on the casts catalog: every entry of `tests.queries.CORPUS` whose catalog
    is one of them, each on its own catalog."""
    from tests import queries

    # The university catalog's queries come from the corpus.
    found: set[Query] = set()
    for entry in queries.CORPUS:
        match entry.catalog.name:
            case "university":
                pass
            case "casts" if not casts:
                pass
            case "optional" | "casts" as name:
                found.update(on_catalog(name, entry.queries))
            case name:
                raise AssertionError(
                    f"querydiff does not know the catalog {name!r} of {entry.name!r}"
                )
    return sorted(found)


# A type, as the generator sees it: a scalar kind, a struct of fields, or a
# list of an element type.
@dataclass(frozen=True)
class Scalar:
    kind: str  # "int", "text" or "other"


@dataclass(frozen=True)
class Struct:
    fields: tuple[tuple[str, Type], ...]


@dataclass(frozen=True)
class List:
    element: Type


type Type = Scalar | Struct | List

ANY_INT = Scalar("int")
# Names a binder takes: fresh ones, and names of fields and catalog entries.
BINDER_NAMES = ["c", "l", "r", "x", "g", "title", "week", "name", "grade", "value", "courses", "it"]
FIELD_NAMES = ["a", "b", "x", "c", "n", "title", "value", "week", "name"]


def catalog_types() -> dict[str, Type]:
    """The university catalog's entries, as generator types."""
    from nql.types import default_catalog, walk
    from nql.types.element import PrimitiveType, StructType
    from nql.types.type import NqlType, cardinality_of, element_kind

    def convert(nql_type: NqlType) -> Type:
        def leave(here: NqlType, fields: dict[str, Type]) -> Type:
            match element_kind(here):
                case default_catalog.INT:
                    converted: Type = ANY_INT
                case default_catalog.TEXT:
                    converted = Scalar("text")
                case PrimitiveType():
                    converted = Scalar("other")
                case StructType():
                    converted = Struct(tuple(fields.items()))
            for _ in cardinality_of(here):
                converted = List(converted)
            return converted

        return walk.type(nql_type, leave)

    catalog = build_catalog("university")
    return {name: convert(catalog.get_type(name)) for name in catalog.names()}


def element_of(t: Type) -> Type:
    """The innermost element of `t`, under every list level."""
    while isinstance(t, List):
        t = t.element
    return t


def levels(t: Type) -> int:
    """How many list levels `t` has."""
    return 1 + levels(t.element) if isinstance(t, List) else 0


def strip(t: Type, depth: int) -> Type:
    """The element a step evaluated at `depth` is applied to: `t` under
    its first `depth` list levels."""
    for _ in range(depth):
        assert isinstance(t, List)
        t = t.element
    return t


def wrap(t: Type, depth: int) -> Type:
    """A step's result, with `t` per element at `depth`."""
    for _ in range(depth):
        t = List(t)
    return t


def first_depth(t: Type) -> int:
    """The depth of the first step after a name, or a parenthesized
    expression, of type `t`: its immediate elements when it is a list."""
    return 1 if isinstance(t, List) else 0


def next_depth(t: Type, depth: int) -> int:
    """The depth of the step after one evaluated at `depth` that gave `t`:
    one level deeper, when `t` has one."""
    return depth + 1 if levels(t) > depth else depth


def list_levels(container: Type, field_type: Type) -> Type:
    """The type of a field of `container`'s elements read from all of
    `container`: one list level per list level of `container`."""
    if isinstance(container, List):
        return List(list_levels(container.element, field_type))
    return field_type


def fields_of(t: Type) -> dict[str, Type]:
    """The fields of `t`'s innermost element."""
    element = element_of(t)
    return dict(element.fields) if isinstance(element, Struct) else {}


def element_fields(element: Type) -> dict[str, Type]:
    """The fields a step's element brings into scope: a bare field name
    `f` means `it.f`, so on a list of structs each is a list."""
    return {n: list_levels(element, ft) for n, ft in fields_of(element).items()}


# A source a step can follow: its text, its type, and the depth of the
# context a step after it is built in (a dot's body), relative to the
# enclosing context: 1 for a step on the immediate elements of a list.
type Source = tuple[str, Type, int]


class Generator:
    """Random queries over a schema. `env` maps each name in scope to its
    type; `it`, when bound, is in it too."""

    def __init__(self, schema: dict[str, Type], seed: int) -> None:
        self.schema = schema
        self.random = random.Random(seed)

    def query(self) -> str:
        return self.expression(dict(self.schema), self.random.choice([2, 3, 3, 4, 4, 5]))[0]

    def name(self, env: dict[str, Type], wanted: Callable[[Type], bool]) -> tuple[str, Type] | None:
        """A name in scope whose type satisfies `wanted`; now and then a
        wrong or hidden one, to exercise errors."""
        if self.random.random() < 0.06:
            return self.random.choice(["it", "c", "title", "value", "week"]), ANY_INT
        candidates = [(n, t) for n, t in env.items() if wanted(t)]
        return self.random.choice(candidates) if candidates else None

    def path(self, env: dict[str, Type], wanted: Callable[[Type], bool]) -> Source | None:
        """A name, or a path of up to three fields from a name, through lists
        too, whose type satisfies `wanted`; a path is sometimes written in
        parentheses."""
        for _ in range(8):
            n, t = self.random.choice(list(env.items()))
            if wanted(t) and self.random.random() < 0.6:
                return n, t, first_depth(t)
            text, depth = n, first_depth(t)
            for _ in range(self.random.randrange(1, 4)):
                fields = fields_of(t)
                if not fields:
                    break
                field, field_type = self.random.choice(list(fields.items()))
                text, t = f"{text}.{field}", list_levels(t, field_type)
                depth = next_depth(t, depth)
                if wanted(t) and self.random.random() < 0.6:
                    break
            if text != n and wanted(t):
                if self.random.random() < 0.3:
                    return f"({text})", t, first_depth(t)
                return text, t, depth
        found = self.name(env, wanted)
        return (found[0], found[1], first_depth(found[1])) if found else None

    def bind(self, env: dict[str, Type], element: Type) -> tuple[str, dict[str, Type]]:
        """The scope inside a step over `element`: its fields, and its bound
        name, `it` or a binder's. Returns the binder text and the scope."""
        inner = {**env, **element_fields(element)}
        if self.random.random() < 0.45:
            binder = self.random.choice(BINDER_NAMES)
            if binder != "it":
                inner.pop("it", None)
            inner[binder] = element
            return f"{binder} => ", inner
        inner["it"] = element
        return "", inner

    def pipe_binder(self, env: dict[str, Type], piped: Type) -> tuple[str, str, dict[str, Type]]:
        """A pipe's binder text, the name it binds and the body's scope."""
        binder = self.random.choice([*BINDER_NAMES, ""])
        inner = dict(env)
        if binder in ("", "it"):
            inner["it"] = piped
            return ("" if binder == "" else "it => "), "it", inner
        inner.pop("it", None)
        inner[binder] = piped
        return f"{binder} => ", binder, inner

    def scalar(self, env: dict[str, Type], depth: int) -> str:
        kind = self.random.randrange(8)
        # A count of a list, of a filtered list, or through a pipe.
        if depth > 0 and kind in (0, 1, 2):
            found = self.path(env, lambda t: isinstance(t, List))
            if found:
                source, t, step_depth = found
                if kind == 0:
                    return f"count({source})"
                if kind == 1 and (filtered := self.filter(env, source, t, step_depth, depth)):
                    text, _ = filtered
                    return f"count({text})"
                binder_text, name, _ = self.pipe_binder(env, t)
                return f"({source} | {binder_text}count({name}))"
        # The min, max or avg of a list of ints, null when it is empty.
        if depth > 0 and kind == 3:
            found = self.path(env, lambda t: t == List(ANY_INT))
            if found:
                return f"({self.random.choice(['min', 'max', 'avg'])}({found[0]}) ?? 0)"
        # An int field, maybe plus one.
        found = self.path(env, lambda t: t == ANY_INT)
        if found:
            return found[0] if self.random.random() < 0.7 else f"{found[0]} + 1"
        return "1"

    def predicate(self, env: dict[str, Type], depth: int) -> str:
        return f"{self.scalar(env, depth)} > {self.random.choice(['0', '1', '2', '50'])}"

    def fields(
        self,
        env: dict[str, Type],
        depth: int,
        input_fields: dict[str, Type],
        taken_before: frozenset[str] = frozenset(),
    ) -> str:
        """A struct's fields, each later one seeing the earlier ones. `*`
        stands first when written; the fields it expands (`input_fields`)
        are then in scope, and later names avoid them. A name is never
        repeated, nor one in `taken_before` (the keys before `into:`'s
        fields)."""
        inner = dict(env)
        out: list[str] = []
        taken: set[str] = set(taken_before)
        if input_fields and self.random.random() < 0.3:
            out.append("*")
            taken.update(input_fields)
            inner.update(input_fields)
        for i in range(self.random.randrange(1, 4)):
            # A shorthand field: a name in scope, taking its own name.
            if self.random.random() < 0.2:
                found = self.name(inner, lambda t: True)
                if found and found[0] != "it" and found[0] not in taken:
                    out.append(found[0])
                    taken.add(found[0])
                    continue
            name = self.random.choice(FIELD_NAMES)
            if name in taken:
                name = f"{name}{i}"
            text, field_type = self.expression(inner, depth)
            out.append(f"{name}: {text}")
            taken.add(name)
            inner[name] = field_type
        return ", ".join(out)

    def expression(self, env: dict[str, Type], depth: int) -> tuple[str, Type]:
        kind = self.random.randrange(11)
        # A name or a field path.
        if depth <= 0 or kind == 0:
            found = self.path(env, lambda t: True)
            return found[:2] if found else ("1", ANY_INT)
        # An int: a count, a field, a sum.
        if kind == 1:
            return self.scalar(env, depth), ANY_INT
        # A struct literal: it binds nothing, so its fields see the names
        # around it, `it` included, and `*` may expand the fields of `it`.
        if kind == 8:
            bound_fields = element_fields(env["it"]) if "it" in env else {}
            return f"{{{self.fields(env, depth - 1, bound_fields)}}}", Struct(())
        # A list literal, maybe followed by a step over its elements.
        if kind == 9:
            return self.list_literal(env, depth)
        # The one element of a list, often a filtered one so that some lists
        # hold exactly one; later steps continue from the element.
        if kind == 10:
            found = self.path(env, lambda t: isinstance(t, List))
            # A deliberately wrong name may come back instead of a list.
            match found:
                case (source, List() as t, step_depth):
                    if self.random.random() < 0.6:
                        filtered = self.filter(env, source, t, step_depth, depth)
                        if filtered:
                            source = filtered[0]
                    return f"single({source})", t.element
                case _:
                    pass
        # The rest step over a source: preferably a list, now and then one
        # that itself ends with a step, so the second step continues it.
        found = (
            (self.chained_source(env, depth) if self.random.random() < 0.35 else None)
            or self.path(env, lambda t: isinstance(t, List))
            or self.path(env, lambda t: True)
        )
        if not found:
            return "1", ANY_INT
        source, t, step_depth = found
        element = strip(t, step_depth)
        # A projection.
        if kind == 2:
            binder, inner = self.bind(env, element)
            struct = f"{{{binder}{self.fields(inner, depth - 1, element_fields(element))}}}"
            return f"{source}.{struct}", wrap(Struct(()), step_depth)
        # A value projection.
        if kind == 3:
            binder, inner = self.bind(env, element)
            text, value_type = self.expression(inner, depth - 1)
            return f"{source}.({binder}{text})", wrap(value_type, step_depth)
        # A filter: of the list the source's last step gives per element,
        # or of the source as a whole.
        if kind == 4 and (filtered := self.filter(env, source, t, step_depth, depth)):
            text, _ = filtered
            return text, t
        # A pipe.
        if kind == 5:
            binder_text, _, inner = self.pipe_binder(env, t)
            text, body_type = self.expression(inner, depth - 1)
            return f"({source} | {binder_text}{text})", body_type
        # A group, with or without `into:`: of a list of structs.
        if (
            kind in (6, 7)
            and isinstance(t, List)
            and isinstance(t.element, Struct)
            and t.element.fields
        ):
            return self.group(env, source, t, depth, into=kind == 7)
        return source, t

    def list_literal(self, env: dict[str, Type], depth: int) -> tuple[str, Type]:
        """A list literal of one to three elements of one type: an
        expression, then names or paths of its type, ints, or the same
        expression again; now and then one of another type, to exercise
        errors. Sometimes a value projection or a filter follows it."""
        first, element_type = self.expression(env, depth - 1)
        elements = [first]
        for _ in range(self.random.randrange(3)):
            choice = self.random.random()
            if choice < 0.05:
                elements.append('"x"')
            elif element_type == ANY_INT and choice < 0.4:
                elements.append(self.random.choice(["0", "1", "7", "1 // 0"]))
            elif choice < 0.7 and (found := self.path(env, lambda t: t == element_type)):
                elements.append(found[0])
            else:
                elements.append(first)
        text, t = f"[{', '.join(elements)}]", List(element_type)
        step = self.random.random()
        if step < 0.2:
            binder, inner = self.bind(env, element_type)
            value, value_type = self.expression(inner, depth - 1)
            return f"{text}.({binder}{value})", List(value_type)
        # A literal is a whole expression: a bracket after it filters its elements.
        if step < 0.35 and (filtered := self.filter(env, text, t, 0, depth)):
            return filtered[0], t
        return text, t

    def filter(
        self, env: dict[str, Type], source: str, t: Type, step_depth: int, depth: int
    ) -> tuple[str, int] | None:
        """A filter over `source`, of type `t`, and the depth of the context
        a step after it is built in, or None when there is no list to
        filter. A bracket applies to what is immediately on its left: after
        a step that gives a list per element it filters each of those lists;
        otherwise it filters the source as a whole, which then needs
        parentheses unless it is a name."""
        element = strip(t, step_depth)
        if isinstance(element, List):
            binder, inner = self.bind(env, element.element)
            predicate = self.predicate(inner, depth - 1)
            return f"{source}[{binder}{predicate}]", next_depth(t, step_depth)
        if not isinstance(t, List):
            return None
        binder, inner = self.bind(env, t.element)
        predicate = self.predicate(inner, depth - 1)
        whole = source if source.isidentifier() else f"({source})"
        return f"{whole}[{binder}{predicate}]", first_depth(t)

    def chained_source(self, env: dict[str, Type], depth: int) -> Source | None:
        """A list that ends with a step written without parentheses: a value
        projection, a filter, a projection followed by one of its fields, or
        a field after a parenthesized path or name."""
        if depth < 2:
            return None
        found = self.path(env, lambda t: isinstance(t, List))
        if not found:
            return None
        source, t, step_depth = found
        element = strip(t, step_depth)
        kind = self.random.randrange(4)
        if kind == 0:
            binder, inner = self.bind(env, element)
            text, value_type = self.expression(inner, depth - 1)
            result = wrap(value_type, step_depth)
            return f"{source}.({binder}{text})", result, next_depth(result, step_depth)
        if kind == 1:
            filtered = self.filter(env, source, t, step_depth, depth)
            if filtered is None:
                return None
            text, next_step_depth = filtered
            return text, t, next_step_depth
        if kind == 2:
            binder, inner = self.bind(env, element)
            text, value_type = self.expression(inner, depth - 1)
            # The projection gives one struct per element; `.m` reads its field.
            result = wrap(value_type, step_depth)
            return f"{source}.{{{binder}m: {text}}}.m", result, next_depth(result, step_depth)
        fields = fields_of(t)
        if not fields:
            return None
        field, field_type = self.random.choice(list(fields.items()))
        wrapped = source if source.startswith("(") else f"({source})"
        result = list_levels(t, field_type)
        return f"{wrapped}.{field}", result, next_depth(result, first_depth(t))

    def group(
        self, env: dict[str, Type], source: str, t: Type, depth: int, into: bool
    ) -> tuple[str, Type]:
        fields = fields_of(t)
        scalars = [(n, ft) for n, ft in fields.items() if isinstance(ft, Scalar)]
        scalars = scalars or [("k", ANY_INT)]
        key_name, key_type = self.random.choice(scalars)
        style = self.random.random()
        if style < 0.6:
            by, key = key_name, {key_name: key_type}
        elif style < 0.8:
            binder = self.random.choice(["r", "it", "grade"])
            by, key = f"{binder} => k: {binder}.{key_name}", {"k": key_type}
        else:
            by, key = f"k: it.{key_name}", {"k": key_type}
        # A group's elements leave out the fields named like a key.
        kept = tuple((n, ft) for n, ft in fields.items() if n not in key)
        elements = List(Struct(kept))
        if not into:
            group_type = List(Struct((*key.items(), ("value", elements))))
            return f"group({source}, by: {{{by}}})", group_type
        # Inside `into:`: the elements' fields as lists, the keys, and the
        # elements as `it` or a binder.
        listed: dict[str, Type] = {n: List(ft) for n, ft in kept}
        inner = {**env, **listed, **key}
        binder = self.random.choice(["", "", "g => ", "it => ", "value => "])
        bound = binder.removesuffix(" => ") or "it"
        if bound != "it":
            inner.pop("it", None)
        inner[bound] = elements
        into_fields = self.fields(inner, depth - 1, listed, frozenset(key))
        return f"group({source}, by: {{{by}}}, into: {{{binder}{into_fields}}})", List(Struct(()))


def generated_queries(count: int, seed: int) -> list[str]:
    generator = Generator(catalog_types(), seed)
    return distinct(generator.query, count, "university")


def distinct(make: Callable[[], str], count: int, catalog: Catalog) -> list[str]:
    """Up to `count` distinct queries from `make`, which may repeat itself;
    says so when it gives fewer."""
    queries: set[str] = set()
    for _ in range(count * 20):
        if len(queries) >= count:
            break
        queries.add(make())
    if len(queries) < count:
        print(f"querydiff: {len(queries)} distinct generated queries on {catalog}, not {count}")
    return sorted(queries)


# The numeric generator. A numeric type is "int" or "float", with "?"
# when it may be null; "bool" is a comparison's.
NUMERIC_LITERALS = [
    ("0", "int"),
    ("1", "int"),
    ("2", "int"),
    ("3", "int"),
    ("9007199254740993", "int"),
    ("1" + "0" * 400, "int"),  # beyond the range of a float
    ("0.0", "float"),
    ("0.5", "float"),
    ("2.0", "float"),
    ("2.5", "float"),
    ("9007199254740992.0", "float"),
    # Infinity and NaN, which comparisons order: NaN after every other float.
    ("1e400", "float"),
    ("(1e400 - 1e400)", "float"),
]
# Text values in the casts catalog's rows (`name`, `code`) and literals.
TEXTS = ["name", "code", '""', '"A"', '"Bob"', '"a"', '"12"']
ARITHMETIC = ["+", "-", "*", "/", "//", "%"]
COMPARISONS = ["=", "!=", "<", "<=", ">", ">="]
AGGREGATES = ["sum", "avg", "min", "max", "count"]
# The fields of an element of `rows` in the casts catalog, and the lists of
# numbers reachable from the top level.
ROW_FIELDS = {"mark": "int", "weight": "float", "bonus": "int?"}
TOP_LISTS = {
    "rows.mark": "int",
    "rows.weight": "float",
    "rows.bonus": "int?",
    "rows[weight > 1].mark": "int",
    "rows[false].weight": "float",
}


def numeric_result(left: str, op: str, right: str) -> str:
    """The type `left op right` has on main, or would have if it built:
    float when either side is or for `/`, optional when either side is."""
    optional = "?" if left.endswith("?") or right.endswith("?") else ""
    if op in COMPARISONS:
        return "bool" + optional
    floating = "float" in (left.rstrip("?"), right.rstrip("?")) or op == "/"
    return ("float" if floating else "int") + optional


class NumericGenerator:
    """Random queries over the casts catalog that mix ints, floats and
    optional values. Its methods take `env`, which maps each name in scope
    to its numeric type, and `lists`, which maps each list expression in
    scope to its element type."""

    def __init__(self, seed: int) -> None:
        self.random = random.Random(seed)

    def query(self) -> str:
        top = {"big": "int"}
        kind = self.random.randrange(15)
        if kind == 14:
            return self.sort()
        if kind == 13:
            return f"rows.({self.struct_comparison()})"
        if kind == 11:
            return f"rows[{self.text_or_bool_comparison(top, 2)}]"
        if kind == 12:
            return f"rows.({self.text_or_bool_comparison(top, 2)})"
        if kind == 0:
            return self.number(top, dict(TOP_LISTS), 3)[0]
        if kind == 1:
            return self.comparison(top, dict(TOP_LISTS), 3)
        # A step over the rows: each row's fields, `rows` itself still readable.
        row_env = {**top, **ROW_FIELDS}
        row_lists = {"rows.weight": "float", "rows.mark": "int"}
        if kind == 2:
            return f"rows.({self.number(row_env, row_lists, 3)[0]})"
        if kind == 3:
            fields = ", ".join(
                f"{name}: {self.number(row_env, row_lists, 2)[0]}"
                for name in ("a", "b")[: self.random.randrange(1, 3)]
            )
            return f"rows.{{name, {fields}}}"
        if kind == 4:
            return f"rows[{self.comparison(row_env, row_lists, 2)}]"
        if kind == 5:
            r_env = {**top, **{f"r.{name}": t for name, t in ROW_FIELDS.items()}}
            return f"rows.(r => {self.number(r_env, row_lists, 3)[0]})"
        if kind == 6:
            return f"group(rows, by: {{k: {self.number(row_env, {}, 2)[0]}}})"
        if kind == 7:
            into_lists = {"mark": "int", "weight": "float", "bonus": "int?"}
            into = self.number(top, into_lists, 3, aggregate=True)[0]
            return f"group(rows, by: {{code}}, into: {{s: {into}}})"
        if kind == 8:
            pipe_lists = {"it.mark": "int", "it.weight": "float", "it.bonus": "int?"}
            return f"rows | {self.number(top, pipe_lists, 3, aggregate=True)[0]}"
        if kind == 9:
            element_env = {**top, "it": "int"}
            if self.random.random() < 0.5:
                return f"xss.(it.({self.number(element_env, {}, 2)[0]}))"
            return f"xss.(it[{self.comparison(element_env, {}, 2)}])"
        # A struct literal whose second field reads the first.
        first, first_type = self.number(top, dict(TOP_LISTS), 2)
        second = self.number({**top, "a": first_type}, dict(TOP_LISTS), 2)[0]
        return f"{{a: {first}, b: {second}}}"

    def comparison(self, env: dict[str, str], lists: dict[str, str], depth: int) -> str:
        """A comparison of two numbers, each made not optional first (nearly
        always), so that a filter gets a `bool`."""
        sides = [self.present(*self.number(env, lists, depth - 1)) for _ in range(2)]
        return f"{sides[0]} {self.random.choice(COMPARISONS)} {sides[1]}"

    def text_or_bool_comparison(self, env: dict[str, str], depth: int) -> str:
        """A comparison of two texts, or of two bools, each side a
        comparison itself or a literal, in a step over the rows."""
        op = self.random.choice(COMPARISONS)
        if self.random.random() < 0.5:
            return f"{self.random.choice(TEXTS)} {op} {self.random.choice(TEXTS)}"
        row_env = {**env, **ROW_FIELDS}
        sides = [
            self.random.choice(["true", "false"])
            if self.random.random() < 0.3
            else f"({self.comparison(row_env, {}, depth)})"
            for _ in range(2)
        ]
        return f"{sides[0]} {op} {sides[1]}"

    def struct_comparison(self) -> str:
        """A comparison of two structs in a step over the rows, each of the
        same field kinds (`struct_literal`)."""
        names, kinds = self.struct_shape()
        left = self.struct_literal(names, kinds)
        right = self.struct_literal(names, kinds)
        return f"{left} {self.random.choice(COMPARISONS)} {right}"

    def struct_shape(self) -> tuple[list[str], list[str]]:
        """Field names and the kind of each: an int or a float, a text, a
        bool, a nested struct, one whose field may be null, or a list."""
        names = self.random.sample(["a", "b", "c"], self.random.randrange(0, 4))
        kinds = [
            self.random.choice(["int", "float", "text", "bool", "struct", "optional", "list"])
            for _ in names
        ]
        return names, kinds

    def struct_literal(self, names: list[str], kinds: list[str]) -> str:
        """A struct literal in a step over the rows, each field of its kind:
        a number from the row's fields (`bonus` optional) or literals, a
        text, a bool, a nested struct, one whose field may be null (`bonus`),
        or a list, which a comparison or a sort rejects. One in twenty values
        takes another kind, which a comparison rejects too."""

        def number(numeric_type: str) -> str:
            for _ in range(20):
                text, found = self.number(ROW_FIELDS, {}, 1)
                if found.rstrip("?") == numeric_type:
                    return text
            return "1" if numeric_type == "int" else "1.0"

        def value(kind: str) -> str:
            if self.random.random() < 0.05:
                kind = self.random.choice(["int", "text"])
            match kind:
                case "int" | "float":
                    return number(kind)
                case "text":
                    return self.random.choice(TEXTS)
                case "bool":
                    return self.random.choice(["true", "false", "(mark > 7)", "(bonus > 1)"])
                case "struct":
                    return f"{{x: {number('int')}}}"
                case "optional":
                    return self.random.choice(["{x: bonus}", "{x: (bonus + 1)}", "{x: 2}"])
                case _:
                    return "rows.mark"

        fields = ", ".join(
            f"{name}: {value(kind)}" for name, kind in zip(names, kinds, strict=True)
        )
        return "{" + fields + "}"

    def sort(self) -> str:
        """A `sort` over the casts catalog: of `rows` by a key struct
        (`struct_literal`, so now and then not ordered), by
        a binder, or without `by:`; of a list of numbers, optional ones
        included; of `xss`, whose elements are lists, by their count or
        without `by:` (rejected); inside a step over `xss`; or in a filter
        predicate, a pipe or `group`'s `into:`."""
        kind = self.random.randrange(9)
        if kind == 6:
            key = self.number({"it": "int"}, {}, 2)[0]
            return f"rows[count(sort(rows.mark, by: {{k: {key}}})) > 1]"
        if kind == 7:
            return f"rows | sort(it, by: {self.struct_literal(*self.struct_shape())}).mark"
        if kind == 8:
            key = self.struct_literal(*self.struct_shape())
            return f"group(rows, by: {{code}}, into: {{m: sort(it, by: {key}).mark}})"
        if kind == 0:
            return f"sort(rows, by: {self.struct_literal(*self.struct_shape())}).name"
        if kind == 1:
            r_env = {f"r.{name}": t for name, t in ROW_FIELDS.items()}
            return f"sort(rows, by: {{r => k: {self.number(r_env, {}, 2)[0]}}}).name"
        if kind == 2:
            return self.random.choice(["sort(rows).name", "sort(rows.{mark, name}).name"])
        if kind == 3:
            return f"sort({self.random.choice(list(TOP_LISTS))})"
        if kind == 4:
            return self.random.choice(
                ["sort(xss, by: {n: count(it)})", "sort(xss)", "sort(xss, by: {s: sum(it)})"]
            )
        return f"xss.(sort(it, by: {{k: {self.number({'it': 'int'}, {}, 2)[0]}}}))"

    def present(self, text: str, numeric_type: str) -> str:
        if numeric_type.endswith("?") and self.random.random() < 0.95:
            return f"({text} ?? {self.random.choice(NUMERIC_LITERALS)[0]})"
        return text

    def aggregate(self, lists: dict[str, str]) -> tuple[str, str]:
        """An aggregate of one of `lists`, typed as on main: `count` and
        `sum` are not optional; `min`, `max` and `avg` are, null on an empty
        list. Only `count` takes optional elements, so a list of them nearly
        always gets it."""
        source, element = self.random.choice(list(lists.items()))
        if element.endswith("?") and self.random.random() < 0.9:
            function = "count"
        else:
            function = self.random.choice(AGGREGATES)
        match function:
            case "count":
                result = "int"
            case "sum":
                result = element
            case "avg":
                result = "float?"
            case _:
                result = element.rstrip("?") + "?"
        return f"{function}({source})", result

    def operator(self, left: str, right: str) -> str:
        """An arithmetic operator; `//` on a float is rejected, so it comes
        up only now and then there."""
        op = self.random.choice(ARITHMETIC)
        floating = "float" in (left.rstrip("?"), right.rstrip("?"))
        if op == "//" and floating and self.random.random() < 0.9:
            op = self.random.choice(["+", "-", "*", "/", "%"])
        return op

    def number(
        self, env: dict[str, str], lists: dict[str, str], depth: int, aggregate: bool = False
    ) -> tuple[str, str]:
        """A numeric expression and its type. With `aggregate`, it starts
        with an aggregate of one of `lists`."""
        kind = 0 if aggregate else self.random.randrange(8)
        if (kind == 0 or depth <= 0) and lists and (aggregate or self.random.random() < 0.5):
            text, result = self.aggregate(lists)
            if aggregate and depth > 0 and self.random.random() < 0.6:
                other, other_type = self.number(env, lists, depth - 1)
                op = self.operator(result, other_type)
                return f"({text} {op} {other})", numeric_result(result, op, other_type)
            return text, result
        if depth <= 0 or kind in (0, 1):
            if env and self.random.random() < 0.6:
                return self.random.choice(list(env.items()))
            return self.random.choice(NUMERIC_LITERALS)
        operand, operand_type = self.number(env, lists, depth - 1)
        if kind == 2:
            # Parenthesized: `--` starts a comment.
            return f"(-{operand})", operand_type
        if kind == 3:
            # `??` on an optional left side; now and then on one that is not.
            fallback, fallback_type = self.number(env, lists, depth - 1)
            if operand_type.endswith("?") or self.random.random() < 0.1:
                result = numeric_result(operand_type.rstrip("?"), "+", fallback_type)
                return f"({operand} ?? {fallback})", result
            return operand, operand_type
        if kind == 4 and operand_type.endswith("?"):
            return f"({operand})!", operand_type.rstrip("?")
        other, other_type = self.number(env, lists, depth - 1)
        op = self.operator(operand_type, other_type)
        return f"({operand} {op} {other})", numeric_result(operand_type, op, other_type)


def numeric_queries(count: int, seed: int) -> list[str]:
    return distinct(NumericGenerator(seed).query, count, "casts")


# --- Running ------------------------------------------------------------------


class _Timeout(BaseException):
    """Not an `Exception`, so no `except Exception` in the code under test
    swallows it."""


def _alarm(signum: int, frame: object) -> None:
    raise _Timeout


# The parts of an `ok` outcome, in order.
OK_PARTS = ("kind", "type", "plan", "hovers", "graph", "value")


def check_imports(queries: list[Query]) -> None:
    """Fail clearly when the revision being run lacks a module this script
    reads (it needs the `nql/planner/lqp` package, #102 or later, for the
    optional catalog's queries `tests/optional_catalog.py`, #122, and for
    the casts catalog's queries `CATALOGS` with a casts entry, or
    `build_casts_catalog` before it). A base without the casts catalog is
    found only when its own run starts."""
    modules = [
        "nql.planner.lqp.builder",
        "nql.planner.lqp.format",
        "nql.tooling.plan_graph",
        "nql.tooling.type_spans",
    ]
    has_catalogs = importlib.util.find_spec("tests.catalogs") is not None
    if not has_catalogs:  # before tests/catalogs.py
        modules.append("tests.catalog")
        if any(catalog == "optional" for catalog, _ in queries):
            modules.append("tests.optional_catalog")
    try:
        for module in modules:
            importlib.import_module(module)
    except ImportError as error:
        sys.exit(f"querydiff: this revision lacks a module it reads: {error}")
    on_casts = any(catalog == "casts" for catalog, _ in queries)
    if on_casts and not (
        has_catalogs and has_casts_catalog(importlib.import_module("tests.catalogs"))
    ):
        sys.exit(
            "querydiff: this revision has no casts catalog; leave out its queries with --no-casts"
        )


def has_casts_catalog(catalogs: Any) -> bool:
    """Whether the revision's `tests.catalogs` has the casts catalog."""
    if hasattr(catalogs, "CATALOGS"):
        return "casts" in catalogs.CATALOGS
    return hasattr(catalogs, "build_casts_catalog")


def build_catalog(catalog: Catalog) -> Any:
    """The catalog a query runs on, from the revision being run: through
    `CATALOGS` where it has one, else by the builders of older bases."""
    if importlib.util.find_spec("tests.catalogs") is not None:
        catalogs: Any = importlib.import_module("tests.catalogs")
        if hasattr(catalogs, "CATALOGS"):
            return catalogs.CATALOGS[catalog].build()
        match catalog:
            case "university":
                return catalogs.build_university_catalog()
            case "optional":
                return catalogs.build_optional_catalog()
            case "casts":
                return catalogs.build_casts_catalog()
    # Revisions before tests/catalogs.py.
    match catalog:
        case "university":
            old: Any = importlib.import_module("tests.catalog")
            return old.build_test_catalog(old.build_catalog_alignments())
        case "optional":
            old = importlib.import_module("tests.optional_catalog")
            return old.build_optional_catalog()
        case "casts":
            raise AssertionError("check_imports rejects the casts catalog here")


@functools.cache
def parser() -> Any:
    """One parser per process: building one compiles the grammar, which costs
    far more than parsing a query."""
    from nql.planner.parser import Parser

    return Parser()


def outcome(catalog: Catalog, query: str) -> list[Any]:
    """What one query does on the named catalog: `["parse", message]`,
    `["error", message]`, `["ok", type, plan, hovers, plan graph, value]`,
    `["crash", ...]` or `["timeout"]`. Every part comes from the revision
    being run."""
    from nql.error_format import format_error
    from nql.errors import AnnotationError, ExecutionError, NqlError, ParseError
    from nql.exec.executor import Executor
    from nql.planner.lqp.builder import Builder
    from nql.planner.lqp.format import TypeFormatter, format_lqp
    from nql.tooling.plan_graph import lqp_graph
    from nql.tooling.type_spans import typed_spans

    # Parse and build; a failure there is the outcome.
    schema = build_catalog(catalog)
    try:
        node = parser().parse(query)
    except ParseError as error:
        return ["parse", format_error(error, query)]
    builder = Builder(schema)
    try:
        root = builder.build(node)
    except AnnotationError as error:
        return ["error", format_error(error, query)]
    # What the playground shows: hovers and the plan graph.
    formatter = TypeFormatter()
    hovers = [[repr(span), formatter.format(t)] for span, t in typed_spans(node, builder)]
    graph = json.dumps(
        lqp_graph(root, source_span=builder.source_span), default=repr, sort_keys=True
    )
    # Execute; a run-time error is part of an `ok` outcome.
    try:
        value = repr(Executor(schema).execute(root))
    except ExecutionError as error:
        value = f"run-time error: {error}"
    except NqlError as error:
        value = f"error: {format_error(error, query)}"
    finally:
        # A revision whose executor memoizes per method leaks values across
        # runs unless its cache is cleared; newer ones memoize per instance.
        cache_clear = getattr(Executor.execute, "cache_clear", None)
        if cache_clear is not None:
            cache_clear()
    return ["ok", formatter.format(root.output_type), format_lqp(root), hovers, graph, value]


TIMEOUT_SECONDS = 10


def _worker_start() -> None:
    signal.signal(signal.SIGALRM, _alarm)


# A query's outcome, with the query: its catalog, its text and what it did.
type Row = tuple[Catalog, str, list[Any]]


def _guarded_outcome(to_run: Query) -> Row:
    catalog, query = to_run
    signal.alarm(TIMEOUT_SECONDS)
    try:
        return catalog, query, outcome(catalog, query)
    except _Timeout:
        return catalog, query, ["timeout"]
    except Exception as error:  # A crash is a finding, not a stop.
        return catalog, query, ["crash", f"{type(error).__name__}: {error}"[:500]]
    finally:
        signal.alarm(0)


def run(queries: list[Query]) -> list[Row]:
    """Every query's `[catalog, query, outcome]`, run in one process per
    CPU. A worker that dies fails the run (`BrokenProcessPool`) rather than
    hanging it."""
    check_imports(queries)
    with ProcessPoolExecutor(initializer=_worker_start) as pool:
        return list(pool.map(_guarded_outcome, queries, chunksize=50))


# --- Comparing ----------------------------------------------------------------


def compare_outcomes(base: list[Row], head: list[Row], examples: int) -> dict[str, Any]:
    """Per change of outcome kind (`ok -> error`, ...), or for two `ok`
    outcomes per set of parts that differ (`ok -> ok [plan, value]`), the
    number of queries and some examples."""
    changed: dict[str, list[dict[str, Any]]] = defaultdict(list)
    head_outcomes = {(catalog, query): result for catalog, query, result in head}
    kinds = Counter(result[0] for result in head_outcomes.values())
    for catalog, query, before in base:
        after = head_outcomes[catalog, query]
        if before != after:
            key = f"{before[0]} -> {after[0]}"
            if before[0] == after[0] == "ok":
                key += f" [{', '.join(differing_parts(before, after))}]"
            changed[key].append({"catalog": catalog, "query": query, "base": before, "head": after})
    return {
        "queries": len(base),
        "head_outcomes": dict(kinds),
        "differences": {key: len(items) for key, items in sorted(changed.items())},
        "examples": {key: items[:examples] for key, items in sorted(changed.items())},
        "all": dict(changed),
    }


def differing_parts(before: list[Any], after: list[Any]) -> list[str]:
    """For two `ok` outcomes, the names of the parts that differ."""
    return [name for name, a, b in zip(OK_PARTS, before, after, strict=True) if a != b]


def short(result: list[Any]) -> str:
    match result:
        case ["ok", type_text, *_, value]:
            return f"ok {type_text} = {value[:120]}"
        case [kind, message]:
            return f"{kind}: {message.splitlines()[0][:120]}"
        case _:
            return result[0]


def print_report(report: dict[str, Any]) -> None:
    print(f"{report['queries']} queries; outcomes here: {report['head_outcomes']}")
    if not report["differences"]:
        print("No differences.")
        return
    for key, count in report["differences"].items():
        print(f"\n{key}: {count}")
        for item in report["examples"][key]:
            on = "" if item["catalog"] == "university" else f"  (on the {item['catalog']} catalog)"
            print(f"  {item['query']}{on}")
            print(f"    base: {short(item['base'])}")
            print(f"    head: {short(item['head'])}")


def all_queries(generated: int, numeric: int, seed: int, casts: bool) -> list[Query]:
    on_university = sorted(set(corpus_queries()) | set(generated_queries(generated, seed)))
    queries = on_catalog("university", on_university) + family_queries(casts)
    if casts:
        queries += on_catalog("casts", numeric_queries(numeric, seed))
    return list(dict.fromkeys(queries))


def on_catalog(catalog: Catalog, queries: list[str]) -> list[Query]:
    return [(catalog, query) for query in queries]


def compare(
    base_revision: str,
    generated: int,
    numeric: int,
    seed: int,
    casts: bool,
    examples: int,
    out: Path,
) -> None:
    queries = all_queries(generated, numeric, seed, casts)
    repo = PYTHON_DIR.parent
    # Each run uses its own checkout's environment, never an inherited one.
    env = {
        k: v for k, v in os.environ.items() if k not in ("VIRTUAL_ENV", "UV_PROJECT_ENVIRONMENT")
    }
    with tempfile.TemporaryDirectory() as tmp:
        tmp_dir = Path(tmp)
        queries_file = tmp_dir / "queries.json"
        queries_file.write_text(json.dumps(queries))
        worktree = tmp_dir / "base"
        added = subprocess.run(
            ["git", "-C", str(repo), "worktree", "add", "--detach", str(worktree), base_revision],
            capture_output=True,
            text=True,
        )
        if added.returncode != 0:
            sys.exit(f"querydiff: cannot check out {base_revision!r}: {added.stderr.strip()}")
        try:
            # The base in its worktree, then this checkout, on the same queries.
            base_python = worktree / "python"
            subprocess.run(
                ["uv", "sync", "--quiet", "--extra", "dev"], cwd=base_python, env=env, check=True
            )
            outcomes: dict[str, list[Row]] = {}
            for name, directory in (("base", base_python), ("head", PYTHON_DIR)):
                result = tmp_dir / f"{name}.json"
                ran = subprocess.run(
                    ["uv", "run", "python", __file__, "run", str(queries_file), str(result)],
                    cwd=directory,
                    env=env,
                )
                if ran.returncode != 0:
                    sys.exit(f"querydiff: the {name} run failed (its error is above)")
                outcomes[name] = json.loads(result.read_text())
        finally:
            # Unregister the worktree; a failure here must not hide the first.
            subprocess.run(
                ["git", "-C", str(repo), "worktree", "remove", "--force", str(worktree)],
                check=False,
            )
    report = compare_outcomes(outcomes["base"], outcomes["head"], examples)
    out.write_text(json.dumps(report, indent=1))
    print_report(report)
    print(f"\nFull report: {out}")


def main() -> None:
    argument_parser = argparse.ArgumentParser(description="Differential query testing.")
    commands = argument_parser.add_subparsers(dest="command", required=True)
    compare_command = commands.add_parser(
        "compare", help="compare a base revision with this checkout"
    )
    compare_command.add_argument("base", help="a git revision, e.g. origin/main")
    generate_command = commands.add_parser("generate", help="write the queries as JSON")
    generate_command.add_argument("out", type=Path)
    for command in (compare_command, generate_command):
        command.add_argument("--generated", type=int, default=5000)
        command.add_argument("--numeric", type=int, default=2000)
        command.add_argument("--seed", type=int, default=1)
        command.add_argument(
            "--no-casts",
            dest="casts",
            action="store_false",
            help="leave out the casts catalog's queries, for a base without that catalog",
        )
    compare_command.add_argument("--examples", type=int, default=5)
    compare_command.add_argument("--out", type=Path, default=Path("querydiff-report.json"))
    run_command = commands.add_parser("run", help="run queries in this checkout")
    run_command.add_argument("queries", type=Path)
    run_command.add_argument("out", type=Path)
    args = argument_parser.parse_args()

    # `run` reads the code of the checkout it runs in; the others read this one.
    sys.path.insert(0, str(Path.cwd() if args.command == "run" else PYTHON_DIR))
    match args.command:
        case "compare":
            compare(
                args.base,
                args.generated,
                args.numeric,
                args.seed,
                args.casts,
                args.examples,
                args.out,
            )
        case "generate":
            queries = all_queries(args.generated, args.numeric, args.seed, args.casts)
            args.out.write_text(json.dumps(queries))
        case "run":
            pairs = json.loads(args.queries.read_text())
            args.out.write_text(json.dumps(run([(catalog, query) for catalog, query in pairs])))
        case _:
            raise AssertionError(args.command)


if __name__ == "__main__":
    main()
