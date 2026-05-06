import functools
from typing import assert_never, cast

from nql.catalog import SchemaCatalog
from nql.exec.values import Value
from nql.planner import lqp


def _field_access(value: Value, name: str, depth: int) -> Value:
    if depth > 0:
        assert isinstance(value, list)
        return [_field_access(value_item, name, depth - 1) for value_item in value]
    assert isinstance(value, dict)
    return value[name]


def _project(input_value: Value, columns: dict[str, Value], depth: int) -> Value:
    if depth > 0:
        assert isinstance(input_value, list)
        assert all(isinstance(column, list) for column in columns.values())
        return [
            _project(
                value_item,
                {name: cast(list[Value], column)[value_index] for name, column in columns.items()},
                depth - 1,
            )
            for value_index, value_item in enumerate(input_value)
        ]
    return columns


def _lift(
    value: Value,
    value_cardinality: tuple[object, ...],
    donor_value: Value,
    donor_cardinality: tuple[object, ...],
) -> Value:
    """Lift `value` to match `donor_value`'s shape by adding any
    dimensions present in donor_cardinality but missing from value_cardinality.

    At each donor level, zip with value when the outer alignments match,
    otherwise broadcast (consume only donor). When the donor is
    exhausted, return whatever's left of value as the inner shape."""
    if not donor_cardinality:
        return value
    if value_cardinality and value_cardinality[0] is donor_cardinality[0]:
        # Outer alignments match — zip and consume both.
        assert isinstance(value, list)
        assert isinstance(donor_value, list)
        return [
            _lift(value_item, value_cardinality[1:], donor_item, donor_cardinality[1:])
            for value_item, donor_item in zip(value, donor_value, strict=True)
        ]
    # Donor has an outer dimension value lacks — broadcast over donor only.
    # If `donor_cardinality[0]` already appears later in `value_cardinality`, the LQP is
    # asking for axis reordering that the type system disallows; fail loudly.
    assert donor_cardinality[0] not in value_cardinality, (
        f"alignment {donor_cardinality[0]} appears in both value and donor "
        "outside the shared prefix"
    )
    assert isinstance(donor_value, list)
    return [
        _lift(value, value_cardinality, donor_item, donor_cardinality[1:])
        for donor_item in donor_value
    ]


def _filter(value: Value, predicate: Value, depth: int) -> Value:
    assert depth >= 0
    assert isinstance(value, list)
    assert isinstance(predicate, list)
    if depth == 0:
        assert all(type(keep) is bool for keep in predicate)
        return [value_item for value_item, keep in zip(value, predicate, strict=True) if keep]
    return [
        _filter(value_item, predicate_item, depth - 1)
        for value_item, predicate_item in zip(value, predicate, strict=True)
    ]


class Executor:
    """Memoizes node values, so any LQP node shared between multiple
    parents (a sibling-ref direct edge, or a FieldAccessNode shared
    across uses within a projection) is evaluated once."""

    def __init__(self, catalog: SchemaCatalog) -> None:
        self._catalog = catalog

    @functools.cache  # noqa: B019  -- Executor is query-scoped; leak is bounded.
    def execute(self, node: lqp.LQPNode) -> Value:
        return self._eval(node)

    def _eval(self, node: lqp.LQPNode) -> Value:
        match node:
            case lqp.LiteralNode(value=value):
                return value
            case lqp.ScanNode(key=key):
                return self._catalog.get_value(key)
            case lqp.ProjectionNode(fields=fields, input=input_node):
                if input_node is None:
                    return {name: self.execute(child) for name, child in fields}
                input_value = self.execute(input_node)
                columns = {name: self.execute(child) for name, child in fields}
                return _project(input_value, columns, len(input_node.output_type.cardinality))
            case lqp.FieldAccessNode(producer=producer, field_name=field_name):
                return _field_access(
                    self.execute(producer),
                    field_name,
                    len(producer.output_type.cardinality),
                )
            case lqp.LiftNode(producer=producer, donor=donor):
                producer_value = self.execute(producer)
                donor_value = self.execute(donor)
                return _lift(
                    producer_value,
                    producer.output_type.cardinality,
                    donor_value,
                    donor.output_type.cardinality,
                )
            case lqp.FilterNode(input=input_node, predicate=predicate):
                input_value = self.execute(input_node)
                predicate_value = self.execute(predicate)
                return _filter(
                    input_value,
                    predicate_value,
                    len(input_node.output_type.cardinality) - 1,
                )
            case lqp.BinaryExprNode(op=operator, left=left, right=right):
                return operator.apply(self.execute(left), self.execute(right))
            case lqp.UnaryExprNode(op=operator, operand=operand):
                return operator.apply(self.execute(operand))
            case _:
                assert_never(node)
