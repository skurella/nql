from __future__ import annotations

from typing import assert_never

from nql.planner import lqp
from nql.planner.lqp.visitor import LQPVisitor, Slot
from nql.types import walk
from nql.types.cardinality import Alignment, Cardinality
from nql.types.element import PrimitiveType, StructType
from nql.types.type import NqlType


class TypeFormatter:
    def __init__(self) -> None:
        self._alignment_names: dict[Alignment, str] = {}

    def format(self, nql_type: NqlType) -> str:
        """`element @ (A, B)`. An optional element is `element?`, and a list
        that may be null marks its axis's alignment: `int @ (A?,)` is an
        optional list, `int @ (A, B?)` a list of optional lists. A list that
        `desc` marked shows it in brackets after the alignment, before any `?`:
        `int @ (A[desc],)`."""

        # Names the alignments outermost first, before the fields'.
        def enter(here: NqlType) -> None:
            self.alignment_names(here.cardinality)

        def leave(here: NqlType, fields: dict[str, str]) -> str:
            cardinality = self._format_cardinality(here.cardinality)
            match here.element:
                case PrimitiveType(name=name):
                    base = name
                case StructType():
                    base = "{" + ", ".join(f"{name}: {text}" for name, text in fields.items()) + "}"
            if here.optional:
                base += "?"
            return base + cardinality

        return walk.type(nql_type, leave, enter=enter)

    def _format_cardinality(self, cardinality: Cardinality) -> str:
        if not cardinality:
            return ""
        names = self.alignment_names(cardinality)
        parts = ", ".join(
            name + ("[desc]" if axis.descending else "") + ("?" if axis.optional else "")
            for name, axis in zip(names, cardinality, strict=True)
        )
        suffix = f"({parts},)" if len(cardinality) == 1 else f"({parts})"
        return f" @ {suffix}"

    def alignment_names(self, cardinality: Cardinality) -> list[str]:
        """Names for the cardinality's alignments, outermost first; an alignment
        keeps its name for the life of this formatter."""
        return [self._alignment_name(axis.alignment) for axis in cardinality]

    def _alignment_name(self, alignment: Alignment) -> str:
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
            case lqp.ListLiteralNode(elements=elements, depth=depth):
                elements_str = ", ".join(self.visit(element) for element in elements)
                expr = f"list_literal [{elements_str}] depth {depth}"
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
            case lqp.SortNode(input=input_node, key=key_node):
                expr = f"sort {self.visit(input_node)} by {self.visit(key_node)}"
            case lqp.PrefixNode(input=input_node):
                expr = f"prefix {self.visit(input_node)}"
            case lqp.DirectionNode(input=input_node, descending=descending):
                direction = "desc" if descending else "asc"
                expr = f"{direction} {self.visit(input_node)}"
            case lqp.BinaryExprNode(signature=signature, left=left, right=right):
                expr = (
                    f"binary_expr {signature.declared_by.name}"
                    f" {self.visit(left)} {self.visit(right)}"
                )
            case lqp.UnaryExprNode(signature=signature, operand=operand):
                expr = f"unary_expr {signature.declared_by.name} {self.visit(operand)}"
            case lqp.AggregateNode(signature=signature, operand=operand):
                expr = f"aggregate {signature.declared_by.name} {self.visit(operand)}"
            case lqp.CoalesceNode(value=value, fallback=fallback, to_float=to_float):
                expr = f"coalesce {self.visit(value)} {self.visit(fallback)} to_float {to_float}"
            case lqp.HasValueNode(operand=operand):
                expr = f"has_value {self.visit(operand)}"
            case lqp.AssertPresentNode(operand=operand, depth=depth):
                expr = f"assert_present {self.visit(operand)} depth {depth}"
            case _:
                assert_never(node)
        node_ref = f"%{len(self.lines)}"
        self.lines.append(f"{node_ref} = {expr} : {self._type_formatter.format(node.output_type)}")
        return node_ref
