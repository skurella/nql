"""One walk over types, for every traversal of a type's parts: import the
module and call `walk.types`."""

from __future__ import annotations

from collections.abc import Callable, Iterator, Sequence
from dataclasses import dataclass
from typing import TYPE_CHECKING

from nql.types.element import ElementType, FieldDef, PrimitiveType, StructType

if TYPE_CHECKING:
    from nql.types.type import NqlType


@dataclass(frozen=True)
class Place:
    """Where a walk is in the types it walks: `types` holds the type at this
    place in each, the types the walk started from or one struct field's.
    `name` is the field's (the walk's `name` at the start)."""

    types: tuple[NqlType, ...]
    name: str

    @property
    def type(self) -> NqlType:
        """The type here, in a walk of one type."""
        assert len(self.types) == 1, "Place.type is for a walk of one type"
        return self.types[0]


@dataclass(frozen=True)
class Fields[R]:
    """A struct's results, one per field: `(name, result)` pairs, in field
    order."""

    results: tuple[tuple[str, R], ...]

    def __iter__(self) -> Iterator[tuple[str, R]]:
        return iter(self.results)


# What a walk gives `leave` for the elements at a place: the first type's
# primitive, or the struct fields' results.
type Element[R] = PrimitiveType | Fields[R]


class ShapesDiffer(Exception):
    """Types walked together differ in shape: at some place, some elements
    are structs and some are not, or the structs' field names differ."""


def types[R](
    walked: Sequence[NqlType],
    leave: Callable[[Place, Element[R]], R],
    *,
    enter: Callable[[Place], None] = lambda _place: None,
    name: str = "",
) -> R:
    """Walks the `walked` types together, depth first, and gives `leave`'s
    result at the start. At each place it calls `enter`, walks each struct
    field's place in order, then calls `leave` with their results, or with
    the primitive where the elements are not structs. Raises ShapesDiffer
    where the types differ in shape."""

    def walk_place(place: Place) -> R:
        enter(place)
        elements = [t.element for t in place.types]
        match any(isinstance(element, StructType) for element in elements):
            case False:
                # Primitives: the first type's.
                first = elements[0]
                assert isinstance(first, PrimitiveType)
                return leave(place, first)
            case True:
                # Every element must be a struct, with the same field names.
                structs = [element for element in elements if isinstance(element, StructType)]
                if len(structs) != len(elements):
                    raise ShapesDiffer
                names = [f.name for f in structs[0].fields]
                for struct in structs[1:]:
                    if [f.name for f in struct.fields] != names:
                        raise ShapesDiffer
                # Each field's place, walked in order.
                results = tuple(
                    (
                        field_name,
                        walk_place(
                            Place(
                                tuple(struct.fields[index].field_type for struct in structs),
                                field_name,
                            )
                        ),
                    )
                    for index, field_name in enumerate(names)
                )
                return leave(place, Fields(results))

    return walk_place(Place(tuple(walked), name))


def rebuilt_element(element: Element[NqlType]) -> ElementType:
    """The element a walk that rebuilds types gives: the primitive, or a
    struct of the fields' rebuilt types."""
    match element:
        case PrimitiveType():
            return element
        case Fields() as fields:
            return StructType(fields=tuple(FieldDef(name, t) for name, t in fields))
