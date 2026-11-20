"""Describes an LQP as nodes and edges for the playground's plan graph."""

from __future__ import annotations

import json
from collections.abc import Callable
from typing import Any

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
    graph = _PlanGraph(source_span, type_formatter or TypeFormatter())
    root_id = graph.visit(root)
    return {"root": root_id, "nodes": graph.nodes, "edges": graph.edges}


class _PlanGraph(lqp.LQPVisitor[int]):
    """Appends each node to `nodes` and its slots to `edges`; a node's result
    is its id."""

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

    def _node(
        self,
        n: lqp.LQPNode,
        kind: str,
        detail: str | None,
        slots: list[tuple[str, int]],
        field_slots: tuple[tuple[str, int], ...] = (),
    ) -> int:
        """Emit `n` and an edge from each of its slots: `slots` by attribute
        name, then a projection's `field_slots` by field name."""
        idx = len(self.nodes)
        node: dict[str, Any] = {"id": idx, "kind": kind}
        if detail is not None:
            node["detail"] = detail
        if isinstance(n, lqp.LiftNode):
            node["zip_depth"] = n.zip_depth
        node["type"] = self._type_formatter.format(n.output_type)
        node["alignments"] = self._type_formatter.alignment_names(n.output_type.cardinality)
        # The same formatter names the tree's alignments, so they match the edges.
        node["type_tree"] = describe_type("", n.output_type, self._type_formatter)
        span = self._source_span(n) if self._source_span is not None else None
        if span is not None:
            node["span"] = {"start": span.start, "end": span.end}
        self.nodes.append(node)
        for role, source in slots:
            self._edge(source, idx, role, shape=role in n.shape_slots)
        for name, source in field_slots:
            self._edge(source, idx, name, shape=False)
        return idx

    def _edge(self, source: int, target: int, role: str, *, shape: bool) -> None:
        edge: dict[str, Any] = {"source": source, "target": target, "role": role}
        if shape:
            edge["shape"] = True
        self.edges.append(edge)

    def visit_literal(self, node: lqp.LiteralNode) -> int:
        return self._node(node, "literal", _nql_literal(node.value), [])

    def visit_scan(self, node: lqp.ScanNode) -> int:
        return self._node(node, "scan", node.key, [])

    def visit_projection(
        self,
        node: lqp.ProjectionNode,
        input: int | None,
        fields: tuple[tuple[str, int], ...],
    ) -> int:
        slots = [("input", input)] if input is not None else []
        return self._node(node, "projection", None, slots, fields)

    def visit_field_access(self, node: lqp.FieldAccessNode, producer: int) -> int:
        return self._node(node, "field_access", node.field_name, [("producer", producer)])

    def visit_lift(self, node: lqp.LiftNode, producer: int, donor: int) -> int:
        return self._node(node, "lift", None, [("producer", producer), ("donor", donor)])

    def visit_filter(self, node: lqp.FilterNode, input: int, predicate: int) -> int:
        return self._node(node, "filter", None, [("input", input), ("predicate", predicate)])

    def visit_group_by(self, node: lqp.GroupByNode, input: int, key: int) -> int:
        return self._node(node, "group", None, [("input", input), ("key", key)])

    def visit_flatten(self, node: lqp.FlattenNode, input: int) -> int:
        return self._node(node, "flatten", None, [("input", input)])

    def visit_binary_expr(self, node: lqp.BinaryExprNode, left: int, right: int) -> int:
        return self._node(node, "binary_expr", node.op.symbol, [("left", left), ("right", right)])

    def visit_unary_expr(self, node: lqp.UnaryExprNode, operand: int) -> int:
        return self._node(node, "unary_expr", node.op.symbol, [("operand", operand)])

    def visit_aggregate(self, node: lqp.AggregateNode, operand: int) -> int:
        return self._node(node, "aggregate", node.function.name, [("operand", operand)])
