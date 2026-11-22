"""Cardinalities compare axis by axis; minting nodes claim the alignments
they mint."""

from dataclasses import fields

import pytest

from nql.catalog import SchemaCatalog
from nql.planner import lqp
from nql.planner.lqp.builder import Builder
from nql.planner.lqp.visitor import LQPVisitor, Slot
from nql.planner.parser import Parser
from nql.types import BoolType, FieldDef, IntType, NqlType, StructType
from nql.types.cardinality import Alignment, Axis, Cardinality, Minted, claim, same_cardinality
from tests import queries
from tests.catalog import CatalogAlignments


def test_same_cardinality_compares_axes_by_position() -> None:
    a, b = Axis(Alignment(), optional=False), Axis(Alignment(), optional=False)
    assert same_cardinality((a, b), (a, b))
    assert same_cardinality((), ())
    assert not same_cardinality((a, b), (b, a))
    assert not same_cardinality((a,), (a, a))
    assert not same_cardinality((a,), (Axis(Alignment(), optional=False),))


def test_same_cardinality_compares_whether_lists_may_be_null() -> None:
    alignment = Alignment()
    assert not same_cardinality(
        (Axis(alignment, optional=False),), (Axis(alignment, optional=True),)
    )


def axis(alignment: Alignment) -> Axis:
    return Axis(alignment, optional=False)


def rows(*alignments: Alignment) -> lqp.ScanNode:
    return lqp.ScanNode(output_type=row_type(tuple(map(axis, alignments))), key="rows")


def row_type(cardinality: Cardinality) -> NqlType:
    return NqlType(
        StructType(fields=(FieldDef("x", NqlType(IntType(), optional=False)),)),
        cardinality=cardinality,
        optional=False,
    )


def filtered(source: lqp.LQPNode) -> lqp.FilterNode:
    """`source` filtered on its last axis, minting a fresh alignment."""
    cardinality = source.output_type.cardinality
    predicate = lqp.ScanNode(
        output_type=NqlType(BoolType(), cardinality=cardinality, optional=False), key="keep"
    )
    return lqp.FilterNode(
        output_type=row_type((*cardinality[:-1], axis(Alignment()))),
        input=source,
        predicate=predicate,
    )


class _Nodes(LQPVisitor[None]):
    """Collects every node of a plan."""

    def __init__(self) -> None:
        super().__init__()
        self.nodes: list[lqp.LQPNode] = []

    def visit_node(self, node: lqp.LQPNode, slots: tuple[Slot, ...]) -> None:
        self.nodes.append(node)


def only_node[N](root: lqp.LQPNode, kind: type[N]) -> N:
    """The one node of `kind` in the plan under `root`."""
    collector = _Nodes()
    collector.visit(root)
    [node] = [node for node in collector.nodes if isinstance(node, kind)]
    return node


def test_filter_claims_its_rows_alignment() -> None:
    node = filtered(rows(Alignment()))
    minted = node.output_type.cardinality[-1].alignment
    assert minted.minter is node
    assert minted.minted_as is Minted.ROWS


def test_group_claims_its_groups_and_value_alignments(
    parser: Parser, catalog: SchemaCatalog
) -> None:
    root = Builder(catalog).build(parser.parse("group(results, by: {course_title})"))
    group = only_node(root, lqp.GroupByNode)
    groups = group.output_type.cardinality[-1].alignment
    group_struct = group.output_type.element
    assert isinstance(group_struct, StructType)
    value = group_struct.get_field("value").field_type.cardinality[0].alignment
    assert (groups.minter, groups.minted_as) == (group, Minted.GROUPS)
    assert (value.minter, value.minted_as) == (group, Minted.VALUE)


def test_flatten_claims_its_rows_alignment(parser: Parser, catalog: SchemaCatalog) -> None:
    root = Builder(catalog).build(parser.parse("flatten(degrees.years)"))
    flatten = only_node(root, lqp.FlattenNode)
    minted = flatten.output_type.cardinality[-1].alignment
    assert (minted.minter, minted.minted_as) == (flatten, Minted.ROWS)


def test_an_alignment_is_minted_once() -> None:
    first = filtered(rows(Alignment()))
    minted = first.output_type.cardinality[-1].alignment
    source = rows(Alignment())
    predicate = lqp.ScanNode(
        output_type=NqlType(BoolType(), cardinality=source.output_type.cardinality, optional=False),
        key="keep",
    )
    with pytest.raises(AssertionError, match="already minted"):
        lqp.FilterNode(output_type=row_type((axis(minted),)), input=source, predicate=predicate)
    assert minted.minter is first


def test_a_node_mints_distinct_alignments() -> None:
    node = filtered(rows(Alignment()))
    twice = Alignment()
    with pytest.raises(AssertionError, match="one alignment twice"):
        claim(node, ((twice, Minted.GROUPS), (twice, Minted.VALUE)))
    assert twice.minter is None


def test_a_claim_checks_every_alignment_before_claiming_any() -> None:
    node = filtered(rows(Alignment()))
    fresh = Alignment()
    already_minted = filtered(rows(Alignment())).output_type.cardinality[-1].alignment
    with pytest.raises(AssertionError, match="already minted"):
        claim(node, ((fresh, Minted.GROUPS), (already_minted, Minted.VALUE)))
    assert fresh.minter is None


def test_alignment_fields_are_not_constructor_arguments() -> None:
    assert [f.name for f in fields(Alignment) if f.init] == []


def test_queries_leave_catalog_alignments_unclaimed(
    parser: Parser, catalog: SchemaCatalog, catalog_alignments: CatalogAlignments
) -> None:
    """A catalog serves many queries, so no query's node claims its alignments."""
    lists = [value for name, value in vars(queries).items() if name.isupper()]
    for entry in [entry for query_list in lists for entry in query_list]:
        for source in (entry,) if isinstance(entry, str) else entry:
            Builder(catalog).build(parser.parse(source))
    for alignment_field in fields(catalog_alignments):
        assert getattr(catalog_alignments, alignment_field.name).minter is None
