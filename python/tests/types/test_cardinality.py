"""Cardinalities compare axis by axis, and an alignment records how it was
made. That each minted alignment is introduced by exactly one node is
checked on every plan of tests/queries.py (tests/plan_checks.py)."""

from dataclasses import fields

import pytest

from nql.catalog import SchemaCatalog
from nql.planner import lqp
from nql.planner.lqp.builder import Builder
from nql.planner.parser import Parser
from nql.types.cardinality import (
    Alignment,
    Axis,
    Cardinality,
    CatalogEntry,
    Minted,
    same_cardinality,
)
from nql.types.default_catalog import INT
from nql.types.element import BOOL, FieldDef, StructType
from nql.types.type import NqlType, cardinality_of, wrap
from tests.catalogs import CatalogAlignments, table_alignment
from tests.plan_checks import Nodes, minted_by


def test_same_cardinality_compares_axes_by_position() -> None:
    a, b = (
        Axis(table_alignment(), optional=False),
        Axis(table_alignment(), optional=False),
    )
    assert same_cardinality((a, b), (a, b))
    assert same_cardinality((), ())
    assert not same_cardinality((a, b), (b, a))
    assert not same_cardinality((a,), (a, a))
    assert not same_cardinality((a,), (Axis(table_alignment(), optional=False),))


def test_same_cardinality_compares_whether_lists_may_be_null() -> None:
    alignment = table_alignment()
    assert not same_cardinality(
        (Axis(alignment, optional=False),), (Axis(alignment, optional=True),)
    )


def axis(alignment: Alignment) -> Axis:
    return Axis(alignment, optional=False)


def rows(*alignments: Alignment) -> lqp.ScanNode:
    return lqp.ScanNode(output_type=row_type(tuple(map(axis, alignments))), key="rows")


def row_type(cardinality: Cardinality) -> NqlType:
    return wrap(
        cardinality,
        NqlType(StructType(fields=(FieldDef("x", NqlType(INT, optional=False)),)), optional=False),
    )


def filtered(source: lqp.LQPNode) -> lqp.FilterNode:
    """`source` filtered on its last axis, minting a fresh alignment."""
    cardinality = cardinality_of(source.output_type)
    predicate = lqp.ScanNode(
        output_type=wrap(cardinality, NqlType(BOOL, optional=False)), key="keep"
    )
    return lqp.FilterNode(
        output_type=row_type((*cardinality[:-1], axis(Alignment(Minted.ROWS)))),
        input=source,
        predicate=predicate,
    )


def only_node[N](root: lqp.LQPNode, kind: type[N]) -> N:
    """The one node of `kind` in the plan under `root`."""
    collector = Nodes()
    collector.visit(root)
    [node] = [node for node in collector.nodes if isinstance(node, kind)]
    return node


def test_minting_nodes_mint_alignments_of_their_kind(
    parser: Parser, catalog: SchemaCatalog
) -> None:
    for source, kind in [
        ('degrees[name = "MSc Communications"]', lqp.FilterNode),
        ("group(results, by: {course_title})", lqp.GroupByNode),
        ("flatten(degrees.years)", lqp.FlattenNode),
        ("degrees.([{y: years}, {y: years}])", lqp.ListLiteralNode),
        ("single(degrees)", lqp.AggregateNode),
    ]:
        node = only_node(Builder(catalog).build(parser.parse(source)), kind)
        minted = minted_by(node)
        assert minted
        for alignment, minted_as in minted:
            assert alignment.origin is minted_as


def test_a_filter_rejects_a_catalog_alignment_as_its_rows() -> None:
    source = rows(table_alignment())
    predicate = lqp.ScanNode(
        output_type=wrap(cardinality_of(source.output_type), NqlType(BOOL, optional=False)),
        key="keep",
    )
    with pytest.raises(AssertionError, match="not minted as rows"):
        lqp.FilterNode(
            output_type=row_type((axis(table_alignment()),)), input=source, predicate=predicate
        )


def test_catalog_alignments_name_their_entries(catalog_alignments: CatalogAlignments) -> None:
    paths = {getattr(catalog_alignments, f.name).origin for f in fields(catalog_alignments)}
    assert CatalogEntry("degrees.years") in paths
    assert all(isinstance(path, CatalogEntry) for path in paths)
