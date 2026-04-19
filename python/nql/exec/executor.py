from typing import assert_never

from nql.exec.values import Value
from nql.planner.lqp import LiteralNode, LQPNode, StructNode


def execute(node: LQPNode) -> Value:
    """Execute an LQP node and return the resulting Python value."""
    match node:
        case LiteralNode(value=v):
            return v
        case StructNode(fields=fields):
            return {name: execute(child) for name, child in fields}
        case _:
            assert_never(node)
