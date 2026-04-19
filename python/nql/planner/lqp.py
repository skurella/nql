from __future__ import annotations

from dataclasses import dataclass

from nql.types import NqlType


@dataclass
class AbstractLQPNode:
    output_type: NqlType


@dataclass
class LiteralNode(AbstractLQPNode):
    value: int | float | str | bool


@dataclass
class StructNode(AbstractLQPNode):
    fields: tuple[tuple[str, LQPNode], ...]


@dataclass
class FieldAccessNode(AbstractLQPNode):
    obj: LQPNode
    field: str


LQPNode = LiteralNode | StructNode | FieldAccessNode
