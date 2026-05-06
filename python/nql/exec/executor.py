import functools
from typing import assert_never, cast

from nql.catalog import SchemaCatalog
from nql.errors import ExecutionError
from nql.exec.values import Scalar, Value
from nql.planner import lqp
from nql.types import (
    BoolType,
    DynType,
    FloatType,
    IntType,
    NqlType,
    StructType,
    TextType,
    TimestampType,
)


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


def _check_cast(value: Value, target: NqlType, depth: int) -> Value:
    """Walks `depth` levels of list (the cast's cardinality) and at each
    leaf asserts the runtime Python value matches `target`.

    A struct leaf recursively checks each field at the field's own
    relative cardinality. Array shapes (`[int]`, `[{...}]`) are encoded
    as additional cardinality axes on `target`, so the outer walk
    naturally descends into them. Used only for dyn → typed casts;
    other casts bypass this entirely."""
    if depth > 0:
        if not isinstance(value, list):
            raise ExecutionError(
                f"cast expected list at cardinality depth {depth}, "
                f"got {type(value).__name__}: {value!r}"
            )
        return [_check_cast(item, target, depth - 1) for item in value]
    match target:
        case IntType():
            # `bool` is an `int` subclass in Python — exclude it explicitly
            # so `true::int` doesn't silently succeed.
            if isinstance(value, bool) or not isinstance(value, int):
                raise ExecutionError(f"expected int, got {type(value).__name__}: {value!r}")
            return value
        case FloatType():
            if isinstance(value, bool) or not isinstance(value, (int, float)):
                raise ExecutionError(f"expected float, got {type(value).__name__}: {value!r}")
            return float(value)
        case TextType():
            if not isinstance(value, str):
                raise ExecutionError(f"expected text, got {type(value).__name__}: {value!r}")
            return value
        case BoolType():
            if not isinstance(value, bool):
                raise ExecutionError(f"expected bool, got {type(value).__name__}: {value!r}")
            return value
        case DynType():
            return value
        case StructType(fields=fields):
            if not isinstance(value, dict):
                raise ExecutionError(f"expected struct, got {type(value).__name__}: {value!r}")
            checked: dict[str, Value] = {}
            for field in fields:
                if field.name not in value:
                    raise ExecutionError(f"missing field {field.name!r} in {value!r}")
                checked[field.name] = _check_cast(
                    value[field.name],
                    field.field_type,
                    len(field.field_type.cardinality),
                )
            return checked
        case TimestampType():
            raise ExecutionError("casts to timestamp not implemented")
        case _ as unreachable:
            assert_never(unreachable)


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


def _group_by(value: Value, keys: tuple[str, ...], depth: int) -> Value:
    assert depth >= 0
    assert isinstance(value, list)
    if depth > 0:
        return [_group_by(value_item, keys, depth - 1) for value_item in value]

    key_name_set = set(keys)
    groups: dict[tuple[Scalar, ...], list[Value]] = {}
    for row in value:
        assert isinstance(row, dict)
        key_values: list[Scalar] = []
        for key in keys:
            key_value = row[key]
            assert not isinstance(key_value, (dict, list))
            key_values.append(key_value)
        residual_row = {
            field_name: field_value
            for field_name, field_value in row.items()
            if field_name not in key_name_set
        }
        groups.setdefault(tuple(key_values), []).append(residual_row)

    grouped_rows: list[Value] = []
    for group_key_values, rows in groups.items():
        group_row: dict[str, Value] = dict(zip(keys, group_key_values, strict=True))
        group_row["value"] = rows
        grouped_rows.append(group_row)
    return grouped_rows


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
            case lqp.CastNode(operand=operand, output_type=output_type):
                operand_value = self.execute(operand)
                # The only cast that does runtime work is dyn → typed.
                # Typed → dyn is a static widen and same-kind casts are
                # no-ops; both pass the value through unchanged.
                if isinstance(output_type, DynType) or not isinstance(operand.output_type, DynType):
                    return operand_value
                return _check_cast(operand_value, output_type, len(output_type.cardinality))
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
            case lqp.GroupByNode(input=input_node, keys=keys):
                input_value = self.execute(input_node)
                return _group_by(
                    input_value,
                    keys,
                    len(input_node.output_type.cardinality) - 1,
                )
            case lqp.BinaryExprNode(op=operator, left=left, right=right):
                return operator.apply(self.execute(left), self.execute(right))
            case lqp.UnaryExprNode(op=operator, operand=operand):
                return operator.apply(self.execute(operand))
            case _:
                assert_never(node)
