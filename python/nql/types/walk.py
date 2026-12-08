"""One walk over a type's parts, for every traversal of a type."""

from __future__ import annotations

from collections.abc import Callable

from nql.types.element import ElementType, FieldDef, PrimitiveType, StructType
from nql.types.type import NqlType


def type[R](
    nql_type: NqlType,
    leave: Callable[[NqlType, dict[str, R]], R],
    *,
    enter: Callable[[NqlType], None] = lambda _nql_type: None,
) -> R:
    """Walks `nql_type` depth first and gives `leave`'s result for it. At
    each type, `nql_type` or a struct field's, it calls `enter`, walks each
    field's type in order, then calls `leave` with the fields' results by
    field name, in field order: empty where the element is a primitive."""

    def walk_type(here: NqlType) -> R:
        enter(here)
        match here.element:
            case PrimitiveType():
                return leave(here, {})
            case StructType(fields=fields):
                return leave(here, {f.name: walk_type(f.field_type) for f in fields})

    return walk_type(nql_type)


def rebuilt_element(nql_type: NqlType, fields: dict[str, NqlType]) -> ElementType:
    """The element of `nql_type` in a walk that rebuilds types: the
    primitive, or a struct of the fields' rebuilt types."""
    match nql_type.element:
        case PrimitiveType() as primitive:
            return primitive
        case StructType():
            return StructType(fields=tuple(FieldDef(name, t) for name, t in fields.items()))
