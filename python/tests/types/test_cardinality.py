"""Cardinalities compare axis by axis; an alignment records how it was
made, and each minted alignment is introduced by exactly one node."""

from dataclasses import fields

import pytest

from nql.catalog import SchemaCatalog
from nql.exec.executor import Executor
from nql.planner import lqp
from nql.planner.lqp.builder import Builder
from nql.planner.lqp.visitor import LQPVisitor, Slot
from nql.planner.parser import Parser
from nql.types import BoolType, FieldDef, IntType, NqlType, StructType
from nql.types.cardinality import (
    Alignment,
    Axis,
    Cardinality,
    CatalogEntry,
    Minted,
    same_cardinality,
)
from nql.values import Value
from tests import queries
from tests.catalog import CatalogAlignments, table_alignment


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
        output_type=row_type((*cardinality[:-1], axis(Alignment(Minted.ROWS)))),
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


def minted_by(node: lqp.LQPNode) -> list[tuple[Alignment, Minted]]:
    """The alignments `node` mints, and what it mints each as."""
    match node:
        case lqp.FilterNode(predicate=predicate):
            # The filtered axis is the predicate's last.
            filtered = len(predicate.output_type.cardinality) - 1
            return [(node.output_type.cardinality[filtered].alignment, Minted.ROWS)]
        case lqp.FlattenNode():
            return [(node.output_type.cardinality[-1].alignment, Minted.ROWS)]
        case lqp.GroupByNode():
            group_struct = node.output_type.element
            assert isinstance(group_struct, StructType)
            value_type = group_struct.get_field("value").field_type
            return [
                (node.output_type.cardinality[-1].alignment, Minted.GROUPS),
                (value_type.cardinality[0].alignment, Minted.VALUE),
            ]
        case lqp.LiftNode(producer=producer, donor=donor, zip_depth=zip_depth) if lqp.regroups(
            donor.output_type.cardinality, zip_depth
        ):
            if len(producer.output_type.cardinality) == zip_depth:
                # The element's nested lists: alignments in the output's
                # element that the producer's element does not have.
                output_element = NqlType(node.output_type.element, optional=False)
                producer_element = NqlType(producer.output_type.element, optional=False)
                kept = set(map(id, alignments_of(producer_element)))
                return [
                    (alignment, Minted.REGROUPED)
                    for alignment in alignments_of(output_element)
                    if id(alignment) not in kept
                ]
            regrouped = len(donor.output_type.cardinality)
            return [(node.output_type.cardinality[regrouped].alignment, Minted.REGROUPED)]
        case _:
            return []


def alignments_of(nql_type: NqlType) -> list[Alignment]:
    """Every alignment in `nql_type`, its struct fields' types included."""
    found = [axis.alignment for axis in nql_type.cardinality]
    if isinstance(nql_type.element, StructType):
        for field_def in nql_type.element.fields:
            found += alignments_of(field_def.field_type)
    return found


def test_minting_nodes_mint_alignments_of_their_kind(
    parser: Parser, catalog: SchemaCatalog
) -> None:
    for source, kind in [
        ('degrees[name = "MSc Communications"]', lqp.FilterNode),
        ("group(results, by: {course_title})", lqp.GroupByNode),
        ("flatten(degrees.years)", lqp.FlattenNode),
    ]:
        node = only_node(Builder(catalog).build(parser.parse(source)), kind)
        for alignment, minted_as in minted_by(node):
            assert alignment.origin is minted_as


def test_a_filter_rejects_a_catalog_alignment_as_its_rows() -> None:
    source = rows(table_alignment())
    predicate = lqp.ScanNode(
        output_type=NqlType(BoolType(), source.output_type.cardinality, optional=False),
        key="keep",
    )
    with pytest.raises(AssertionError, match="not minted as rows"):
        lqp.FilterNode(
            output_type=row_type((axis(table_alignment()),)), input=source, predicate=predicate
        )


def corpus(
    catalog: SchemaCatalog, optional_catalog: SchemaCatalog
) -> list[tuple[str, SchemaCatalog]]:
    """Every query in tests/queries.py that builds, with the catalog it runs
    on: equivalences contribute both sides."""
    lists = [
        queries.VALUE_CONSTRUCTION_QUERIES,
        queries.SCALAR_EXPRESSION_QUERIES,
        queries.FILTER_QUERIES,
        queries.GROUP_BY_QUERIES,
        queries.FLATTEN_QUERIES,
        queries.AGGREGATE_QUERIES,
        queries.ACCESS_AND_PROJECTION_QUERIES,
        queries.SCOPE_QUERIES,
        queries.NESTED_CARDINALITY_QUERIES,
        queries.IT_QUERIES,
        queries.PIPE_QUERIES,
        queries.VALUE_PROJECTION_QUERIES,
        queries.BINDER_QUERIES,
    ]
    equivalences = [
        queries.PIPE_EQUIVALENCES,
        queries.PIPE_RESULT_EQUIVALENCES,
        queries.GROUP_INTO_EQUIVALENCES,
        queries.GROUP_INTO_RESULT_EQUIVALENCES,
        queries.BINDER_EQUIVALENCES,
    ]
    return [
        *((source, catalog) for query_list in lists for source in query_list),
        *((source, catalog) for pairs in equivalences for pair in pairs for source in pair),
        *((source, optional_catalog) for source in queries.OPTIONAL_QUERIES),
    ]


def test_every_minted_alignment_is_introduced_by_exactly_one_node(
    parser: Parser, catalog: SchemaCatalog, optional_catalog: SchemaCatalog
) -> None:
    """Over the query corpus: each minted alignment in a plan is minted by
    one node, as the kind its origin says, and no node mints a catalog
    alignment."""
    for source, query_catalog in corpus(catalog, optional_catalog):
        collector = _Nodes()
        collector.visit(Builder(query_catalog).build(parser.parse(source)))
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


def test_catalog_alignments_name_their_entries(catalog_alignments: CatalogAlignments) -> None:
    paths = {getattr(catalog_alignments, f.name).origin for f in fields(catalog_alignments)}
    assert CatalogEntry("degrees.years") in paths
    assert all(isinstance(path, CatalogEntry) for path in paths)


# The list lengths of a value's cardinality axes: a nested list with one
# entry per row, `None` past the last axis.
type Shape = list[Shape] | None


def _shape(value: Value, depth: int) -> Shape:
    if depth == 0 or value is None:
        # Past the last axis, or a null list: no lengths below.
        return None
    assert isinstance(value, list)
    rows: list[Value] = value
    return [_shape(row, depth - 1) for row in rows]


def test_equal_cardinality_has_equal_shape(
    parser: Parser, catalog: SchemaCatalog, optional_catalog: SchemaCatalog
) -> None:
    """Over the query corpus: nodes at the same cardinality produce values
    with the same list lengths at every axis, under every row."""
    for source, query_catalog in corpus(catalog, optional_catalog):
        root = Builder(query_catalog).build(parser.parse(source))
        # The executor memoizes each node's value, so reading every node
        # after the root evaluates nothing twice.
        executor = Executor(query_catalog)
        executor.execute(root)
        collector = _Nodes()
        collector.visit(root)
        seen: list[tuple[Cardinality, Shape]] = []
        for node in collector.nodes:
            cardinality = node.output_type.cardinality
            shape = _shape(executor.execute(node), len(cardinality))
            for other_cardinality, other_shape in seen:
                if same_cardinality(cardinality, other_cardinality):
                    assert shape == other_shape, source
            seen.append((cardinality, shape))
