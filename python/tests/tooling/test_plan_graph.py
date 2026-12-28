import re
from typing import Any

import pytest

from nql.catalog import SchemaCatalog
from nql.planner import lqp
from nql.planner.lqp.builder import Builder
from nql.planner.lqp.format import TypeFormatter, format_lqp
from nql.planner.parser import Parser
from nql.tooling.plan_graph import lqp_graph
from nql.types.cardinality import Axis
from nql.types.default_catalog import FLOAT, INT, TYPE_CATALOG
from nql.types.type import NqlType, wrap
from tests.catalogs import build_optional_catalog, table_alignment
from tests.plan_checks import check_graph_matches_text_plan


def build(source: str, catalog: SchemaCatalog) -> tuple[str, dict[str, Any]]:
    node = Parser().parse(source)
    builder = Builder(catalog)
    root = builder.build(node)
    return format_lqp(root), lqp_graph(root, source_span=builder.source_span)


def test_shared_node_appears_once(catalog: SchemaCatalog) -> None:
    # `qty`, an int, is cast to float for `*`; its literal is shared by the
    # cast and the struct.
    _, graph = build("{price: 79.0, qty: 2, total: price * qty}", catalog)
    kinds = [node["kind"] for node in graph["nodes"]]
    assert kinds == ["literal", "literal", "cast", "function", "struct"]
    assert graph["edges"] == [
        {"source": 1, "target": 2, "role": "operand"},
        {"source": 0, "target": 3, "role": "left"},
        {"source": 2, "target": 3, "role": "right"},
        {"source": 0, "target": 4, "role": "price"},
        {"source": 1, "target": 4, "role": "qty"},
        {"source": 3, "target": 4, "role": "total"},
    ]


def test_an_implicit_cast_shows_its_target(catalog: SchemaCatalog) -> None:
    _, graph = build("{price: 79.0, qty: 2, total: price * qty}", catalog)
    cast = graph["nodes"][2]
    assert (cast["kind"], cast["detail"], cast["type"]) == ("cast", "float", "float")
    assert (cast["cast_if"], cast["depth"]) == (False, 0)


def test_a_cast_if_exports_its_target_cast_if_and_depth() -> None:
    conversion = TYPE_CATALOG.conversion(INT, FLOAT)
    assert conversion is not None
    outer = Axis(table_alignment(), optional=False)
    inner = Axis(table_alignment(), optional=False)
    operand = lqp.ScanNode(output_type=wrap(NqlType(INT, optional=False), (outer, inner)), key="xs")
    cast = lqp.CastNode(
        output_type=wrap(
            NqlType(FLOAT, optional=False), (outer, Axis(inner.alignment, optional=True))
        ),
        operand=operand,
        conversion=conversion,
        cast_if=True,
        depth=1,
    )
    check_graph_matches_text_plan(Builder(SchemaCatalog()), cast)
    (graph_cast,) = [node for node in lqp_graph(cast)["nodes"] if node["kind"] == "cast"]
    assert (graph_cast["detail"], graph_cast["cast_if"], graph_cast["depth"]) == (
        "list(float)?",
        True,
        1,
    )


def test_a_cast_without_a_conversion_exports_its_target_and_depth() -> None:
    _, graph = build("r5!", build_optional_catalog())
    cast = graph["nodes"][-1]
    assert (cast["kind"], cast["detail"], cast["depth"]) == ("cast", "struct(f: int)", 0)


def test_detail_and_shape_edges(catalog: SchemaCatalog) -> None:
    _, graph = build("students[cohort >= 2023]->{input: name, c: cohort + 1}", catalog)
    details = {node["id"]: (node["kind"], node.get("detail")) for node in graph["nodes"]}
    assert ("scan", "students") in details.values()
    assert ("field_access", "cohort") in details.values()
    assert ("literal", "2023") in details.values()
    assert ("function", ">=") in details.values()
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
    _, graph = build("courses->{t: title, x: lectures->{course: t, tag: 1}}", catalog)
    lifts = sorted(node["zip_depth"] for node in graph["nodes"] if node["kind"] == "lift")
    assert lifts == [0, 1]
    assert all("zip_depth" not in node for node in graph["nodes"] if node["kind"] != "lift")


