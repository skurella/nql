from __future__ import annotations

from dataclasses import dataclass, field

from nql.span import Span
from nql.types import NqlType


@dataclass
class Node:
    span: Span


@dataclass
class Literal(Node):
    """An AST node for a scalar literal value (int, float, text, or bool)."""

    value: int | float | str | bool
    output_type: NqlType | None = field(default=None, init=False)


@dataclass
class FieldLiteral(Node):
    """A named field inside a struct literal."""

    name: str
    value: Expression


@dataclass
class StructLiteral(Node):
    """An AST node for a struct literal, e.g. {name: "Alice", age: 42}."""

    fields: list[FieldLiteral]
    output_type: NqlType | None = field(default=None, init=False)


@dataclass
class FieldAccess(Node):
    """A dot-access into a struct value, e.g. `{x: 1}.x`."""

    obj: Expression
    name: str
    output_type: NqlType | None = field(default=None, init=False)


@dataclass
class BinaryExpr(Node):
    op: str  # "+", "-", "*", "/"
    left: Expression
    right: Expression
    output_type: NqlType | None = field(default=None, init=False)


@dataclass
class UnaryExpr(Node):
    op: str  # "-"
    operand: Expression
    output_type: NqlType | None = field(default=None, init=False)


Expression = Literal | StructLiteral | FieldAccess | BinaryExpr | UnaryExpr
