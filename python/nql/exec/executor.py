from typing import assert_never

from nql.exec.values import Value
from nql.planner.lqp import (
    BinaryExprNode,
    FieldAccessNode,
    LiteralNode,
    LQPNode,
    StructNode,
    UnaryExprNode,
)


def execute(node: LQPNode) -> Value:
    """Execute an LQP node and return the resulting Python value."""
    match node:
        case LiteralNode(value=v):
            return v
        case StructNode(fields=fields):
            return {name: execute(child) for name, child in fields}
        case FieldAccessNode(obj=obj, field=field):
            result = execute(obj)
            assert isinstance(result, dict)
            return result[field]
        case BinaryExprNode(op=op, left=left, right=right):
            return op.apply(execute(left), execute(right))
        case UnaryExprNode(op=op, operand=operand):
            return op.apply(execute(operand))
        case _:
            assert_never(node)
