"""Type values and their surface syntax.

In NQL a type expression — `int`, `struct(name: text)`, `text[]` — is an
ordinary expression in the one grammar, inferred to type `TypeType`. Its
*value* is a **`TypeValue`**: an alignment-free shape (scalar / struct /
array) that says nothing about row-axis identity.

A `TypeValue` is the pivot between the written form and the planner's
cardinality-bearing `NqlType`:

- `const_eval_type(ast)` / `parse_type(str)` produce a `TypeValue`.
- `lower(tv)` mints a fresh `Alignment` per array axis to build an
  `NqlType` (schema construction — the only place alignments are created).
- `abstract(nql_type)` drops alignments, folding `cardinality` length into
  `ArrayShape` nesting — the inverse of `lower` up to alignment identity.
- `render_type(tv)` / `render_nql_type(t)` print the surface form.

The exact round trip is on strings: `render_type(parse_type(s)) == s`.
"""

from __future__ import annotations

from dataclasses import dataclass
from typing import TYPE_CHECKING, TypeGuard

from nql import types
from nql.errors import AnnotationError
from nql.planner import ast

if TYPE_CHECKING:
    from nql.planner.parser import Parser

_SCALARS: dict[str, type[types.ScalarType]] = {
    "int": types.IntType,
    "text": types.TextType,
    "float": types.FloatType,
    "bool": types.BoolType,
    "timestamp": types.TimestampType,
}
_SCALAR_NAMES: dict[type[types.ScalarType], str] = {v: k for k, v in _SCALARS.items()}


def scalar_type_value(name: str) -> ScalarShape | None:
    """The `ScalarShape` for a built-in scalar type name (`int`, `text`, ...),
    or `None` if `name` is not one. The annotator uses this to recognise a
    bare scalar type name used as a *value*, after scope resolution has failed
    to bind it (so a local binding still shadows the type name)."""
    kind = _SCALARS.get(name)
    return ScalarShape(kind) if kind is not None else None


# --- The alignment-free type IR ---------------------------------------------


@dataclass(frozen=True)
class ScalarShape:
    kind: type[types.ScalarType]


@dataclass(frozen=True)
class StructShape:
    fields: tuple[tuple[str, TypeValue], ...]


@dataclass(frozen=True)
class ArrayShape:
    inner: TypeValue


type TypeValue = ScalarShape | StructShape | ArrayShape


def is_type_value(obj: object) -> TypeGuard[TypeValue]:
    """Whether `obj` is a runtime type value (a `TypeValue` shape). The single
    home for this test, used wherever a `Value` may carry a type — the JSON
    serializer and the LQP debug formatter."""
    return isinstance(obj, ScalarShape | StructShape | ArrayShape)


# --- AST (type expression) -> TypeValue -------------------------------------


def const_eval_type(node: ast.Expression) -> TypeValue:
    """Evaluate a type expression to its `TypeValue`. No catalog or scope
    needed — type expressions reference only the built-in scalars and the
    `struct(...)` / `[]` constructors. Raises `AnnotationError` if `node` is
    not a valid type expression."""
    match node:
        case ast.NameRef(name=name):
            kind = _SCALARS.get(name)
            if kind is None:
                valid = ", ".join(_SCALARS)
                raise AnnotationError(f"unknown type {name!r}; expected one of: {valid}", node.span)
            return ScalarShape(kind)
        case ast.StructTypeExpr(fields=fields):
            seen: set[str] = set()
            out: list[tuple[str, TypeValue]] = []
            for f in fields:
                if f.name in seen:
                    raise AnnotationError(f"duplicate field {f.name!r}", f.span)
                seen.add(f.name)
                out.append((f.name, const_eval_type(f.expr)))
            return StructShape(tuple(out))
        case ast.ArrayTypeExpr(inner=inner):
            return ArrayShape(const_eval_type(inner))
        case _:
            raise AnnotationError("expected a type expression", node.span)


# --- TypeValue <-> NqlType --------------------------------------------------


def lower(tv: TypeValue) -> types.NqlType:
    """Instantiate a `TypeValue` as an `NqlType`, minting one fresh
    `Alignment` per array axis. This is the only place row axes are
    created from written types (schema construction)."""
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


def abstract(nql_type: types.NqlType) -> TypeValue:
    """Drop alignment identity from an `NqlType`, folding each cardinality
    axis into an `ArrayShape`. Inverse of `lower` up to alignment identity."""
    match nql_type:
        case types.StructType(fields=fields):
            shape: TypeValue = StructShape(tuple((f.name, abstract(f.field_type)) for f in fields))
        case types.TypeType():
            raise AssertionError("a TypeType has no surface shape")
        case _:
            shape = ScalarShape(type(nql_type))
    for _ in nql_type.cardinality:
        shape = ArrayShape(shape)
    return shape


# --- Rendering --------------------------------------------------------------


def render_type(tv: TypeValue) -> str:
    """Render a `TypeValue` in surface syntax; the inverse of `parse_type`."""
    match tv:
        case ScalarShape(kind=kind):
            return _SCALAR_NAMES[kind]
        case StructShape(fields=fields):
            inner = ", ".join(f"{name}: {render_type(value)}" for name, value in fields)
            return f"struct({inner})"
        case ArrayShape(inner=inner):
            return f"{render_type(inner)}[]"


def render_nql_type(nql_type: types.NqlType) -> str:
    """Render an `NqlType` in surface syntax (alignment-free)."""
    return render_type(abstract(nql_type))


# --- Parsing entry points ---------------------------------------------------

_parser: Parser | None = None


def _parse(text: str) -> ast.Expression:
    # Lazy so importing this module (e.g. from the annotator) does not build
    # the Lark parser; only `parse_type`/`schema_type` callers pay for it.
    global _parser
    if _parser is None:
        from nql.planner.parser import Parser

        _parser = Parser()
    return _parser.parse(text)


def parse_type(text: str) -> TypeValue:
    """Parse surface type syntax into a `TypeValue` (no alignments minted)."""
    return const_eval_type(_parse(text))


def schema_type(text: str) -> types.NqlType:
    """Parse surface type syntax and instantiate it as a schema `NqlType`,
    minting fresh alignments. Use when registering catalog entries."""
    return lower(parse_type(text))
