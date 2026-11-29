import re
from typing import Any

import pytest

from nql.catalog import SchemaCatalog
from nql.planner.lqp.builder import Builder
from nql.planner.lqp.format import TypeFormatter, format_lqp
from nql.planner.parser import Parser
from nql.tooling.plan_graph import lqp_graph
from nql.types import IntType, NqlType
from nql.types.cardinality import Axis
from tests.catalog import table_alignment
from tests.queries import (
    ACCESS_AND_PROJECTION_QUERIES,
    AGGREGATE_QUERIES,
    BINDER_QUERIES,
    FILTER_QUERIES,
    FLATTEN_QUERIES,
    GROUP_BY_QUERIES,
    IT_QUERIES,
    NESTED_CARDINALITY_QUERIES,
    PIPE_QUERIES,
    SCALAR_EXPRESSION_QUERIES,
    SCOPE_QUERIES,
    VALUE_CONSTRUCTION_QUERIES,
    VALUE_PROJECTION_QUERIES,
)

ALL_QUERIES = [
    *VALUE_CONSTRUCTION_QUERIES,
    *SCALAR_EXPRESSION_QUERIES,
    *FILTER_QUERIES,
    *GROUP_BY_QUERIES,
    *FLATTEN_QUERIES,
    *AGGREGATE_QUERIES,
    *ACCESS_AND_PROJECTION_QUERIES,
    *SCOPE_QUERIES,
    *NESTED_CARDINALITY_QUERIES,
    *IT_QUERIES,
    *PIPE_QUERIES,
    *VALUE_PROJECTION_QUERIES,
    *BINDER_QUERIES,
]


def build(source: str, catalog: SchemaCatalog) -> tuple[str, dict[str, Any]]:
    node = Parser().parse(source)
    builder = Builder(catalog)
    root = builder.build(node)
    return format_lqp(root), lqp_graph(root, source_span=builder.source_span)


@pytest.mark.parametrize("source", ALL_QUERIES)
def test_graph_matches_text_plan(source: str, catalog: SchemaCatalog) -> None:
    """Node %N of the graph is line %N of `format_lqp`: same kind, same
    type, and its edges come from the line's references in order."""
    text, graph = build(source, catalog)
    lines = text.splitlines()
    assert [node["id"] for node in graph["nodes"]] == list(range(len(lines)))
    assert graph["root"] == len(lines) - 1
    for node, line in zip(graph["nodes"], lines, strict=True):
        head, type_text = line.rsplit(" : ", 1)
        _, expression = head.split(" = ", 1)
        kind = expression.split(" ", 1)[0]
        assert (node["kind"], node["type"]) == (kind, type_text)
        alignments = type_text.rsplit(" @ ", 1)[1] if type_text.endswith(")") else "()"
        assert node["alignments"] == re.findall(r"[A-Z]+", alignments)
        sources = [edge["source"] for edge in graph["edges"] if edge["target"] == node["id"]]
        if kind in ("literal", "scan"):
            assert sources == []
        else:
            assert sources == [int(ref) for ref in re.findall(r"%(\d+)", expression)]


def test_shared_node_appears_once(catalog: SchemaCatalog) -> None:
    _, graph = build("{price: 79.0, qty: 2, total: price * qty}", catalog)
    kinds = [node["kind"] for node in graph["nodes"]]
    assert kinds == ["literal", "literal", "binary_expr", "projection"]
    assert graph["edges"] == [
        {"source": 0, "target": 2, "role": "left"},
        {"source": 1, "target": 2, "role": "right"},
        {"source": 0, "target": 3, "role": "price"},
        {"source": 1, "target": 3, "role": "qty"},
        {"source": 2, "target": 3, "role": "total"},
    ]


def test_detail_and_shape_edges(catalog: SchemaCatalog) -> None:
    _, graph = build("students[cohort >= 2023].{input: name, c: cohort + 1}", catalog)
    details = {node["id"]: (node["kind"], node.get("detail")) for node in graph["nodes"]}
    assert ("scan", "students") in details.values()
    assert ("field_access", "cohort") in details.values()
    assert ("literal", "2023") in details.values()
    assert ("binary_expr", ">=") in details.values()
    assert ("filter", None) in details.values()
    assert ("lift", None) in details.values()
    shape = [(details[e["target"]][0], e["role"]) for e in graph["edges"] if e.get("shape")]
    # A field named `input` is data; only the projection's input slot and
    # lift donors are shape edges.
    assert ("projection", "input") in shape
    assert ("lift", "donor") in shape
    assert all(role in ("input", "donor") for _, role in shape)
    assert sum(1 for kind, role in shape if (kind, role) == ("projection", "input")) == 1


def test_lift_carries_its_zip_depth(catalog: SchemaCatalog) -> None:
    # `t` is zipped with each lecture's course; the literal pairs with nothing.
    _, graph = build("courses.{t: title, x: lectures.{course: t, tag: 1}}", catalog)
    lifts = sorted(node["zip_depth"] for node in graph["nodes"] if node["kind"] == "lift")
    assert lifts == [0, 1]
    assert all("zip_depth" not in node for node in graph["nodes"] if node["kind"] != "lift")


