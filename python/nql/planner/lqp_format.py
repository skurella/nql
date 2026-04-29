from __future__ import annotations

from typing import assert_never

from nql import types
from nql.planner import lqp


def _fmt_type(t: types.NqlType) -> str:
    match t:
        case types.IntType():
            return "int"
        case types.FloatType():
            return "float"
        case types.TextType():
            return "text"
        case types.BoolType():
            return "bool"
        case types.TimestampType():
            return "timestamp"
        case types.StructType(fields=fields):
            inner = [f"{f.name}: {_fmt_type(f.field_type)}" for f in fields]
            return "{" + ", ".join(inner) + "}"


def format_lqp(root: lqp.LQPNode) -> str:
    """Serialize an LQP to SSA-style text: one node per line, post-order DFS,
    shared nodes emitted once and referenced by %N elsewhere."""
    ids: dict[int, int] = {}
    lines: list[str] = []

    def walk(n: lqp.LQPNode) -> None:
        if id(n) in ids:
            return
        match n:
            case lqp.LiteralNode():
                pass
            case lqp.ScanNode():
                pass
            case lqp.StructNode(fields=fields):
                for _, child in fields:
                    walk(child)
            case lqp.ProjectionNode(fields=fields):
                for _, child in fields:
                    walk(child)
            case lqp.FieldAccessNode(producer=producer):
                walk(producer)
            case lqp.BinaryExprNode(left=left, right=right):
                walk(left)
                walk(right)
            case lqp.UnaryExprNode(operand=operand):
                walk(operand)

        idx = len(ids)
        ids[id(n)] = idx

        def ref(child: lqp.LQPNode) -> str:
            return f"%{ids[id(child)]}"

        match n:
            case lqp.LiteralNode(value=v, output_type=t):
                line = f"%{idx} = literal {repr(v)} : {_fmt_type(t)}"
            case lqp.ScanNode(key=key, output_type=t):
                line = f"%{idx} = scan {key!r} : {_fmt_type(t)}"
            case lqp.StructNode(fields=fields, output_type=t):
                fields_str = ", ".join(f"{name}: {ref(child)}" for name, child in fields)
                line = f"%{idx} = struct {{{fields_str}}} : {_fmt_type(t)}"
            case lqp.ProjectionNode(fields=fields, output_type=t):
                fields_str = ", ".join(f"{name}: {ref(child)}" for name, child in fields)
                line = f"%{idx} = projection {{{fields_str}}} : {_fmt_type(t)}"
            case lqp.FieldAccessNode(producer=producer, field_name=name, output_type=t):
                line = f'%{idx} = field_access {ref(producer)} "{name}" : {_fmt_type(t)}'
            case lqp.BinaryExprNode(op=operator, left=left, right=right, output_type=t):
                line = (
                    f"%{idx} = binary_expr {operator.symbol}"
                    f" {ref(left)} {ref(right)} : {_fmt_type(t)}"
                )
            case lqp.UnaryExprNode(op=operator, operand=operand, output_type=t):
                line = f"%{idx} = unary_expr {operator.symbol} {ref(operand)} : {_fmt_type(t)}"
            case _:
                assert_never(n)

        lines.append(line)

    walk(root)
    return "\n".join(lines) + "\n"
