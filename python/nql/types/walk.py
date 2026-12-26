"""One walk over a type's parts, for every traversal of a type."""

from __future__ import annotations

from collections.abc import Callable

from nql.types.element import FieldDef, PrimitiveType, StructType
from nql.types.type import NqlType, cardinality_of, element_kind, element_of, wrap


def type[R](
    nql_type: NqlType,
    leave: Callable[[NqlType, dict[str, R]], R],
    *,
    enter: Callable[[NqlType], None] = lambda _nql_type: None,
) -> R:
    """Walks `nql_type` depth first and gives `leave`'s result for it. At
    each type, `nql_type` or a struct field's, seen with its outer list
    levels, it calls `enter`, walks the type of each field of the struct
    under those levels in order, then calls `leave` with the fields'
    results by field name, in field order: empty where a primitive is under
    them."""

    def walk_type(here: NqlType) -> R:
        enter(here)
        match element_kind(here):
            case PrimitiveType():
                return leave(here, {})
            case StructType(fields=fields):
                return leave(here, {f.name: walk_type(f.field_type) for f in fields})

    return walk_type(nql_type)


def rewrite(nql_type: NqlType, replace: Callable[[NqlType], NqlType | None]) -> NqlType:
    """`nql_type` rewritten top down: at each type, `nql_type` or a struct
    field's, seen with its outer list levels, `replace` gives its
    replacement, which the walk does not enter, or None, and the walk
    rebuilds the type from its fields' rewrites, keeping its list levels and
    whether the struct under them is optional."""

    def rewrite_type(here: NqlType) -> NqlType:
        if (replacement := replace(here)) is not None:
            return replacement
        match element_kind(here):
            case PrimitiveType():
                return here
            case StructType(fields=fields):
                rewritten = tuple(FieldDef(f.name, rewrite_type(f.field_type)) for f in fields)
                struct = NqlType(StructType(fields=rewritten), optional=element_of(here).optional)
                return wrap(struct, cardinality_of(here))

    return rewrite_type(nql_type)
