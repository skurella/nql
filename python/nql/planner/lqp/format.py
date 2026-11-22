from __future__ import annotations

from typing import assert_never

from nql import types
from nql.planner import lqp
from nql.planner.lqp.visitor import LQPVisitor, Slot


class TypeFormatter:
    def __init__(self) -> None:
        self._alignment_names: dict[types.Alignment, str] = {}

    def format(self, nql_type: types.NqlType) -> str:
        """`element @ (A, B)`. An optional element is `element?`; an optional
        list on an inner axis marks its alignment, `(A?, B)` for a list of
        optional lists; an optional value as a whole ends in `?`."""
        cardinality = self._format_cardinality(nql_type.cardinality, nql_type.optional)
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
        if nql_type.optional[-1]:
            base += "?"
        return base + cardinality

    def _format_cardinality(
        self, cardinality: types.Cardinality, optional: tuple[bool, ...]
    ) -> str:
        if not cardinality:
            return ""
        names = self.alignment_names(cardinality)
        # An inner list is optional when the element of the axis before it is.
        marked = [
            name + ("?" if level + 1 < len(cardinality) and optional[level + 1] else "")
            for level, name in enumerate(names)
        ]
        parts = ", ".join(marked)
        suffix = f"({parts},)" if len(cardinality) == 1 else f"({parts})"
        whole = "?" if optional[0] else ""
        return f" @ {suffix}{whole}"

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
    formatter = _FormatVisitor(type_formatter or TypeFormatter())
    formatter.visit(root)
    return "\n".join(formatter.lines) + "\n"


class _FormatVisitor(LQPVisitor[str]):
    """Appends each node's line to `lines`; a node's result is its `%N`."""

    def __init__(self, type_formatter: TypeFormatter) -> None:
        super().__init__()
        self._type_formatter = type_formatter
        self.lines: list[str] = []

    def visit_node(self, node: lqp.LQPNode, slots: tuple[Slot, ...]) -> str:
        match node:
            case lqp.LiteralNode(value=v):
                expr = f"literal {v!r}"
            case lqp.ScanNode(key=key):
                expr = f"scan {key!r}"
            case lqp.ProjectionNode(fields=fields, input=input_node):
                fields_str = ", ".join(f"{name}: {self.visit(child)}" for name, child in fields)
                input_str = f" from {self.visit(input_node)}" if input_node is not None else ""
                expr = f"projection{input_str} {{{fields_str}}}"
            case lqp.FieldAccessNode(producer=producer, field_name=name):
                expr = f'field_access {self.visit(producer)} "{name}"'
            case lqp.LiftNode(producer=producer, donor=donor, zip_depth=zip_depth):
                expr = f"lift {self.visit(producer)} to {self.visit(donor)} zip_depth {zip_depth}"
            case lqp.FilterNode(input=input_node, predicate=predicate):
                expr = f"filter {self.visit(input_node)} by {self.visit(predicate)}"
            case lqp.GroupByNode(input=input_node, key=key_node):
                expr = f"group {self.visit(input_node)} by {self.visit(key_node)}"
            case lqp.FlattenNode(input=input_node):
                expr = f"flatten {self.visit(input_node)}"
            case lqp.BinaryExprNode(op=operator, left=left, right=right):
                expr = f"binary_expr {operator.symbol} {self.visit(left)} {self.visit(right)}"
            case lqp.UnaryExprNode(op=operator, operand=operand):
                expr = f"unary_expr {operator.symbol} {self.visit(operand)}"
            case lqp.AggregateNode(function=function, operand=operand):
                expr = f"aggregate {function.name} {self.visit(operand)}"
            case lqp.SkipNullNode(input=input_node, depth=depth):
                expr = f"skip_null {self.visit(input_node)} depth {depth}"
            case lqp.RestoreNullNode(value=value, mask=mask, depth=depth):
                expr = f"restore_null {self.visit(value)} where {self.visit(mask)} depth {depth}"
            case lqp.CoalesceNode(value=value, fallback=fallback, depth=depth):
                expr = f"coalesce {self.visit(value)} {self.visit(fallback)} depth {depth}"
            case lqp.HasValueNode(operand=operand, depth=depth):
                expr = f"has_value {self.visit(operand)} depth {depth}"
            case lqp.AssertPresentNode(operand=operand, depth=depth):
                expr = f"assert_present {self.visit(operand)} depth {depth}"
            case lqp.GuardNode(value=value, condition=condition, depth=depth, kind=kind):
                expr = (
                    f"guard {self.visit(value)} by {self.visit(condition)}"
                    f" {kind.value} depth {depth}"
                )
            case _:
                assert_never(node)
        node_ref = f"%{len(self.lines)}"
        self.lines.append(f"{node_ref} = {expr} : {self._type_formatter.format(node.output_type)}")
        return node_ref
