"""Cardinalities compare axis by axis; minting nodes claim the alignments
they mint; alignments compare through a representative that a rewrite may
merge (`union`, `unify`)."""

from dataclasses import fields

import pytest

from nql.catalog import SchemaCatalog
from nql.planner import lqp
from nql.planner.lqp.builder import Builder
from nql.planner.lqp.format import TypeFormatter
from nql.planner.lqp.visitor import LQPVisitor, Slot
from nql.planner.parser import Parser
from nql.types import BoolType, ElementType, FieldDef, IntType, NqlType, StructType, TextType, unify
from nql.types.cardinality import (
    Alignment,
    Axis,
    Cardinality,
    Minted,
    claim,
    same_alignment,
    same_cardinality,
    union,
)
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


def at(element: ElementType, *alignments: Alignment) -> NqlType:
    """`element` at required axes with `alignments`."""
    return NqlType(element, cardinality=tuple(map(axis, alignments)), optional=False)


def minted_alignment() -> Alignment:
    """A fresh alignment, claimed by a filter over a fresh table."""
    return filtered(rows(Alignment())).output_type.cardinality[-1].alignment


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


def test_a_unioned_alignment_is_not_minted_again() -> None:
    kept, absorbed = minted_alignment(), minted_alignment()
    union(kept, absorbed)
    absorbed.minter = None  # as if never claimed; only its parent is left
    with pytest.raises(AssertionError, match="unioned alignment"):
        claim(filtered(rows(Alignment())), ((absorbed, Minted.ROWS),))


def test_alignment_fields_are_not_constructor_arguments() -> None:
    assert [f.name for f in fields(Alignment) if f.init] == []


# --- Representatives ----------------------------------------------------------


def test_union_makes_alignments_the_same() -> None:
    kept, absorbed, other = minted_alignment(), minted_alignment(), minted_alignment()
    assert not same_alignment(kept, absorbed)
    union(kept, absorbed)
    assert same_alignment(kept, absorbed)
    assert absorbed.representative() is kept
    assert not same_alignment(kept, other)


def test_union_chains_and_compresses_paths() -> None:
    first, second, third = minted_alignment(), minted_alignment(), minted_alignment()
    union(second, third)
    union(first, second)
    assert third.representative() is first
    assert third.parent is first


def test_union_with_the_same_representative_does_nothing() -> None:
    kept, absorbed = minted_alignment(), minted_alignment()
    union(kept, absorbed)
    union(absorbed, kept)
    union(kept, kept)
    assert kept.parent is None
    assert absorbed.representative() is kept
    catalog_alignment = Alignment()
    union(catalog_alignment, catalog_alignment)
    assert catalog_alignment.parent is None


def test_a_catalog_alignment_stays_the_representative() -> None:
    catalog_alignment, minted = Alignment(), minted_alignment()
    union(minted, catalog_alignment)
    assert minted.representative() is catalog_alignment
    assert catalog_alignment.parent is None


def test_two_catalog_alignments_are_never_unioned() -> None:
    with pytest.raises(AssertionError, match="two catalog"):
        union(Alignment(), Alignment())


def test_alignments_under_two_catalog_alignments_are_never_unioned() -> None:
    first, second, third = minted_alignment(), minted_alignment(), minted_alignment()
    first_catalog, second_catalog = Alignment(), Alignment()
    union(first_catalog, first)
    union(second_catalog, second)
    union(first, third)
    assert third.representative() is first_catalog
    with pytest.raises(AssertionError, match="two catalog"):
        union(first, second)
    assert first.representative() is first_catalog
    assert second.representative() is second_catalog


def test_unify_unions_cardinalities_and_struct_fields() -> None:
    outer = Alignment()
    kept_axis, absorbed_axis = minted_alignment(), minted_alignment()
    kept_nested, absorbed_nested = minted_alignment(), minted_alignment()

    def group_like(axis_alignment: Alignment, nested: Alignment) -> NqlType:
        return at(
            StructType(
                fields=(
                    FieldDef("name", at(TextType())),
                    FieldDef("value", at(IntType(), nested)),
                )
            ),
            outer,
            axis_alignment,
        )

    kept, absorbed = group_like(kept_axis, kept_nested), group_like(absorbed_axis, absorbed_nested)
    unify(kept, absorbed)
    assert same_alignment(kept_axis, absorbed_axis)
    assert same_alignment(kept_nested, absorbed_nested)
    assert outer.parent is None


