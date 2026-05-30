"""User-facing type syntax: the surface grammar for writing and rendering
NqlTypes.

Two entry points, designed as inverses (see `docs/types.md`):

- `parse_type("struct(name: text)[]")` -> NqlType
- `render_type(nql_type)` -> "struct(name: text)[]"

The writable language is **alignment-agnostic**: `[]` denotes one cardinality
axis, and parsing mints a fresh `Alignment` per `[]`. Alignment *identity*
(which columns share a row axis) is internal and never written or shown, so the
exact round-trip invariant is on strings: `render_type(parse_type(s)) == s`.
"""

from __future__ import annotations

from dataclasses import replace
from typing import cast

from lark import Lark, Transformer
from lark.exceptions import VisitError
from lark.lexer import Token

from nql import types

_SCALARS: dict[str, type[types.ScalarType]] = {
    "int": types.IntType,
    "text": types.TextType,
    "float": types.FloatType,
    "bool": types.BoolType,
    "timestamp": types.TimestampType,
}

_GRAMMAR = r"""
?start:        type
?type:         postfix
?postfix:      postfix "[" "]"      -> array
             | atom
?atom:         "struct" "(" fields ")" -> struct
             | NAME                  -> scalar
             | "(" type ")"
fields:        (field ("," field)* ","?)?
field:         NAME ":" type
NAME:          /[a-zA-Z_][a-zA-Z0-9_]*/
%ignore /\s+/
"""


class _Transformer(Transformer):  # pyright: ignore[reportMissingTypeArgument]
    def scalar(self, children: list[Token]) -> types.NqlType:
        name = str(children[0])
        scalar_type = _SCALARS.get(name)
        if scalar_type is None:
            valid = ", ".join(_SCALARS)
            raise ValueError(f"unknown type {name!r}; expected one of: {valid}")
        return scalar_type()

    def array(self, children: list[object]) -> types.NqlType:
        inner = cast(types.NqlType, children[0])
        return replace(inner, cardinality=(*inner.cardinality, types.Alignment()))

    def field(self, children: list[object]) -> types.FieldDef:
        name = str(cast(Token, children[0]))
        return types.FieldDef(name=name, field_type=cast(types.NqlType, children[1]))

    def fields(self, children: list[types.FieldDef]) -> tuple[types.FieldDef, ...]:
        return tuple(children)

    def struct(self, children: list[object]) -> types.NqlType:
        return types.StructType(fields=cast("tuple[types.FieldDef, ...]", children[0]))


_lark = Lark(_GRAMMAR, parser="lalr")
_transformer = _Transformer()


def parse_type(text: str) -> types.NqlType:
    """Parse user-facing type syntax into an NqlType.

    Each `[]` mints a fresh Alignment, so the parsed type carries the right
    cardinality *arity* but no shared-axis identity with any other type.
    """
    tree = _lark.parse(text)  # pyright: ignore[reportUnknownMemberType]
    try:
        return cast(types.NqlType, _transformer.transform(tree))  # pyright: ignore[reportUnknownMemberType]
    except VisitError as error:
        raise error.orig_exc from None


def render_type(nql_type: types.NqlType) -> str:
    """Render an NqlType in user-facing syntax, hiding alignment identity.

    Cardinality renders as one `[]` per axis; the inverse of `parse_type` on
    the writable subset of types.
    """
    suffix = "[]" * len(nql_type.cardinality)
    match nql_type:
        case types.IntType():
            base = "int"
        case types.TextType():
            base = "text"
        case types.FloatType():
            base = "float"
        case types.BoolType():
            base = "bool"
        case types.TimestampType():
            base = "timestamp"
        case types.StructType(fields=fields):
            inner = ", ".join(f"{f.name}: {render_type(f.field_type)}" for f in fields)
            base = f"struct({inner})"
    return base + suffix
