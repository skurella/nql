"""`constant_value`, on plans that hold no cast."""

import pytest

from nql.catalog import SchemaCatalog
from nql.errors import ExecutionError, ReadsDataError, ReadsRowError
from nql.exec.constant import constant_value
from nql.planner import lqp
from nql.planner.lqp.builder import Builder
from nql.planner.parser import Parser
from nql.types.cardinality import Alignment, Axis, Minted
from nql.types.default_catalog import INT
from nql.types.element import BOOL, FieldDef, ListType, StructType
from nql.types.type import NqlType, cardinality_of, wrap
from tests.catalogs import table_alignment

_INT = NqlType(INT, optional=False)


def _literal(value: int) -> lqp.LiteralNode:
    return lqp.LiteralNode(output_type=_INT, value=value)


def _axis() -> Axis:
    return Axis(table_alignment(), optional=False)


def _scan(*axes: Axis) -> lqp.ScanNode:
    """A table that no catalog holds, so executing it would fail."""
    return lqp.ScanNode(output_type=wrap(_INT, axes), key="xs")


def _lift(producer: lqp.LQPNode, donor: lqp.LQPNode, depth: int) -> lqp.LiftNode:
    """`producer`, one value, repeated over `donor`'s first `depth` levels."""
    return lqp.LiftNode(
        output_type=wrap(producer.output_type, cardinality_of(donor.output_type)[:depth]),
        producer=producer,
        donor=donor,
        zip_depth=0,
        depth=depth,
    )


def _list(*items: int) -> lqp.LQPNode:
    """A list literal of `items`; `[0][false]` without any, since a list
    literal holds at least one."""
    literal = lqp.ListLiteralNode(
        output_type=NqlType(ListType(Alignment(Minted.LITERAL), _INT), optional=False),
        elements=tuple(_literal(item) for item in items or (0,)),
        depth=0,
    )
    if items:
        return literal
    predicate = lqp.LiteralNode(output_type=NqlType(BOOL, optional=False), value=False)
    return lqp.FilterNode(
        output_type=NqlType(ListType(Alignment(Minted.ROWS), _INT), optional=False),
        input=literal,
        predicate=_lift(predicate, literal, 1),
    )


def _built(query: str, parser: Parser) -> lqp.LQPNode:
    return Builder(SchemaCatalog()).build(parser.parse(query))


def test_a_literal_is_its_value() -> None:
    assert constant_value(_literal(3), context_inputs=frozenset(), depth=0) == 3


@pytest.mark.parametrize(
    ("rows", "depth"),
    [
        (_scan(_axis()), 1),
        (_scan(_axis(), _axis()), 2),
        (_scan(_axis(), _axis()), 1),
        (_list(), 1),
        (_list(1, 2), 1),
    ],
    ids=["scan", "scan of lists", "scan of lists, outer rows", "empty list", "list"],
)
def test_a_value_lifted_onto_the_context_s_rows(rows: lqp.LQPNode, depth: int) -> None:
    lifted = _lift(_literal(3), rows, depth)
    assert constant_value(lifted, context_inputs=frozenset({rows}), depth=depth) == 3


@pytest.mark.parametrize("items", [(), (1,), (1, 2)])
def test_a_value_lifted_onto_a_constant_list(items: tuple[int, ...]) -> None:
    lifted = _lift(_literal(3), _list(*items), 1)
    assert constant_value(lifted, context_inputs=frozenset(), depth=0) == [3] * len(items)


def test_a_value_lifted_onto_a_field_of_the_row() -> None:
    # The lift takes the field's lengths to be one; reading the field raises.
    structs = StructType(fields=(FieldDef("f", _INT),))
    rows = lqp.ScanNode(output_type=wrap(NqlType(structs, optional=False), (_axis(),)), key="rows")
    field = lqp.FieldAccessNode(
        output_type=wrap(_INT, cardinality_of(rows.output_type)), producer=rows, field_name="f"
    )
    lifted = _lift(_literal(3), field, 1)
    assert constant_value(lifted, context_inputs=frozenset({rows}), depth=1) == 3
    with pytest.raises(ReadsRowError):
        constant_value(field, context_inputs=frozenset({rows}), depth=1)


def test_a_function_over_constants(parser: Parser) -> None:
    node = _built("1 + 2 * 3", parser)
    assert constant_value(node, context_inputs=frozenset(), depth=0) == 7


def test_reading_a_row_is_an_error() -> None:
    rows = _scan(_axis())
    with pytest.raises(ReadsRowError):
        constant_value(rows, context_inputs=frozenset({rows}), depth=1)


def test_reading_a_table_is_an_error() -> None:
    table = _scan(_axis())
    with pytest.raises(ReadsDataError):
        constant_value(table, context_inputs=frozenset(), depth=0)
    # Its length is data too.
    with pytest.raises(ReadsDataError):
        constant_value(_lift(_literal(3), table, 1), context_inputs=frozenset(), depth=0)


def test_an_error_value_is_raised(parser: Parser) -> None:
    node = _built("1 // 0", parser)
    with pytest.raises(ExecutionError, match="division by zero"):
        constant_value(node, context_inputs=frozenset(), depth=0)
