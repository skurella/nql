"""Types as wrapped text, for tooltips and other narrow displays."""

from dataclasses import replace

from nql.planner.lqp_format import TypeFormatter
from nql.types import NqlType, StructType


def format_wrapped(formatter: TypeFormatter, nql_type: NqlType, width: int) -> str:
    """`formatter.format`, but a struct whose line would run past `width`
    columns puts one field per line, indented two spaces per nesting level."""
    flat = formatter.format(nql_type)
    if len(flat) <= width or not isinstance(nql_type, StructType):
        return flat
    return _format_struct_wrapped(formatter, nql_type, width, 0)


def _format_struct_wrapped(
    formatter: TypeFormatter, nql_type: StructType, width: int, depth: int
) -> str:
    pad = "  " * (depth + 1)
    lines = ["{"]
    for i, field in enumerate(nql_type.fields):
        prefix = f"{pad}{field.name}: "
        separator = "," if i < len(nql_type.fields) - 1 else ""
        field_type = field.field_type
        flat = formatter.format(field_type)
        if len(prefix) + len(flat) + len(separator) <= width or not isinstance(
            field_type, StructType
        ):
            lines.append(prefix + flat + separator)
        else:
            nested = _format_struct_wrapped(formatter, field_type, width, depth + 1)
            lines.append(prefix + nested + separator)
    lines.append("  " * depth + "}" + _cardinality_suffix(formatter, nql_type))
    return "\n".join(lines)


def _cardinality_suffix(formatter: TypeFormatter, nql_type: StructType) -> str:
    # The formatter's own ` @ (...)` suffix: the full text minus the same
    # struct printed without cardinality. Callers format the whole type
    # first, so every alignment already has its name.
    full = formatter.format(nql_type)
    return full[len(formatter.format(replace(nql_type, cardinality=()))) :]
