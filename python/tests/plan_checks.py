"""Checks that hold for every plan the builder makes. The snapshot test
(tests/planner/snapshot) and the equivalence tests (`compile_query`) run them
on every query of tests/queries.py that builds."""

import re

from nql.planner import lqp
from nql.planner.lqp.builder import Builder
from nql.planner.lqp.format import format_lqp
from nql.planner.lqp.visitor import LQPVisitor, Slot
from nql.tooling.plan_graph import lqp_graph
from nql.types.alignments import alignments_of, first_lists
from nql.types.cardinality import Alignment, CatalogEntry, Minted
from nql.types.element import StructType
from nql.types.type import cardinality_of, element_kind, relative_field_type


def check_plan(source: str, builder: Builder, plan: lqp.LQPNode) -> None:
    """Run every check on `plan`, which `builder` built from `source`."""
    check_graph_matches_text_plan(builder, plan)
    check_every_node_has_a_span_in_the_query(source, builder, plan)
    check_every_minted_alignment_is_introduced_by_exactly_one_node(source, plan)


def check_graph_matches_text_plan(builder: Builder, plan: lqp.LQPNode) -> None:
    """Node %N of the graph is line %N of `format_lqp`: same kind, same
    type, and its edges come from the line's references in order."""
    graph = lqp_graph(plan, source_span=builder.source_span)
    lines = format_lqp(plan).splitlines()
    assert [node["id"] for node in graph["nodes"]] == list(range(len(lines)))
    assert graph["root"] == len(lines) - 1
    for node, line in zip(graph["nodes"], lines, strict=True):
        head, type_text = line.rsplit(" : ", 1)
        _, expression = head.split(" = ", 1)
        kind = expression.split(" ", 1)[0]
        if kind == "cast?":
            # The text spells a `cast_if` cast `cast?`; the graph says `cast` with `cast_if`.
            assert node["cast_if"] is True
            kind = "cast"
        elif kind == "cast":
            assert node["cast_if"] is False
        assert (node["kind"], node["type"]) == (kind, type_text)
        alignments = type_text.rsplit(" @ ", 1)[1] if type_text.endswith(")") else "()"
        assert node["alignments"] == re.findall(r"[A-Z]+", alignments)
        sources = [edge["source"] for edge in graph["edges"] if edge["target"] == node["id"]]
        if kind in ("literal", "scan"):
            assert sources == []
        else:
            assert sources == [int(ref) for ref in re.findall(r"%(\d+)", expression)]


def check_every_node_has_a_span_in_the_query(
    source: str, builder: Builder, plan: lqp.LQPNode
) -> None:
    graph = lqp_graph(plan, source_span=builder.source_span)
    for node in graph["nodes"]:
        span = node["span"]
        assert 0 <= span["start"] < span["end"] <= len(source), (node, source)


def check_every_minted_alignment_is_introduced_by_exactly_one_node(
    source: str, plan: lqp.LQPNode
) -> None:
    """Each minted alignment in the plan is minted by one node, as the kind
    its origin says, and no node mints a catalog alignment."""
    collector = Nodes()
    collector.visit(plan)
    minters: dict[Alignment, lqp.LQPNode] = {}
    for node in collector.nodes:
        for alignment, minted_as in minted_by(node):
            assert alignment.origin is minted_as, source
            assert alignment not in minters, source
            minters[alignment] = node
    for node in collector.nodes:
        for alignment in alignments_of(node.output_type):
            match alignment.origin:
                case Minted():
                    assert alignment in minters, source
                case CatalogEntry():
                    pass


class Nodes(LQPVisitor[None]):
    """Collects every node of a plan."""

    def __init__(self) -> None:
        super().__init__()
        self.nodes: list[lqp.LQPNode] = []

    def visit_node(self, node: lqp.LQPNode, slots: tuple[Slot, ...]) -> None:
        self.nodes.append(node)


def minted_by(node: lqp.LQPNode) -> list[tuple[Alignment, Minted]]:
    """The alignments `node` mints, and what it mints each as."""
    match node:
        case lqp.FilterNode(predicate=predicate):
            # The filtered axis is the predicate's last.
            filtered = len(cardinality_of(predicate.output_type)) - 1
            return [(cardinality_of(node.output_type)[filtered].alignment, Minted.ROWS)]
        case lqp.FlattenNode():
            joined_axis = cardinality_of(node.output_type)[node.context_depth]
            return [(joined_axis.alignment, Minted.ROWS)]
        case lqp.ListLiteralNode(depth=depth):
            # Every axis past the context, those inside struct fields included.
            past_context = relative_field_type(
                node.output_type, cardinality_of(node.output_type)[:depth]
            )
            return [(alignment, Minted.LITERAL) for alignment in alignments_of(past_context)]
        case lqp.GroupByNode():
            group_struct = element_kind(node.output_type)
            assert isinstance(group_struct, StructType)
            value_type = group_struct.get_field("value").field_type
            return [
                (cardinality_of(node.output_type)[-1].alignment, Minted.GROUPS),
                (cardinality_of(value_type)[0].alignment, Minted.VALUE),
            ]
        case lqp.AggregateNode():
            # The first list on each path into its result, each alignment once.
            output_per_row = relative_field_type(
                node.output_type, cardinality_of(node.output_type)[: node.context_depth]
            )
            picked = dict.fromkeys(
                cardinality_of(first)[0].alignment for first in first_lists(output_per_row)
            )
            return [(alignment, Minted.PICKED) for alignment in picked]
        case _:
            return []
