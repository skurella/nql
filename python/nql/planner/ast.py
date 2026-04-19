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


Expression = Literal