def test_list_literal_carries_its_depth_and_element_positions(catalog: SchemaCatalog) -> None:
    # One list per student, of its name and a literal lifted to it.
    _, graph = build('students->{pair: [name, "x"]}', catalog)
    (literal,) = [node for node in graph["nodes"] if node["kind"] == "list_literal"]
    assert literal["depth"] == 1
    roles = [e["role"] for e in graph["edges"] if e["target"] == literal["id"]]
    assert roles == ["0", "1"]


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
    _, graph = build("students[cohort >= 2023]->{name, n: cohort + 1}", catalog)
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
    node = Parser().parse("students[cohort >= 2023]->{name}")
    root = Builder(catalog).build(node)
    formatter = TypeFormatter()
    seed = table_alignment()
    assert (
        formatter.format(wrap(NqlType(INT, optional=False), (Axis(seed, optional=False),)))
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


def spans_by_kind(source: str, catalog: SchemaCatalog) -> list[tuple[str, str]]:
    _, graph = build(source, catalog)
    return [
        (node["kind"], source[node["span"]["start"] : node["span"]["end"]])
        for node in graph["nodes"]
    ]


def test_sibling_ref_shares_its_definition_span(catalog: SchemaCatalog) -> None:
    # An implicit cast spans its operand where it is read, `qty`.
    assert spans_by_kind("{price: 79.0, qty: 2, total: price * qty}", catalog) == [
        ("literal", "79.0"),
        ("literal", "2"),
        ("cast", "qty"),
        ("function", "price * qty"),
        ("struct", "{price: 79.0, qty: 2, total: price * qty}"),
    ]


def test_an_implicit_cast_spans_its_operand_at_each_use(catalog: SchemaCatalog) -> None:
    # An aggregate's cast spans its argument; each read of a field is cast
    # on its own, spanning that read.
    assert ("cast", "students->cohort") in spans_by_kind("avg(students->cohort)", catalog)
    spans = spans_by_kind("students->(cohort * 0.5 + cohort)", catalog)
    casts = [span for kind, span in spans if kind == "cast"]
    assert casts == ["cohort", "cohort"]
    starts = [
        node["span"]["start"]
        for node in build("students->(cohort * 0.5 + cohort)", catalog)[1]["nodes"]
        if node["kind"] == "cast"
    ]
    assert starts == [11, 26]


def test_builder_added_nodes_take_the_source_they_stand_for(catalog: SchemaCatalog) -> None:
    # A lift spans the expression it lifts; a group key spans its `by:` struct.
    spans = spans_by_kind("students[cohort >= 2023]", catalog)
    assert ("lift", "2023") in spans
    spans = spans_by_kind("group(students, by: {cohort})", catalog)
    assert ("struct", "{cohort}") in spans
    spans = spans_by_kind("students->{*}", catalog)
    assert ("field_access", "*") in spans


def test_group_into_spans(catalog: SchemaCatalog) -> None:
    # Under `into:`, the group node, its key and the struct that puts the
    # key's fields before `into:`'s span the call. A key field spans its
    # `by:` field, and each of `into:`'s fields its `into:` field. `it` spans
    # its first use, and the `into:` struct its struct.
    source = "group(students, by: {cohort}, into: {n: count(it)})"
    assert spans_by_kind(source, catalog) == [
        ("scan", "students"),
        ("field_access", "cohort"),
        ("struct", "{cohort}"),
        ("group", source),
        ("field_access", source),
        ("field_access", "cohort"),
        ("field_access", "it"),
        ("aggregate", "count(it)"),
        ("struct", "{n: count(it)}"),
        ("field_access", "n: count(it)"),
        ("struct", source),
    ]


@pytest.mark.parametrize(
    ("source", "kind", "text"),
    [
        ("students[cohort > 2023]->{name}", "filter", "[cohort > 2023]"),
        ("students[cohort > 2023]->{name}", "projection", "->{name}"),
        ("students[cohort > 2023]->{name}", "struct", "{name}"),
        ("students[cohort > 2023]->(name)", "projection", "->(name)"),
        ("courses->[lectures->(week)]", "projection", "->(week)"),
        ("( students ) ->( name )", "projection", "->( name )"),
        ("( term ) . ( name )", "projection", ". ( name )"),
        ("(students | it)->{name}", "projection", "->{name}"),
        ("((students)) [cohort > 2023]", "filter", "[cohort > 2023]"),
        ("students\n  ->{name}", "projection", "->{name}"),
        ("( students ) ->{ name }", "projection", "->{ name }"),
        ('students[cohort > 2023][name = "Ann"]', "filter", "[cohort > 2023]"),
        ('students[cohort > 2023][name = "Ann"]', "filter", '[name = "Ann"]'),
    ],
)
def test_filter_and_projection_span_their_own_text(
    source: str, kind: str, text: str, catalog: SchemaCatalog
) -> None:
    assert (kind, text) in spans_by_kind(source, catalog)
