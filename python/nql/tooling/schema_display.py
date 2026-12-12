"""Describes types as trees for display, such as the playground's schema panel."""

from typing import NotRequired, TypedDict

from nql.catalog import SchemaCatalog
from nql.planner.lqp.format import TypeFormatter
from nql.types import walk
from nql.types.element import PrimitiveType, StructType
from nql.types.type import NqlType, cardinality_of, element_kind, element_of


class SchemaDisplayAxis(TypedDict):
    """One level of list: its alignment's name, and whether the list may be
    null."""

    alignment: str
    optional: bool


class SchemaDisplayType(TypedDict):
    """A type as shown to a user. `type` is the base type (`int`, `struct`,
    ...) and `optional` whether the element may be null; `axes` holds one
    entry per level of list this type adds over its parent, outermost first
    (a nested table has one, a list of lists two); `fields` lists a struct's
    fields."""

    type: str
    optional: bool
    axes: list[SchemaDisplayAxis]
    fields: NotRequired[list["SchemaDisplayNode"]]


class SchemaDisplayNode(SchemaDisplayType):
    """A catalog entry, field or value type as shown to a user: its type,
    under its `name`."""

    name: str


def describe_schema(catalog: SchemaCatalog) -> list[SchemaDisplayNode]:
    """The registered entries' types, in registration order."""
    type_formatter = TypeFormatter()
    return [describe_type(name, catalog.get_type(name), type_formatter) for name in catalog.names()]


def describe_type(name: str, nql_type: NqlType, type_formatter: TypeFormatter) -> SchemaDisplayNode:
    """`nql_type` as a tree, naming alignments with `type_formatter` so names
    agree with other output from the same formatter. A field's type does
    not include its struct's list levels, so every axis of its cardinality
    is one level of list over its parent."""

    # Names the alignments outermost first, before the fields'.
    def enter(here: NqlType) -> None:
        type_formatter.alignment_names(cardinality_of(here))

    def leave(here: NqlType, fields: dict[str, SchemaDisplayType]) -> SchemaDisplayType:
        names = type_formatter.alignment_names(cardinality_of(here))
        axes: list[SchemaDisplayAxis] = [
            {"alignment": alignment, "optional": axis.optional}
            for alignment, axis in zip(names, cardinality_of(here), strict=True)
        ]
        match element_kind(here):
            case PrimitiveType(name=type_name):
                return {"type": type_name, "optional": element_of(here).optional, "axes": axes}
            case StructType():
                return {
                    "type": "struct",
                    "optional": element_of(here).optional,
                    "axes": axes,
                    "fields": [{"name": name, **described} for name, described in fields.items()],
                }

    return {"name": name, **walk.type(nql_type, leave, enter=enter)}
