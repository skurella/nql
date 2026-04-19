from typing import assert_never

from nql.exec.values import Value
from nql.planner.lqp import LiteralNode, LQPNode


def execute(node: LQPNode) -> Value:
    """Execute an LQP node and return the resulting Python value."""
    match node:
        case LiteralNode(value=v):
            return v
        case _:
            assert_never(node)
