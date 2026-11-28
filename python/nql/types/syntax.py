"""Types written as a cast's target writes them (docs/2026-11-28
semi-structured.md): `int?`, `list(text)`, `struct{a: int}`."""

from nql.types import (
    BoolType,
    DynamicType,
    ElementType,
    FloatType,
    IntType,
    NqlType,
    StructType,
    TextType,
    TimestampType,
)


def type_syntax(target: NqlType) -> str:
    """`target` written as a cast's target: `int?`, `list(text)`,
    `struct{a: int}`."""
    text = _format_element(target.element)
    if target.optional:
        text += "?"
    for axis in reversed(target.cardinality):
        text = f"list({text})" + ("?" if axis.optional else "")
    return text


def _format_element(element: ElementType) -> str:
    match element:
        case IntType():
            return "int"
        case FloatType():
            return "float"
        case TextType():
            return "text"
        case BoolType():
            return "bool"
        case TimestampType():
            return "timestamp"
        case DynamicType():
            return "dynamic"
        case StructType(fields=fields):
            inner = ", ".join(f"{field.name}: {type_syntax(field.field_type)}" for field in fields)
            return "struct{" + inner + "}"
