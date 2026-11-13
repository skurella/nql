from typing import NotRequired, TypedDict, assert_never

from nql.exec.values import Value
from nql.types import (
    BoolType,
    FloatType,
    IntType,
    NqlType,
    StructType,
    TextType,
    TimestampType,
)


class SchemaNode(TypedDict):
    """A catalog entry or field as shown to a user: its type, with `[]` per
    level of list (`int`, `int[]`, `struct[]`), and a struct's fields."""

    name: str
    type: str
    fields: NotRequired[list["SchemaNode"]]


class SchemaCatalog:
    def __init__(self) -> None:
        self._entries: dict[str, tuple[NqlType, Value]] = {}

    def register(self, name: str, nql_type: NqlType, value: Value) -> None:
        self._entries[name] = (nql_type, value)

    def __contains__(self, name: str) -> bool:
        return name in self._entries

    def get_type(self, name: str) -> NqlType:
        return self._entries[name][0]

    def get_value(self, name: str) -> Value:
        return self._entries[name][1]

    def describe(self) -> list[SchemaNode]:
        """The registered entries' types, in registration order."""
        return [_describe(name, nql_type) for name, (nql_type, _) in self._entries.items()]


def _describe(name: str, nql_type: NqlType) -> SchemaNode:
    # A field's type stores its cardinality relative to the enclosing struct;
    # each axis is one level of list, so `struct[]` is a nested table.
    lists = "[]" * len(nql_type.cardinality)
    match nql_type:
        case StructType(fields=fields):
            return {
                "name": name,
                "type": "struct" + lists,
                "fields": [_describe(f.name, f.field_type) for f in fields],
            }
        case IntType():
            scalar = "int"
        case TextType():
            scalar = "text"
        case FloatType():
            scalar = "float"
        case BoolType():
            scalar = "bool"
        case TimestampType():
            scalar = "timestamp"
        case _:
            assert_never(nql_type)
    return {"name": name, "type": scalar + lists}