def test_unify_follows_unions_made_earlier_in_the_same_call() -> None:
    a, b, c = minted_alignment(), minted_alignment(), minted_alignment()
    unify(at(IntType(), a, b), at(IntType(), b, c))
    assert a.representative() is b.representative() is c.representative() is a
    # A swap toward a catalog alignment made by an earlier pair.
    m1, m2, catalog_alignment = minted_alignment(), minted_alignment(), Alignment()
    unify(at(IntType(), m1, m1), at(IntType(), catalog_alignment, m2))
    assert m2.representative() is catalog_alignment
    assert catalog_alignment.parent is None
    # A pair that would union two catalog alignments through an earlier pair.
    m = minted_alignment()
    with pytest.raises(AssertionError, match="two catalog"):
        unify(at(IntType(), m, m), at(IntType(), Alignment(), Alignment()))
    assert m.parent is None


def test_a_failed_unify_unions_nothing() -> None:
    kept, absorbed = minted_alignment(), minted_alignment()
    with pytest.raises(AssertionError, match="different fields"):
        unify(
            at(StructType(fields=(FieldDef("x", at(IntType())),)), kept),
            at(StructType(fields=(FieldDef("y", at(IntType())),)), absorbed),
        )
    assert not same_alignment(kept, absorbed)
    with pytest.raises(AssertionError, match="two catalog"):
        unify(at(IntType(), kept, Alignment()), at(IntType(), absorbed, Alignment()))
    assert not same_alignment(kept, absorbed)


@pytest.mark.parametrize(
    ("kept", "absorbed", "message"),
    [
        (at(IntType(), Alignment()), at(IntType()), "cardinalities"),
        (at(IntType()), at(TextType()), "different element types"),
        (row_type(()), at(StructType(fields=())), "different fields"),
        (
            at(IntType(), Alignment()),
            NqlType(IntType(), cardinality=(Axis(Alignment(), optional=True),), optional=False),
            "optional and a required axis",
        ),
        (at(IntType()), NqlType(IntType(), optional=True), "optional and a required element"),
    ],
)
def test_unify_needs_types_of_the_same_shape(
    kept: NqlType, absorbed: NqlType, message: str
) -> None:
    with pytest.raises(AssertionError, match=message):
        unify(kept, absorbed)


def test_unioned_alignments_print_one_letter() -> None:
    kept, absorbed = minted_alignment(), minted_alignment()
    assert TypeFormatter().alignment_names((axis(kept), axis(absorbed))) == ["A", "B"]
    union(kept, absorbed)
    assert TypeFormatter().alignment_names((axis(kept), axis(absorbed))) == ["A", "A"]


def test_node_checks_compare_through_representatives() -> None:
    """After a rewrite unions two filters' alignments, a projection whose
    input carries one and whose output carries the other is consistent."""
    first = filtered(rows(Alignment()))
    second = filtered(rows(Alignment()))
    first_alignment = first.output_type.cardinality[-1].alignment
    second_alignment = second.output_type.cardinality[-1].alignment
    assert not same_cardinality((axis(first_alignment),), (axis(second_alignment),))

    def projection() -> lqp.ProjectionNode:
        return lqp.ProjectionNode(
            output_type=row_type((axis(first_alignment),)), fields=(), input=second
        )

    with pytest.raises(AssertionError, match="differs from output"):
        projection()
    union(first_alignment, second_alignment)
    projection()


# --- Catalog alignments outlive a query ---------------------------------------


def test_queries_leave_catalog_alignments_unclaimed(
    parser: Parser, catalog: SchemaCatalog, catalog_alignments: CatalogAlignments
) -> None:
    """A catalog serves many queries, so no query's node claims its alignments."""
    lists = [value for name, value in vars(queries).items() if name.isupper()]
    for entry in [entry for query_list in lists for entry in query_list]:
        for source in (entry,) if isinstance(entry, str) else entry:
            Builder(catalog).build(parser.parse(source))
    for alignment_field in fields(catalog_alignments):
        alignment = getattr(catalog_alignments, alignment_field.name)
        assert alignment.minter is None
        assert alignment.parent is None
