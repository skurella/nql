"""Building types from surface type strings — a test convenience.

A type expression (`int`, `struct(...)`, `text[]`) is ordinary NQL, so there is
no separate type evaluator here: `parse_type` runs the string through the real
pipeline (parse -> annotate -> build -> execute) and takes the resulting type
value. `lower` then instantiates that value as a schema `NqlType`, minting
alignments — production has no `TypeValue` -> `NqlType` path yet (a future `::`
cast would own it), so `lower` lives here for now.

- `parse_type(s)` executes `s` and returns the resulting `TypeValue`.
- `lower(tv)` mints a fresh `Alignment` per array axis to build an `NqlType`.
- `schema_type(s)` = `lower(parse_type(s))`, used to register catalog entries.

The exact round trip is on strings: `render_type(parse_type(s)) == s`.
"""

from __future__ import annotations

from nql import types
from nql.catalog import SchemaCatalog
from nql.exec.executor import Executor
from nql.planner.annotator import Annotator
from nql.planner.lqp_builder import Builder
from nql.planner.parser import Parser
from nql.type_syntax import ArrayShape, ScalarShape, StructShape, TypeValue, is_type_value

_parser: Parser | None = None


def parse_type(text: str) -> TypeValue:
    """Evaluate a type expression to its `TypeValue` by running it through the
    real pipeline. Raises if `text` is not (or does not evaluate to) a type."""
    global _parser
    if _parser is None:
        _parser = Parser()
    node = _parser.parse(text)
    catalog = SchemaCatalog()
    annotator = Annotator(catalog)
    annotator.annotate(node)
    lqp_root = Builder(annotator).build(node)
    result = Executor(catalog).execute(lqp_root)
    assert is_type_value(result), f"{text!r} is not a type expression"
    return result


def lower(tv: TypeValue) -> types.NqlType:
    """Instantiate a `TypeValue` as an `NqlType`, minting one fresh `Alignment`
    per array axis (schema construction)."""
    depth = 0
    while isinstance(tv, ArrayShape):
        depth += 1
        tv = tv.inner
    cardinality = tuple(types.Alignment() for _ in range(depth))
    match tv:
        case ScalarShape(kind=kind):
            return kind(cardinality=cardinality)
        case StructShape(fields=fields):
            return types.StructType(
                fields=tuple(types.FieldDef(name, lower(value)) for name, value in fields),
                cardinality=cardinality,
            )


def schema_type(text: str) -> types.NqlType:
    """Parse surface type syntax and instantiate it as a schema `NqlType`,
    minting fresh alignments. Use when registering catalog entries."""
    return lower(parse_type(text))
