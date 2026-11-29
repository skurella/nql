"""Describes types as trees for display, such as the playground's schema panel."""

from typing import NotRequired, TypedDict, assert_never

from nql.catalog import SchemaCatalog
from nql.planner.lqp.format import TypeFormatter
from nql.types import BoolType, FloatType, IntType, NqlType, StructType, TextType, TimestampType


class SchemaDisplayAxis(TypedDict):
    """One level of list: its alignment's name, and whether the list may be
    null."""

    alignment: str
    optional: bool


class SchemaDisplayNode(TypedDict):
    """A catalog entry, field or value type as shown to a user. `type` is the
    base type (`int`, `struct`, ...) and `optional` whether the element may be
    null; `axes` holds one entry per level of list this node adds over its
    parent, outermost first (a nested table has one, a list of lists two);
    `fields` lists a struct's fields."""

    name: str
    type: str
    optional: bool
    axes: list[SchemaDisplayAxis]
    fields: NotRequired[list["SchemaDisplayNode"]]


def describe_schema(catalog: SchemaCatalog) -> list[SchemaDisplayNode]:
    """The registered entries' types, in registration order."""
    type_formatter = TypeFormatter()
    return [describe_type(name, catalog.get_type(name), type_formatter) for name in catalog.names()]


def describe_type(name: str, nql_type: NqlType, type_formatter: TypeFormatter) -> SchemaDisplayNode:
    """`nql_type` as a tree, naming alignments with `type_formatter` so names
    agree with other output from the same formatter. A field's type is
    relative to its struct, so every axis of its cardinality is one level of
    list over its parent."""
    names = type_formatter.alignment_names(nql_type.cardinality)
    axes: list[SchemaDisplayAxis] = [
        {"alignment": alignment, "optional": axis.optional}
        for alignment, axis in zip(names, nql_type.cardinality, strict=True)
    ]
    node: SchemaDisplayNode = {
        "name": name,
        "type": "",
        "optional": nql_type.optional,
        "axes": axes,
    }
    match nql_type.element:
        case StructType(fields=fields):
            node["type"] = "struct"
            node["fields"] = [describe_type(f.name, f.field_type, type_formatter) for f in fields]
        case IntType():
            node["type"] = "int"
        case TextType():
            node["type"] = "text"
        case FloatType():
            node["type"] = "float"
        case BoolType():
            node["type"] = "bool"
        case TimestampType():
            node["type"] = "timestamp"
        case _:
            assert_never(nql_type.element)
    return node
