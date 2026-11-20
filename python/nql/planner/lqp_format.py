from __future__ import annotations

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
    formatter = _LqpFormatter(type_formatter or TypeFormatter())
    formatter.visit(root)
    return "\n".join(formatter.lines) + "\n"


class _LqpFormatter(lqp.LQPVisitor[str]):
    """Appends each node's line to `lines`; a node's result is its `%N`."""

    def __init__(self, type_formatter: TypeFormatter) -> None:
        super().__init__()
        self._type_formatter = type_formatter
        self.lines: list[str] = []

    def _line(self, node: lqp.LQPNode, expr: str) -> str:
        ref = f"%{len(self.lines)}"
        self.lines.append(f"{ref} = {expr} : {self._type_formatter.format(node.output_type)}")
        return ref

    def visit_literal(self, node: lqp.LiteralNode) -> str:
        return self._line(node, f"literal {node.value!r}")

    def visit_scan(self, node: lqp.ScanNode) -> str:
        return self._line(node, f"scan {node.key!r}")

    def visit_projection(
        self,
        node: lqp.ProjectionNode,
        input: str | None,
        fields: tuple[tuple[str, str], ...],
    ) -> str:
        fields_str = ", ".join(f"{name}: {ref}" for name, ref in fields)
        input_str = f" from {input}" if input is not None else ""
        return self._line(node, f"projection{input_str} {{{fields_str}}}")

    def visit_field_access(self, node: lqp.FieldAccessNode, producer: str) -> str:
        return self._line(node, f'field_access {producer} "{node.field_name}"')

    def visit_lift(self, node: lqp.LiftNode, producer: str, donor: str) -> str:
        return self._line(node, f"lift {producer} to {donor} zip_depth {node.zip_depth}")

    def visit_filter(self, node: lqp.FilterNode, input: str, predicate: str) -> str:
        return self._line(node, f"filter {input} by {predicate}")

    def visit_group_by(self, node: lqp.GroupByNode, input: str, key: str) -> str:
        return self._line(node, f"group {input} by {key}")

    def visit_flatten(self, node: lqp.FlattenNode, input: str) -> str:
        return self._line(node, f"flatten {input}")

    def visit_binary_expr(self, node: lqp.BinaryExprNode, left: str, right: str) -> str:
        return self._line(node, f"binary_expr {node.op.symbol} {left} {right}")

    def visit_unary_expr(self, node: lqp.UnaryExprNode, operand: str) -> str:
        return self._line(node, f"unary_expr {node.op.symbol} {operand}")

    def visit_aggregate(self, node: lqp.AggregateNode, operand: str) -> str:
        return self._line(node, f"aggregate {node.function.name} {operand}")
