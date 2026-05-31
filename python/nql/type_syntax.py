"""Type values: the runtime representation of an NQL type.

In NQL a type expression — `int`, `struct(name: text)`, `text[]` — is an
ordinary expression in the one grammar, inferred to type `TypeType`. Its
*value* is a **`TypeValue`**: an alignment-free shape (scalar / struct /
array) that says *what* the type is, carrying no row-axis identity.

This module is just that value and the two operations prod needs on it:
`render_type` prints a `TypeValue` in surface form (used by the JSON
serializer and the LQP debug formatter), and `scalar_type_value` recognises a
bare scalar type name used as a value. The annotator builds `TypeValue`s while
walking type expressions; constructing them from surface *strings* (parsing,
lowering to `NqlType`) is a test convenience and lives in `tests/type_strings`.
"""

from __future__ import annotations

from dataclasses import dataclass
from typing import TypeGuard

from nql import types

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


# --- Rendering --------------------------------------------------------------


def render_type(tv: TypeValue) -> str:
    """Render a `TypeValue` in surface syntax (the canonical form)."""
    match tv:
        case ScalarShape(kind=kind):
            return _SCALAR_NAMES[kind]
        case StructShape(fields=fields):
            inner = ", ".join(f"{name}: {render_type(value)}" for name, value in fields)
            return f"struct({inner})"
        case ArrayShape(inner=inner):
            return f"{render_type(inner)}[]"
