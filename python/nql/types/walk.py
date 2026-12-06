"""One walk over a type's parts, for every traversal of a type: import the
module and call `walk.type`."""

from __future__ import annotations

from collections.abc import Callable, Iterator
from dataclasses import dataclass
from typing import TYPE_CHECKING

from nql.types.element import ElementType, FieldDef, PrimitiveType, StructType

if TYPE_CHECKING:
    from nql.types.type import NqlType


@dataclass(frozen=True)
class Place:
    """Where a walk is in the type it walks: the `type` there, the walked
    type or one struct field's, and its `name`, the field's (the walk's
    `name` at the start)."""

    type: NqlType
    name: str


@dataclass(frozen=True)
class Fields[R]:
    """A struct's results, one per field: `(name, result)` pairs, in field
    order."""

    results: tuple[tuple[str, R], ...]

    def __iter__(self) -> Iterator[tuple[str, R]]:
        return iter(self.results)


# What a walk gives `leave` for the element at a place: the primitive, or the
# struct fields' results.
type Element[R] = PrimitiveType | Fields[R]


def type[R](
    nql_type: NqlType,
    leave: Callable[[Place, Element[R]], R],
    *,
    enter: Callable[[Place], None] = lambda _place: None,
    name: str = "",
) -> R:
    """Walks `nql_type` depth first and gives `leave`'s result at the start.
    At each place it calls `enter`, walks each struct field's place in
    order, then calls `leave` with their results, or with the primitive."""

    def walk_place(place: Place) -> R:
        enter(place)
        match place.type.element:
            case PrimitiveType() as primitive:
                return leave(place, primitive)
            case StructType(fields=fields):
                results = tuple((f.name, walk_place(Place(f.field_type, f.name))) for f in fields)
                return leave(place, Fields(results))

    return walk_place(Place(nql_type, name))


def rebuilt_element(element: Element[NqlType]) -> ElementType:
    """The element a walk that rebuilds types gives: the primitive, or a
    struct of the fields' rebuilt types."""
    match element:
        case PrimitiveType():
            return element
        case Fields() as fields:
            return StructType(fields=tuple(FieldDef(name, t) for name, t in fields))