@pytest.mark.parametrize(
    ("source", "detail"),
    [
        ('"shipped"', '"shipped"'),
        ('"café"', '"café"'),
        (r'"say \"hi\""', r'"say \"hi\""'),
        (r'"a\\b"', r'"a\\b"'),
        ("true", "true"),
        ("false", "false"),
        ("2.5", "2.5"),
        ("7", "7"),
    ],
)
def test_literal_detail_is_nql_source(source: str, detail: str, catalog: SchemaCatalog) -> None:
    _, graph = build(source, catalog)
    assert graph["nodes"] == [
        {
            "id": 0,
            "kind": "literal",
            "detail": detail,
            "type": graph["nodes"][0]["type"],
            "alignments": [],
            "type_tree": graph["nodes"][0]["type_tree"],
            "span": {"start": 0, "end": len(source)},
        }
    ]


def test_type_tree_names_alignments_like_the_edges(catalog: SchemaCatalog) -> None:
    _, graph = build("students[cohort >= 2023].{name, n: cohort + 1}", catalog)
    for node in graph["nodes"]:
        assert [axis["alignment"] for axis in node["type_tree"]["axes"]] == node["alignments"]
    filtered = next(node for node in graph["nodes"] if node["kind"] == "filter")
    assert filtered["type_tree"] == {
        "name": "",
        "type": "struct",
        "optional": False,
        "axes": [{"alignment": name, "optional": False} for name in filtered["alignments"]],
        "fields": [
            {"name": "name", "type": "text", "optional": False, "axes": []},
            {"name": "cohort", "type": "int", "optional": False, "axes": []},
        ],
    }


def test_shared_formatter_keeps_names_across_outputs(catalog: SchemaCatalog) -> None:
    """A formatter passed to both keeps the names it already gave out, and
    the graph and the text plan continue from them identically."""
    node = Parser().parse("students[cohort >= 2023].{name}")
    root = Builder(catalog).build(node)
    formatter = TypeFormatter()
    seed = table_alignment()
    assert (
        formatter.format(
            NqlType(IntType(), cardinality=(Axis(seed, optional=False),), optional=False)
        )
        == "int @ (A,)"
    )
    text = format_lqp(root, type_formatter=formatter)
    assert text != format_lqp(root)
    assert re.findall(r"@ \(([A-Z]+)", text)[0] == "B"
    graph = lqp_graph(root, type_formatter=formatter)
    lines = text.splitlines()
    for graph_node, line in zip(graph["nodes"], lines, strict=True):
        assert graph_node["type"] == line.rsplit(" : ", 1)[1]
    assert formatter.alignment_names((Axis(seed, optional=False),)) == ["A"]


@pytest.mark.parametrize("source", ALL_QUERIES)
def test_every_node_has_a_span_in_the_query(source: str, catalog: SchemaCatalog) -> None:
    _, graph = build(source, catalog)
    for node in graph["nodes"]:
        span = node["span"]
        assert 0 <= span["start"] < span["end"] <= len(source), (node, source)


def spans_by_kind(source: str, catalog: SchemaCatalog) -> list[tuple[str, str]]:
    _, graph = build(source, catalog)
    return [
        (node["kind"], source[node["span"]["start"] : node["span"]["end"]])
        for node in graph["nodes"]
    ]


def test_sibling_ref_shares_its_definition_span(catalog: SchemaCatalog) -> None:
    assert spans_by_kind("{price: 79.0, qty: 2, total: price * qty}", catalog) == [
        ("literal", "79.0"),
        ("literal", "2"),
        ("binary_expr", "price * qty"),
        ("projection", "{price: 79.0, qty: 2, total: price * qty}"),
    ]


def test_builder_added_nodes_take_the_source_they_stand_for(catalog: SchemaCatalog) -> None:
    # A lift spans the expression it lifts; a group key spans its `by:` struct.
    spans = spans_by_kind("students[cohort >= 2023]", catalog)
    assert ("lift", "2023") in spans
    spans = spans_by_kind("group(students, by: {cohort})", catalog)
    assert ("projection", "{cohort}") in spans
    spans = spans_by_kind("students.{*}", catalog)
    assert ("field_access", "*") in spans


def test_group_into_spans(catalog: SchemaCatalog) -> None:
    # Under `into:`, the group node, its key and the projection that puts
    # the key's fields before `into:`'s span the call. A key field spans its
    # `by:` field, and each of `into:`'s fields its `into:` field. `it` spans
    # its first use, and the `into:` projection its struct.
    source = "group(students, by: {cohort}, into: {n: count(it)})"
    assert spans_by_kind(source, catalog) == [
        ("scan", "students"),
        ("field_access", "cohort"),
        ("projection", "{cohort}"),
        ("group", source),
        ("field_access", source),
        ("field_access", "cohort"),
        ("field_access", "it"),
        ("aggregate", "count(it)"),
        ("projection", "{n: count(it)}"),
        ("field_access", "n: count(it)"),
        ("projection", source),
    ]


@pytest.mark.parametrize(
    ("source", "kind", "text"),
    [
        ("students[cohort > 2023].{name}", "filter", "[cohort > 2023]"),
        ("students[cohort > 2023].{name}", "projection", ".{name}"),
        ("(students | it).{name}", "projection", ".{name}"),
        ("((students)) [cohort > 2023]", "filter", "[cohort > 2023]"),
        ("students\n  .{name}", "projection", ".{name}"),
        ("( students ) . { name }", "projection", ". { name }"),
        ('students[cohort > 2023][name = "Ann"]', "filter", "[cohort > 2023]"),
        ('students[cohort > 2023][name = "Ann"]', "filter", '[name = "Ann"]'),
    ],
)
def test_filter_and_projection_span_their_own_text(
    source: str, kind: str, text: str, catalog: SchemaCatalog
) -> None:
    assert (kind, text) in spans_by_kind(source, catalog)
