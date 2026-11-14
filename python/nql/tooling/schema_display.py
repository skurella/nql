"""Describes types as trees for display, such as the playground's schema panel."""

from typing import NotRequired, TypedDict, assert_never

from nql.catalog import SchemaCatalog
from nql.planner.lqp_format import TypeFormatter
from nql.types import (
    BoolType,
    Cardinality,
    FloatType,
    IntType,
    NqlType,
    StructType,
    TextType,
    TimestampType,
    lift_cardinality,
)


class SchemaDisplayNode(TypedDict):
    """A catalog entry, field or value type as shown to a user. `type` is the
    base type (`int`, `struct`, ...); `alignments` names one alignment per level of
    list this node adds over its parent, outermost first (a nested table has
    one, a list of lists two); `fields` lists a struct's fields."""

    name: str
    type: str
    alignments: list[str]
    fields: NotRequired[list["SchemaDisplayNode"]]


def describe_schema(catalog: SchemaCatalog) -> list[SchemaDisplayNode]:
    """The registered entries' types, in registration order."""
    type_formatter = TypeFormatter()
    return [
        describe_type(name, catalog.get_type(name), (), type_formatter) for name in catalog.names()
    ]


def describe_type(
    name: str, nql_type: NqlType, parent: Cardinality, type_formatter: TypeFormatter
) -> SchemaDisplayNode:
    """`nql_type` as a tree under `parent`'s cardinality, naming alignments with
    `type_formatter` so names agree with other output from the same formatter."""
    # Fit the type into its parent's cardinality the way field access does
    # (a field may store its cardinality relative to the parent or including
    # the parent's alignments); every alignment it adds is one level of list.
    cardinality = lift_cardinality(nql_type, parent).cardinality
    alignments = type_formatter.alignment_names(cardinality[len(parent) :])
    node: SchemaDisplayNode = {"name": name, "type": "", "alignments": alignments}
    match nql_type.element:
        case StructType(fields=fields):
            node["type"] = "struct"
            node["fields"] = [
                describe_type(f.name, f.field_type, cardinality, type_formatter) for f in fields
            ]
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
