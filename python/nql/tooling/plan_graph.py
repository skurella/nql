"""Describes an LQP as nodes and edges for the playground's plan graph."""

from __future__ import annotations

import json
from collections.abc import Callable
from typing import Any, assert_never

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


def _kind_and_detail(n: lqp.LQPNode) -> tuple[str, str | None]:
    match n:
        case lqp.LiteralNode(value=v):
            return "literal", _nql_literal(v)
        case lqp.ScanNode(key=key):
            return "scan", key
        case lqp.ProjectionNode():
            return "projection", None
        case lqp.FieldAccessNode(field_name=name):
            return "field_access", name
        case lqp.LiftNode():
            return "lift", None
        case lqp.FilterNode():
            return "filter", None
        case lqp.GroupByNode():
            return "group", None
        case lqp.FlattenNode():
            return "flatten", None
        case lqp.BinaryExprNode(op=operator):
            return "binary_expr", operator.symbol
        case lqp.UnaryExprNode(op=operator):
            return "unary_expr", operator.symbol
        case lqp.AggregateNode(function=function):
            return "aggregate", function.name
        case _:
            assert_never(n)


def lqp_graph(
    root: lqp.LQPNode,
    *,
    source_span: Callable[[lqp.LQPNode], Span | None] | None = None,
    type_formatter: TypeFormatter | None = None,
    node_ids: dict[int, int] | None = None,
) -> dict[str, Any]:
    """Describe an LQP as JSON-ready nodes and producer-to-consumer edges.

    Node ids, types and alignment names match `format_lqp`'s `%N` lines: the
    same post-order walk, each shared node emitted once. `alignments` names the
    output type's cardinality, outermost first; empty for a singleton.
    A lift also carries its `zip_depth`.
    `type_tree` is the output type as a schema-style tree. With `source_span`
    (e.g. `Builder.source_span`), nodes carry the `span` of query text they
    came from. Pass the `type_formatter` given to `format_lqp` to share its
    alignment names. Pass an empty `node_ids` to get each node's id, keyed by
    the node's `id()`; it is kept out of the returned JSON."""
    type_formatter = type_formatter or TypeFormatter()
    ids: dict[int, int] = node_ids if node_ids is not None else {}
    assert not ids, "node_ids must start empty"
    nodes: list[dict[str, Any]] = []
    edges: list[dict[str, Any]] = []

    def walk(n: lqp.LQPNode) -> None:
        if id(n) in ids:
            return
        slots = lqp.slots(n)
        for slot in slots:
            walk(slot.child)
        idx = len(ids)
        ids[id(n)] = idx
        kind, detail = _kind_and_detail(n)
        node: dict[str, Any] = {"id": idx, "kind": kind}
        if detail is not None:
            node["detail"] = detail
        if isinstance(n, lqp.LiftNode):
            node["zip_depth"] = n.zip_depth
        node["type"] = type_formatter.format(n.output_type)
        node["alignments"] = type_formatter.alignment_names(n.output_type.cardinality)
        # The same formatter names the tree's alignments, so they match the edges.
        node["type_tree"] = describe_type("", n.output_type, type_formatter)
        span = source_span(n) if source_span is not None else None
        if span is not None:
            node["span"] = {"start": span.start, "end": span.end}
        nodes.append(node)
        for slot in slots:
            edge: dict[str, Any] = {
                "source": ids[id(slot.child)],
                "target": idx,
                "role": slot.role,
            }
            if slot.shape:
                edge["shape"] = True
            edges.append(edge)

    walk(root)
    return {"root": ids[id(root)], "nodes": nodes, "edges": edges}
