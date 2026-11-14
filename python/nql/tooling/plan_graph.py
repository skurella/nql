"""Describes an LQP as nodes and edges for the playground's plan graph."""

from __future__ import annotations

import json
from collections.abc import Callable
from typing import Any, assert_never

from nql.planner import lqp
from nql.planner.lqp_format import TypeFormatter
from nql.span import Span
from nql.tooling.schema_display import describe_type

type _Slot = tuple[str, lqp.LQPNode, bool]


def _slots(n: lqp.LQPNode) -> list[_Slot]:
    """The node's input slots as (role, child, shape), in `format_lqp` walk
    order. `shape` marks slots that give the consumer its shape rather than
    data it computes with: a table projection's `input` and a lift's `donor`
    (docs/lqp.md)."""
    match n:
        case lqp.LiteralNode() | lqp.ScanNode():
            return []
        case lqp.ProjectionNode(fields=fields, input=input_node):
            head = [("input", input_node, True)] if input_node is not None else []
            return head + [(name, child, False) for name, child in fields]
        case lqp.FieldAccessNode(producer=producer):
            return [("producer", producer, False)]
        case lqp.LiftNode(producer=producer, donor=donor):
            return [("producer", producer, False), ("donor", donor, True)]
        case lqp.FilterNode(input=input_node, predicate=predicate):
            return [("input", input_node, False), ("predicate", predicate, False)]
        case lqp.GroupByNode(input=input_node, key=key_node):
            return [("input", input_node, False), ("key", key_node, False)]
        case lqp.BinaryExprNode(left=left, right=right):
            return [("left", left, False), ("right", right, False)]
        case lqp.UnaryExprNode(operand=operand) | lqp.AggregateNode(operand=operand):
            return [("operand", operand, False)]
        case _:
            assert_never(n)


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
        case lqp.BinaryExprNode(op=operator):
            return "binary_expr", operator.symbol
        case lqp.UnaryExprNode(op=operator):
            return "unary_expr", operator.symbol
        case lqp.AggregateNode(op=operator):
            return "aggregate", operator.name
        case _:
            assert_never(n)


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
    type_formatter = type_formatter or TypeFormatter()
    ids: dict[int, int] = {}
    nodes: list[dict[str, Any]] = []
    edges: list[dict[str, Any]] = []

    def walk(n: lqp.LQPNode) -> None:
        if id(n) in ids:
            return
        slots = _slots(n)
        for _, child, _ in slots:
            walk(child)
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
        node["type_tree"] = describe_type("", n.output_type, (), type_formatter)
        span = source_span(n) if source_span is not None else None
        if span is not None:
            node["span"] = {"start": span.start, "end": span.end}
        nodes.append(node)
        for role, child, shape in slots:
            edge: dict[str, Any] = {"source": ids[id(child)], "target": idx, "role": role}
            if shape:
                edge["shape"] = True
            edges.append(edge)

    walk(root)
    return {"root": ids[id(root)], "nodes": nodes, "edges": edges}
