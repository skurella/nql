import functools
from collections.abc import Callable, Hashable
from typing import assert_never, cast

from nql.catalog import SchemaCatalog
from nql.errors import ExecutionError
from nql.functions.kernels import Aggregate
from nql.planner import lqp
from nql.types import ElementType, FloatType, NqlType, struct_element
from nql.values import SKIPPED, Value, is_missing, missing_of


def _apply_per_row(depth: int, function: Callable[..., Value], *values: Value) -> Value:
    """Applies `function` once per row of the first `depth` axes that `values`
    share: walks those list levels of all `values` in parallel and calls
    `function` with what each holds at that row, keeping the levels around
    the results. At depth 0 it is `function(*values)`. Where one of the
    `values` has a null list on the way, the result there is null: a row
    that does not exist computes nothing."""
    assert depth >= 0
    if depth == 0:
        return function(*values)
    if is_missing(*values):
        return missing_of(*values)
    assert all(isinstance(value, list) for value in values)
    return [
        _apply_per_row(depth - 1, function, *row_values)
        for row_values in zip(*cast(list[list[Value]], values), strict=True)
    ]


def _field_access(value: Value, name: str, depth: int) -> Value:
    def read_field(struct: Value) -> Value:
        if is_missing(struct):
            return missing_of(struct)
        assert isinstance(struct, dict)
        return struct[name]

    return _apply_per_row(depth, read_field, value)


def _project(input_value: Value, columns: dict[str, Value], depth: int) -> Value:
    """One struct per row of the input's `depth` axes, from the columns'
    values at that row. The input gives the rows even when there are no
    columns (`customers.{}`)."""
    names = list(columns)

    def assemble(_input_row: Value, *field_values: Value) -> Value:
        return dict(zip(names, field_values, strict=True))

    return _apply_per_row(depth, assemble, input_value, *columns.values())


def _lift(value: Value, donor_value: Value, zip_depth: int, broadcast_depth: int) -> Value:
    """Pair `value` with `donor_value` over their first `zip_depth` levels,
    then repeat it over the donor's next `broadcast_depth` levels (see
    lqp.LiftNode). The rest of `value` is kept as the inner value."""

    def broadcast(value_row: Value, donor_row: Value) -> Value:
        # A skipped row stays skipped as a whole: repeated over an empty
        # donor list it would otherwise vanish, and the step's body would
        # compute on the empty list as if the row were present.
        if value_row is SKIPPED:
            return SKIPPED

        def repeat(donor_item: Value) -> Value:
            # A skipped row of the donor stays skipped.
            return SKIPPED if donor_item is SKIPPED else value_row

        return _apply_per_row(broadcast_depth, repeat, donor_row)

    return _apply_per_row(zip_depth, broadcast, value, donor_value)


def _filter(value: Value, predicate: Value, depth: int) -> Value:
    """Keeps the elements of each list on the last axis (past the first
    `depth` axes) whose predicate is true."""

    def keep_matching(elements: Value, keeps: Value) -> Value:
        if is_missing(elements):
            return missing_of(elements)
        assert isinstance(elements, list)
        assert isinstance(keeps, list)
        if SKIPPED in keeps:
            return SKIPPED
        assert all(type(keep) is bool for keep in keeps)
        return [element for element, keep in zip(elements, keeps, strict=True) if keep]

    return _apply_per_row(depth, keep_matching, value, predicate)


def _frozen(value: Value) -> Hashable:
    """A hashable form of a key value, equal exactly when the values are equal:
    structs compare field by field, lists element by element in order."""
    if isinstance(value, dict):
        return tuple((name, _frozen(value[name])) for name in sorted(value))
    if isinstance(value, list):
        return ("list", tuple(_frozen(item) for item in value))
    return value


