"""A type in the language's type notation."""

from __future__ import annotations

from nql.types.element import ListType, PrimitiveType, StructType
from nql.types.type import NqlType


def type_syntax(nql_type: NqlType) -> str:
    """`nql_type` in the language's type notation, without alignments: `int`,
    `int?`, `list(int?)?`, `struct{f: int, g: list(text)}`."""
    match nql_type.kind:
        case PrimitiveType(name=name):
            written = name
        case ListType(item=item):
            written = f"list({type_syntax(item)})"
        case StructType(fields=fields):
            entries = ", ".join(f"{f.name}: {type_syntax(f.field_type)}" for f in fields)
            written = f"struct{{{entries}}}"
    return f"{written}?" if nql_type.optional else written
