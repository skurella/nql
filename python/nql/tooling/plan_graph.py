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
from nql.types.type import cardinality_of, element_of
from nql.values import Scalar, TypeValue


def _nql_literal(value: Scalar | TypeValue) -> str:
    """The literal as NQL source writes it: double-quoted text, lowercase
    bools, a type by its name."""
    match value:
        case TypeValue():
            return str(value)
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
    A lift also carries its `zip_depth`, and an assert_present and a
    list_literal their `depth`. Each argument edge of a function also has
    `passed_by`, how its parameter is passed: "position" or "name".
    `type_tree` is the output type as a schema-style tree. With `source_span`
    (e.g. `Builder.source_span`), nodes carry the `span` of query text they
    came from. Pass the `type_formatter` given to `format_lqp` to share its
    alignment names."""
    graph = _PlanGraphVisitor(source_span, type_formatter or TypeFormatter())
    root_id = graph.visit(root)
    return {"root": root_id, "nodes": graph.nodes, "edges": graph.edges}


def _is_shape_slot(node: lqp.LQPNode, slot: Slot) -> bool:
    """Whether `slot` gives `node` its shape rather than data it computes
    with: a table projection's `input` and a lift's `donor` (docs/implementation/lqp.md)."""
    match node:
        case lqp.ProjectionNode():
            return slot.attribute == "input"
        case lqp.LiftNode():
            return slot.attribute == "donor"
        case _:
            return False


def _passed_by(node: lqp.LQPNode, position: int, slot: Slot) -> str | None:
    """How the parameter `slot` fills is passed, "position" or "name", for a
    function's argument; the visitor makes a function's slots in the order
    of its signature's parameters, each with its name as role."""
    match node:
        case lqp.FunctionNode(signature=signature):
            parameter = signature.parameters[position]
            assert parameter.name == slot.role, "FunctionNode slots follow its parameters"
            return parameter.passed_by.value
        case _:
            return None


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
            case lqp.ListLiteralNode():
                kind = "list_literal"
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
            case lqp.FunctionNode(signature=signature):
                kind, detail = "function", signature.declared_by.name
            case lqp.AggregateNode(signature=signature):
                kind, detail = "aggregate", signature.declared_by.name
            case lqp.CastNode():
                target = element_of(node.output_type)
                kind, detail = "cast", self._type_formatter.format(target)
            case lqp.CoalesceNode():
                kind = "coalesce"
            case lqp.HasValueNode():
                kind = "has_value"
            case lqp.AssertPresentNode():
                kind = "assert_present"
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
            case lqp.AssertPresentNode(depth=depth) | lqp.ListLiteralNode(depth=depth):
                entry["depth"] = depth
            case _:
                pass
        entry["type"] = self._type_formatter.format(node.output_type)
        entry["alignments"] = self._type_formatter.alignment_names(cardinality_of(node.output_type))
        # The same formatter names the tree's alignments, so they match the edges.
        entry["type_tree"] = describe_type("", node.output_type, self._type_formatter)
        span = self._source_span(node) if self._source_span is not None else None
        if span is not None:
            entry["span"] = {"start": span.start, "end": span.end}
        self.nodes.append(entry)
        for position, slot in enumerate(slots):
            edge: dict[str, Any] = {
                "source": self.visit(slot.child),
                "target": idx,
                "role": slot.role,
            }
            if (passed_by := _passed_by(node, position, slot)) is not None:
                edge["passed_by"] = passed_by
            if _is_shape_slot(node, slot):
                edge["shape"] = True
            self.edges.append(edge)
        return idx