def _group_by(value: Value, key: Value, dropped: frozenset[str], context_depth: int) -> Value:
    """Groups the rows of `value` by `key`, the key struct of each row (same
    nesting as `value`), once per row of the first `context_depth` axes, in
    the list of rows on the next axis. Groups appear in order of first
    occurrence."""

    def group_rows(rows: Value, row_keys: Value) -> Value:
        if is_missing(rows):
            return missing_of(rows)
        assert isinstance(rows, list)
        assert isinstance(row_keys, list)
        if any(SKIPPED in row_key.values() for row_key in row_keys if isinstance(row_key, dict)):
            return SKIPPED
        groups: dict[Hashable, tuple[dict[str, Value], list[Value]]] = {}
        for row, row_key in zip(rows, row_keys, strict=True):
            assert isinstance(row, dict)
            assert isinstance(row_key, dict)
            value_row = {name: field for name, field in row.items() if name not in dropped}
            groups.setdefault(_frozen(row_key), (row_key, []))[1].append(value_row)
        return [{"key": group_key, "value": members} for group_key, members in groups.values()]

    return _apply_per_row(context_depth, group_rows, value, key)


def _group_dropped_fields(input_type: NqlType, output_type: NqlType) -> frozenset[str]:
    """The element fields a GroupByNode leaves out of `value` rows: those
    its output's `value` type does not list (see lqp.GroupByNode)."""
    input_struct = struct_element(input_type)
    output_struct = struct_element(output_type)
    value_type = output_struct.get_field("value").field_type
    value_struct = struct_element(value_type)
    kept = {field_def.name for field_def in value_struct.fields}
    return frozenset(f.name for f in input_struct.fields if f.name not in kept)


def _concatenate_axes(value: Value, depth: int) -> Value:
    """Concatenates `depth` nested list levels into one row-major list.
    Empty and null nested lists contribute no elements."""
    assert depth >= 1
    if value is SKIPPED:
        return SKIPPED
    assert isinstance(value, list)
    if depth == 1:
        return value
    # A null inner list adds no elements.
    inner = [_concatenate_axes(item, depth - 1) for item in value if item is not None]
    if any(item is SKIPPED for item in inner):
        return SKIPPED
    return [element for item in cast(list[list[Value]], inner) for element in item]


def _flatten(value: Value, context_depth: int, input_depth: int) -> Value:
    """Once per row of the first `context_depth` axes, the remaining
    `input_depth - context_depth` axes of `value` concatenated into one list."""

    def concatenate(nested: Value) -> Value:
        if is_missing(nested):
            return missing_of(nested)
        return _concatenate_axes(nested, input_depth - context_depth)

    return _apply_per_row(context_depth, concatenate, value)


def _aggregate(
    value: Value, function: Aggregate, result_depth: int, result_type: ElementType
) -> Value:
    """Once per row of the aggregate's result cardinality, its first
    `result_depth` axes, reduces the list there with `function`: its
    elements are the values on the operand's next axis, lists when the
    operand has more axes. An int result of a float aggregate, such as the
    `0` that `sum` gives for an empty input, is converted to a float."""

    def fold(operand_row: Value) -> Value:
        if is_missing(operand_row):
            return missing_of(operand_row)
        assert isinstance(operand_row, list)
        if SKIPPED in operand_row:
            return SKIPPED
        result = function.apply(operand_row)
        if isinstance(result_type, FloatType) and type(result) is int:
            return float(result)
        return result

    return _apply_per_row(result_depth, fold, value)


def _skip_null(value: Value) -> Value:
    """A step's input in one row: SKIPPED where it is null (lqp.SkipNullNode)."""
    return SKIPPED if value is None else value


def _restore_null(value: Value, mask: Value) -> Value:
    """A step's result in one row: null where its input, `mask`, is null, and
    skipped where an enclosing step skipped the row (lqp.RestoreNullNode)."""
    if is_missing(mask):
        return missing_of(mask)
    return value


