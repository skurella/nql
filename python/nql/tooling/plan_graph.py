"""Describes an LQP as nodes and edges for the playground's plan graph."""

from __future__ import annotations

import json
from collections.abc import Callable
from typing import Any, NamedTuple, assert_never

from nql.planner import lqp
from nql.planner.lqp_format import TypeFormatter
from nql.span import Span
from nql.tooling.schema_display import describe_type


def _nql_literal(value: int | float | str | bool) -> str:
    """The literal as NQL source writes it: double-quoted text, lowercase bools."""
    match value:
        case bool():
            return "true" if value else "false"
        case str():
            return json.dumps(value, ensure_ascii=False)
        case _:
            return repr(value)


def lqp_graph(
    root: lqp.LQPNode,
    *,
    source_span: Callable[[lqp.LQPNode], Span | None] | None = None,
    type_formatter: TypeFormatter | None = None,
) -> dict[str, Any]:
    """Describe an LQP as JSON-ready nodes and producer-to-consumer edges.

    Node ids, types and alignment names match `format_lqp`'s `%N` lines: the
    same post-order walk, each shared node emitted once. `alignments` names the
    output type's cardinality, outermost first; empty for a singleton.
    A lift also carries its `zip_depth`.
    `type_tree` is the output type as a schema-style tree. With `source_span`
    (e.g. `Builder.source_span`), nodes carry the `span` of query text they
    came from. Pass the `type_formatter` given to `format_lqp` to share its
    alignment names."""
    graph = _PlanGraphVisitor(source_span, type_formatter or TypeFormatter())
    root_id = graph.visit(root)
    return {"root": root_id, "nodes": graph.nodes, "edges": graph.edges}


class _Slot(NamedTuple):
    """One slot of an LQP node: its `role`, the `child` node in it, and
    whether it is a `shape` slot, giving the node its shape rather than data
    it computes with: a table projection's `input` and a lift's `donor`
    (docs/lqp.md)."""

    role: str
    child: lqp.LQPNode
    shape: bool


class _PlanGraphVisitor(lqp.LQPVisitor[int]):
    """Appends each node to `nodes` and an edge from each of its slots to
    `edges`; a node's result is its id."""

    def __init__(
        self,
        source_span: Callable[[lqp.LQPNode], Span | None] | None,
        type_formatter: TypeFormatter,
    ) -> None:
        super().__init__()
        self._source_span = source_span
        self._type_formatter = type_formatter
        self.nodes: list[dict[str, Any]] = []
        self.edges: list[dict[str, Any]] = []

    def visit_node(self, node: lqp.LQPNode) -> int:
        # In the order the text plan numbers them, which is the edge order.
        slots: list[_Slot]
        detail: str | None = None
        match node:
            case lqp.LiteralNode(value=v):
                kind, detail, slots = "literal", _nql_literal(v), []
            case lqp.ScanNode(key=key):
                kind, detail, slots = "scan", key, []
            case lqp.ProjectionNode(fields=fields, input=input_node):
                kind = "projection"
                slots = [_Slot("input", input_node, True)] if input_node is not None else []
                slots += [_Slot(name, child, False) for name, child in fields]
            case lqp.FieldAccessNode(producer=producer, field_name=name):
                kind, detail, slots = "field_access", name, [_Slot("producer", producer, False)]
            case lqp.LiftNode(producer=producer, donor=donor):
                kind = "lift"
                slots = [_Slot("producer", producer, False), _Slot("donor", donor, True)]
            case lqp.FilterNode(input=input_node, predicate=predicate):
                kind = "filter"
                slots = [_Slot("input", input_node, False), _Slot("predicate", predicate, False)]
            case lqp.GroupByNode(input=input_node, key=key_node):
                kind = "group"
                slots = [_Slot("input", input_node, False), _Slot("key", key_node, False)]
            case lqp.FlattenNode(input=input_node):
                kind, slots = "flatten", [_Slot("input", input_node, False)]
            case lqp.BinaryExprNode(op=operator, left=left, right=right):
                kind, detail = "binary_expr", operator.symbol
                slots = [_Slot("left", left, False), _Slot("right", right, False)]
            case lqp.UnaryExprNode(op=operator, operand=operand):
                kind, detail = "unary_expr", operator.symbol
                slots = [_Slot("operand", operand, False)]
            case lqp.AggregateNode(function=function, operand=operand):
                kind, detail = "aggregate", function.name
                slots = [_Slot("operand", operand, False)]
            case _:
                assert_never(node)

        idx = len(self.nodes)
        entry: dict[str, Any] = {"id": idx, "kind": kind}
        if detail is not None:
            entry["detail"] = detail
        if isinstance(node, lqp.LiftNode):
            entry["zip_depth"] = node.zip_depth
        entry["type"] = self._type_formatter.format(node.output_type)
        entry["alignments"] = self._type_formatter.alignment_names(node.output_type.cardinality)
        # The same formatter names the tree's alignments, so they match the edges.
        entry["type_tree"] = describe_type("", node.output_type, self._type_formatter)
        span = self._source_span(node) if self._source_span is not None else None
        if span is not None:
            entry["span"] = {"start": span.start, "end": span.end}
        self.nodes.append(entry)
        for slot in slots:
            edge: dict[str, Any] = {
                "source": self.visit(slot.child),
                "target": idx,
                "role": slot.role,
            }
            if slot.shape:
                edge["shape"] = True
            self.edges.append(edge)
        return idx
