from __future__ import annotations

from typing import assert_never

from nql import types
from nql.planner import lqp


def format_lqp(root: lqp.LQPNode) -> str:
    """Serialize an LQP to SSA-style text: one node per line, post-order DFS,
    shared nodes emitted once and referenced by %N elsewhere."""
    alignment_names: dict[int, str] = {}

    def _alignment_name(a: types.Alignment) -> str:
        key = id(a)
        if key not in alignment_names:
            n = len(alignment_names) + 1
            name = ""
            while n > 0:
                n, rem = divmod(n - 1, 26)
                name = chr(ord("A") + rem) + name
            alignment_names[key] = name
        return alignment_names[key]

    def _fmt_cardinality(card: types.Cardinality) -> str:
        if not card:
            return ""
        parts = ", ".join(_alignment_name(a) for a in card)
        suffix = f"({parts},)" if len(card) == 1 else f"({parts})"
        return f" @ {suffix}"

    def _fmt_type(t: types.NqlType) -> str:
        cardinality = _fmt_cardinality(t.cardinality)
        match t:
            case types.IntType():
                base = "int"
            case types.FloatType():
                base = "float"
            case types.TextType():
                base = "text"
            case types.BoolType():
                base = "bool"
            case types.TimestampType():
                base = "timestamp"
            case types.StructType(fields=fields):
                inner = [f"{f.name}: {_fmt_type(f.field_type)}" for f in fields]
                base = "{" + ", ".join(inner) + "}"
        return base + cardinality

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
            case lqp.ProjectionNode(fields=fields, input=input_node):
                if input_node is not None:
                    walk(input_node)
                for _, child in fields:
                    walk(child)
            case lqp.FieldAccessNode(producer=producer):
                walk(producer)
            case lqp.LiftNode(producer=producer, donor=donor):
                walk(producer)
                walk(donor)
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
            case lqp.ProjectionNode(fields=fields, input=input_node, output_type=t):
                fields_str = ", ".join(f"{name}: {ref(child)}" for name, child in fields)
                input_str = f" from {ref(input_node)}" if input_node is not None else ""
                line = f"%{idx} = projection{input_str} {{{fields_str}}} : {_fmt_type(t)}"
            case lqp.FieldAccessNode(producer=producer, field_name=name, output_type=t):
                line = f'%{idx} = field_access {ref(producer)} "{name}" : {_fmt_type(t)}'
            case lqp.LiftNode(producer=producer, donor=donor, output_type=t):
                line = f"%{idx} = lift {ref(producer)} to {ref(donor)} : {_fmt_type(t)}"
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
