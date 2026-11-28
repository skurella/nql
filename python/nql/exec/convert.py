"""What a cast does to one value (docs/2026-11-28 semi-structured.md): it
converts the value to the target type, or fails."""

import json
import re
from datetime import datetime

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
from nql.values import Value

_INT = re.compile(r"[+-]?\d+")
_NUMBER = re.compile(r"[+-]?(\d+(\.\d*)?|\.\d+)([eE][+-]?\d+)?")


class CastFailure(Exception):
    """A value does not convert to `target`, written as a cast's target."""

    def __init__(self, target: str) -> None:
        super().__init__(target)
        self.target = target


def convert(value: Value, target: NqlType) -> Value:
    """`value` converted to `target`, a type relative to the value; raises
    CastFailure when it, or any part of it, does not convert."""
    try:
        return _convert(value, target)
    except _Mismatch:
        raise CastFailure(format_target(target)) from None


class _Mismatch(Exception):
    pass


def _convert(value: Value, target: NqlType) -> Value:
    if target.cardinality:
        first, *rest = target.cardinality
        if value is None:
            if first.optional:
                return None
            raise _Mismatch
        if not isinstance(value, list):
            raise _Mismatch
        element_type = NqlType(target.element, tuple(rest), optional=target.optional)
        return [_convert(element, element_type) for element in value]
    if value is None:
        if target.optional:
            return None
        raise _Mismatch
    return _convert_element(value, target.element)


def _convert_element(value: Value, element: ElementType) -> Value:
    match element:
        case DynamicType():
            return value
        case IntType():
            match value:
                case bool():
                    raise _Mismatch
                case int():
                    return value
                case float() if value.is_integer():
                    return int(value)
                case str() if _INT.fullmatch(value.strip()):
                    return int(value.strip())
                case _:
                    raise _Mismatch
        case FloatType():
            match value:
                case bool():
                    raise _Mismatch
                case int() | float():
                    return float(value)
                case str() if _NUMBER.fullmatch(value.strip()):
                    return float(value.strip())
                case _:
                    raise _Mismatch
        case TextType():
            match value:
                case str():
                    return value
                case bool() | int() | float():
                    return json.dumps(value)
                case _:
                    raise _Mismatch
        case BoolType():
            match value:
                case bool():
                    return value
                case "true" | "false":
                    return value == "true"
                case _:
                    raise _Mismatch
        case TimestampType():
            match value:
                case str():
                    try:
                        datetime.fromisoformat(value)
                    except ValueError:
                        raise _Mismatch from None
                    return value
                case _:
                    raise _Mismatch
        case StructType(fields=fields):
            if not isinstance(value, dict):
                raise _Mismatch
            return {
                field.name: _convert(value.get(field.name), field.field_type) for field in fields
            }


def format_target(target: NqlType) -> str:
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
            inner = ", ".join(
                f"{field.name}: {format_target(field.field_type)}" for field in fields
            )
            return "struct{" + inner + "}"


def describe(value: Value) -> str:
    """`value` as JSON, shortened for an error message."""
    text = "null" if value is None else json.dumps(value)
    return text if len(text) <= 60 else text[:57] + "..."
