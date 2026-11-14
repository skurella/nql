from __future__ import annotations

from typing import assert_never

from nql import types
from nql.planner import lqp


class TypeFormatter:
    def __init__(self) -> None:
        self._alignment_names: dict[types.Alignment, str] = {}

    def format(self, nql_type: types.NqlType) -> str:
        cardinality = self._format_cardinality(nql_type.cardinality)
        match nql_type.element:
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
                inner = [f"{field.name}: {self.format(field.field_type)}" for field in fields]
                base = "{" + ", ".join(inner) + "}"
        return base + cardinality

    def _format_cardinality(self, cardinality: types.Cardinality) -> str:
        if not cardinality:
            return ""
        parts = ", ".join(self.alignment_names(cardinality))
        suffix = f"({parts},)" if len(cardinality) == 1 else f"({parts})"
        return f" @ {suffix}"

    def alignment_names(self, cardinality: types.Cardinality) -> list[str]:
        """Names for the cardinality's alignments, outermost first; an alignment
        keeps its name for the life of this formatter."""
        return [self._alignment_name(alignment) for alignment in cardinality]

    def _alignment_name(self, alignment: types.Alignment) -> str:
        if alignment not in self._alignment_names:
            n = len(self._alignment_names) + 1
            name = ""
            while n > 0:
                n, remainder = divmod(n - 1, 26)
                name = chr(ord("A") + remainder) + name
            self._alignment_names[alignment] = name
        return self._alignment_names[alignment]


def format_lqp(root: lqp.LQPNode, *, type_formatter: TypeFormatter | None = None) -> str:
    """Serialize an LQP to SSA-style text: one node per line, post-order DFS,
    shared nodes emitted once and referenced by %N elsewhere. Pass a
    `type_formatter` to share its alignment names with other output."""
    type_formatter = type_formatter or TypeFormatter()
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
            case lqp.FilterNode(input=input_node, predicate=predicate):
                walk(input_node)
                walk(predicate)
            case lqp.GroupByNode(input=input_node, key=key_node):
                walk(input_node)
                walk(key_node)
            case lqp.BinaryExprNode(left=left, right=right):
                walk(left)
                walk(right)
            case lqp.UnaryExprNode(operand=operand):
                walk(operand)
            case lqp.AggregateNode(operand=operand):
                walk(operand)

        idx = len(ids)
        ids[id(n)] = idx

        def ref(child: lqp.LQPNode) -> str:
            return f"%{ids[id(child)]}"

        match n:
            case lqp.LiteralNode(value=v, output_type=t):
                expr = f"literal {repr(v)} : {type_formatter.format(t)}"
            case lqp.ScanNode(key=key, output_type=t):
                expr = f"scan {key!r} : {type_formatter.format(t)}"
            case lqp.ProjectionNode(fields=fields, input=input_node, output_type=t):
                fields_str = ", ".join(f"{name}: {ref(child)}" for name, child in fields)
                input_str = f" from {ref(input_node)}" if input_node is not None else ""
                expr = f"projection{input_str} {{{fields_str}}} : {type_formatter.format(t)}"
            case lqp.FieldAccessNode(producer=producer, field_name=name, output_type=t):
                expr = f'field_access {ref(producer)} "{name}" : {type_formatter.format(t)}'
            case lqp.LiftNode(producer=producer, donor=donor, zip_depth=zip_depth, output_type=t):
                expr = (
                    f"lift {ref(producer)} to {ref(donor)} zip_depth {zip_depth}"
                    f" : {type_formatter.format(t)}"
                )
            case lqp.FilterNode(input=input_node, predicate=predicate, output_type=t):
                expr = f"filter {ref(input_node)} by {ref(predicate)} : {type_formatter.format(t)}"
            case lqp.GroupByNode(input=input_node, key=key_node, output_type=t):
                expr = f"group {ref(input_node)} by {ref(key_node)} : {type_formatter.format(t)}"
            case lqp.BinaryExprNode(op=operator, left=left, right=right, output_type=t):
                expr = (
                    f"binary_expr {operator.symbol}"
                    f" {ref(left)} {ref(right)} : {type_formatter.format(t)}"
                )
            case lqp.UnaryExprNode(op=operator, operand=operand, output_type=t):
                expr = f"unary_expr {operator.symbol} {ref(operand)} : {type_formatter.format(t)}"
            case lqp.AggregateNode(op=operator, operand=operand, output_type=t):
                expr = f"aggregate {operator.name} {ref(operand)} : {type_formatter.format(t)}"
            case _:
                assert_never(n)

        lines.append(f"%{idx} = {expr}")

    walk(root)
    return "\n".join(lines) + "\n"
