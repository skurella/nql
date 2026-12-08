"""One walk over a type's parts, for every traversal of a type."""

from __future__ import annotations

from collections.abc import Callable

from nql.types.element import FieldDef, PrimitiveType, StructType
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


def rewrite(nql_type: NqlType, replace: Callable[[NqlType], NqlType | None]) -> NqlType:
    """`nql_type` rewritten top down: at each type, `nql_type` or a struct
    field's, `replace` gives its replacement, which the walk does not
    enter, or None, and the walk rebuilds the type from its fields'
    rewrites, keeping its own cardinality and whether it is optional."""

    def rewrite_type(here: NqlType) -> NqlType:
        if (replacement := replace(here)) is not None:
            return replacement
        match here.element:
            case PrimitiveType():
                return here
            case StructType(fields=fields):
                rewritten = tuple(FieldDef(f.name, rewrite_type(f.field_type)) for f in fields)
                return NqlType(
                    StructType(fields=rewritten), here.cardinality, optional=here.optional
                )

    return rewrite_type(nql_type)