def _to_float(value: Value) -> Value:
    """`value` with its ints converted to floats, in lists too."""
    if isinstance(value, list):
        return [_to_float(item) for item in value]
    if type(value) is int:
        return float(value)
    return value


def _guard(kind: lqp.GuardKind) -> Callable[[Value, Value], Value]:
    """A guarded value in one row: SKIPPED where its condition rules the row
    out (lqp.GuardNode)."""

    def guard(value: Value, condition: Value) -> Value:
        if condition is SKIPPED:
            return SKIPPED
        match kind:
            case lqp.GuardKind.AND:
                ruled_out = condition is False
            case lqp.GuardKind.OR:
                ruled_out = condition is True
            case lqp.GuardKind.COALESCE:
                ruled_out = condition is not None
            case lqp.GuardKind.STEP:
                ruled_out = False
        return SKIPPED if ruled_out else value

    return guard


def _has_value(value: Value) -> Value:
    return SKIPPED if value is SKIPPED else value is not None


def _assert_present(value: Value) -> Value:
    if value is None:
        raise ExecutionError("'!' found null")
    return value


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
            case lqp.LiftNode(producer=producer, donor=donor, zip_depth=zip_depth):
                producer_value = self.execute(producer)
                donor_value = self.execute(donor)
                return _lift(
                    producer_value,
                    donor_value,
                    zip_depth,
                    len(donor.output_type.cardinality) - zip_depth,
                )
            case lqp.FilterNode(input=input_node, predicate=predicate):
                input_value = self.execute(input_node)
                predicate_value = self.execute(predicate)
                return _filter(
                    input_value,
                    predicate_value,
                    len(input_node.output_type.cardinality) - 1,
                )
            case lqp.GroupByNode(input=input_node, key=key_node, output_type=output_type):
                input_value = self.execute(input_node)
                return _group_by(
                    input_value,
                    self.execute(key_node),
                    _group_dropped_fields(input_node.output_type, output_type),
                    len(output_type.cardinality) - 1,
                )
            case lqp.FlattenNode(input=input_node, output_type=output_type):
                return _flatten(
                    self.execute(input_node),
                    len(output_type.cardinality) - 1,
                    len(input_node.output_type.cardinality),
                )
            case lqp.BinaryExprNode(op=operator, left=left, right=right):
                return operator.apply(self.execute(left), self.execute(right))
            case lqp.UnaryExprNode(op=operator, operand=operand):
                return operator.apply(self.execute(operand))
            case lqp.AggregateNode(function=function, operand=operand):
                operand_value = self.execute(operand)
                return _aggregate(
                    operand_value,
                    function,
                    len(node.output_type.cardinality),
                    node.output_type.element,
                )
            case lqp.SkipNullNode(input=input_node, depth=depth):
                return _apply_per_row(depth, _skip_null, self.execute(input_node))
            case lqp.RestoreNullNode(value=value, mask=mask, depth=depth):
                return _apply_per_row(depth, _restore_null, self.execute(value), self.execute(mask))
            case lqp.CoalesceNode(value=value, fallback=fallback, depth=depth, to_float=to_float):

                def coalesce(value_row: Value, fallback_row: Value) -> Value:
                    if value_row is SKIPPED:
                        return SKIPPED
                    chosen = fallback_row if value_row is None else value_row
                    return _to_float(chosen) if to_float else chosen

                return _apply_per_row(depth, coalesce, self.execute(value), self.execute(fallback))
            case lqp.HasValueNode(operand=operand, depth=depth):
                return _apply_per_row(depth, _has_value, self.execute(operand))
            case lqp.AssertPresentNode(operand=operand, depth=depth):
                return _apply_per_row(depth, _assert_present, self.execute(operand))
            case lqp.GuardNode(value=value, condition=condition, depth=depth, kind=kind):
                return _apply_per_row(
                    depth, _guard(kind), self.execute(value), self.execute(condition)
                )
            case _:
                assert_never(node)
