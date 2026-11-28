"""Describes an LQP as nodes and edges for the playground's plan graph."""

from __future__ import annotations

import json
from collections.abc import Callable
from typing import Any, assert_never

from nql.planner import lqp
from nql.planner.lqp.format import TypeFormatter
from nql.planner.lqp.visitor import LQPVisitor, Slot
from nql.span import Span
from nql.tooling.schema_display import describe_type
from nql.types.syntax import type_syntax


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
    A lift also carries its `zip_depth`, an assert_present its `depth` and a
    coalesce its `to_float`.
    `type_tree` is the output type as a schema-style tree. With `source_span`
    (e.g. `Builder.source_span`), nodes carry the `span` of query text they
    came from. Pass the `type_formatter` given to `format_lqp` to share its
    alignment names."""
    graph = _PlanGraphVisitor(source_span, type_formatter or TypeFormatter())
    root_id = graph.visit(root)
    return {"root": root_id, "nodes": graph.nodes, "edges": graph.edges}


def _is_shape_slot(node: lqp.LQPNode, slot: Slot) -> bool:
    """Whether `slot` gives `node` its shape rather than data it computes
    with: a table projection's `input` and a lift's `donor` (docs/lqp.md)."""
    match node:
        case lqp.ProjectionNode():
            return slot.attribute == "input"
        case lqp.LiftNode():
            return slot.attribute == "donor"
        case _:
            return False


class _PlanGraphVisitor(LQPVisitor[int]):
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

    def visit_node(self, node: lqp.LQPNode, slots: tuple[Slot, ...]) -> int:
        # The node's kind, and the detail some kinds show beside it.
        detail: str | None = None
        match node:
            case lqp.LiteralNode(value=v):
                kind, detail = "literal", _nql_literal(v)
            case lqp.ScanNode(key=key):
                kind, detail = "scan", key
            case lqp.ProjectionNode():
                kind = "projection"
            case lqp.FieldAccessNode(field_name=name):
                kind, detail = "field_access", name
            case lqp.LiftNode():
                kind = "lift"
            case lqp.FilterNode():
                kind = "filter"
            case lqp.GroupByNode():
                kind = "group"
            case lqp.FlattenNode():
                kind = "flatten"
            case lqp.BinaryExprNode(op=operator):
                kind, detail = "binary_expr", operator.symbol
            case lqp.UnaryExprNode(op=operator):
                kind, detail = "unary_expr", operator.symbol
            case lqp.AggregateNode(function=function):
                kind, detail = "aggregate", function.name
            case lqp.SkipNullNode():
                kind = "skip_null"
            case lqp.RestoreNullNode():
                kind = "restore_null"
            case lqp.CoalesceNode():
                kind = "coalesce"
            case lqp.HasValueNode():
                kind = "has_value"
            case lqp.AssertPresentNode():
                kind = "assert_present"
            case lqp.DynamicFieldAccessNode(field_name=field_name):
                kind, detail = "dynamic_field_access", field_name
            case lqp.DynamicElementsNode():
                kind = "dynamic_elements"
            case lqp.DynamicCollectNode():
                kind = "dynamic_collect"
            case lqp.DynamicEntriesNode():
                kind = "dynamic_entries"
            case lqp.CastNode(cast_if=cast_if, target=target):
                kind = "cast_if" if cast_if else "cast"
                detail = type_syntax(target)
            case _:
                assert_never(node)

        # The node, then an edge from each of its slots.
        idx = len(self.nodes)
        entry: dict[str, Any] = {"id": idx, "kind": kind}
        if detail is not None:
            entry["detail"] = detail
        match node:
            case lqp.LiftNode(zip_depth=zip_depth):
                entry["zip_depth"] = zip_depth
            case lqp.AssertPresentNode(depth=depth):
                entry["depth"] = depth
            case lqp.CoalesceNode(to_float=to_float):
                entry["to_float"] = to_float
            case _:
                pass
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
            if _is_shape_slot(node, slot):
                edge["shape"] = True
            self.edges.append(edge)
        return idx
