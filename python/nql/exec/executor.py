import functools
from collections.abc import Callable, Hashable, Iterator
from typing import assert_never, cast

from nql.catalog import SchemaCatalog
from nql.errors import ExecutionError
from nql.exec.convert import CastFailure, convert, describe
from nql.functions.kernels import Aggregate
from nql.planner import lqp
from nql.types import NqlType, struct_element
from nql.values import SKIPPED, Value, is_missing, missing_of


def _apply_per_row(depth: int, function: Callable[..., Value], *values: Value) -> Value:
    """Applies `function` once per row of the first `depth` axes that `values`
    share: walks those list levels of all `values` in parallel and calls
    `function` with what each holds at that row, keeping the levels around
    the results. At depth 0 it is `function(*values)`. Where one of the
    `values` has a null list on the way, the result there is null: a row
    that does not exist computes nothing. Where one is skipped, the result
    is skipped."""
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
    """One struct per row of the first `depth` axes, from the columns'
    values at that row. The input gives the rows even when there are no
    columns (`customers.{}`), and may have more axes than `depth`."""
    names = list(columns)

    def assemble(input_row: Value, *field_values: Value) -> Value:
        if input_row is SKIPPED:
            return SKIPPED
        return dict(zip(names, field_values, strict=True))

    return _apply_per_row(depth, assemble, input_value, *columns.values())


def _lift(value: Value, donor_value: Value, zip_depth: int, broadcast_depth: int) -> Value:
    """Pair `value` with `donor_value` over their first `zip_depth` levels,
    then repeat it over the donor's next `broadcast_depth` levels (see
    lqp.LiftNode). The rest of `value` is kept as the inner value."""

    def broadcast(value_row: Value, donor_row: Value) -> Value:
        # A skipped row stays skipped as a whole: repeated over an empty
        # donor list it would otherwise vanish, and the body would compute
        # on the empty list as if the row were present.
        if value_row is SKIPPED:
            return SKIPPED

        def repeat(donor_item: Value) -> Value:
            # A skipped row of the donor stays skipped.
            return SKIPPED if donor_item is SKIPPED else value_row

        return _apply_per_row(broadcast_depth, repeat, donor_row)

    return _apply_per_row(zip_depth, broadcast, value, donor_value)


def _filter(value: Value, predicate: Value, depth: int) -> Value:
    """Keeps the elements of each list on axis `depth` whose predicate is
    true; an element may itself be a list, when the input has more axes
    than the predicate."""

    def keep_matching(elements: Value, keeps: Value) -> Value:
        if elements is SKIPPED or keeps is SKIPPED:
            return SKIPPED
        assert isinstance(elements, list)
        assert isinstance(keeps, list)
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
        if rows is SKIPPED or row_keys is SKIPPED:
            return SKIPPED
        assert isinstance(rows, list)
        assert isinstance(row_keys, list)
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
    Empty and null nested lists contribute no elements; a skipped one skips
    the whole."""
    assert depth >= 1
    if value is SKIPPED:
        return SKIPPED
    assert isinstance(value, list)
    if depth == 1:
        return value
    return [
        element
        for item in value
        if item is not None
        for element in cast(list[Value], _concatenate_axes(item, depth - 1))
    ]


def _flatten(value: Value, context_depth: int, input_depth: int) -> Value:
    """Once per row of the first `context_depth` axes, the remaining
    `input_depth - context_depth` axes of `value` concatenated into one list."""

    def concatenate(nested: Value) -> Value:
        return _concatenate_axes(nested, input_depth - context_depth)

    return _apply_per_row(context_depth, concatenate, value)


def _aggregate(value: Value, function: Aggregate, result_depth: int) -> Value:
    """Once per row of the aggregate's result cardinality, its first
    `result_depth` axes, reduces the list there with `function`: its
    elements are the values on the operand's next axis, lists when the
    operand has more axes."""

    def fold(operand_row: Value) -> Value:
        if operand_row is SKIPPED:
            return SKIPPED
        assert isinstance(operand_row, list)
        return function.apply(operand_row)

    return _apply_per_row(result_depth, fold, value)


def _skip_null(value: Value) -> Value:
    """The input of a projection or filter in one row: SKIPPED where it is
    null (lqp.SkipNullNode)."""
    return SKIPPED if value is None else value


def _restore_null(value: Value, mask: Value) -> Value:
    """The result of a projection or filter in one row: null where its
    input, `mask`, is null, and skipped where an enclosing projection or
    filter skipped the row (lqp.RestoreNullNode)."""
    if is_missing(mask):
        return missing_of(mask)
    return value


def _coalesce(value: Value, fallback: Value, *, to_float: bool) -> Value:
    if value is SKIPPED or fallback is SKIPPED:
        return SKIPPED
    chosen = fallback if value is None else value
    if to_float and type(chosen) is int:
        return float(chosen)
    return chosen


def _has_value(value: Value) -> Value:
    if value is SKIPPED:
        return SKIPPED
    return value is not None


def _assert_present(value: Value) -> Value:
    if value is None:
        raise ExecutionError("'!' found null")
    return value


def _read_dynamic_field(value: Value, name: str) -> Value:
    """Field `name` of a dynamic value: an object's field, null where it has
    none; each element's field, through every array level, for an array;
    null for anything else."""
    match value:
        case dict():
            return value.get(name)
        case list():
            return [_read_dynamic_field(element, name) for element in value]
        case _:
            return None


def _dynamic_field_access(value: Value, name: str, depth: int) -> Value:
    """Field `name` of each dynamic value, one per row of the first `depth`
    axes (`_read_dynamic_field`)."""

    def read_field(row: Value) -> Value:
        if is_missing(row):
            return missing_of(row)
        return _read_dynamic_field(row, name)

    return _apply_per_row(depth, read_field, value)


def _leaves(value: Value) -> list[Value]:
    """The values in `value` that are not arrays, through every array level,
    in order."""
    if isinstance(value, list):
        return [leaf for element in value for leaf in _leaves(element)]
    return [value]


def _replace_leaves(shape: Value, results: Iterator[Value]) -> Value:
    """`shape` with each value that is not an array replaced by the next of
    `results`."""
    if isinstance(shape, list):
        return [_replace_leaves(element, results) for element in shape]
    return next(results)


def _dynamic_elements(value: Value, depth: int, *, leaves: bool) -> Value:
    """Per row of the first `depth` axes, the elements of an array, or the
    value itself as one element; with `leaves`, the values in it that are
    not arrays, through every array level."""

    def elements(row: Value) -> Value:
        if is_missing(row):
            return missing_of(row)
        if leaves:
            return _leaves(row)
        return list(row) if isinstance(row, list) else [row]

    return _apply_per_row(depth, elements, value)


def _dynamic_collect(value: Value, shape: Value, depth: int, *, leaves: bool) -> Value:
    """Per row of the first `depth` axes, the step's results: a list where
    `shape` is an array, otherwise its one element, null if dropped; with
    `leaves`, `shape` with each leaf replaced by its result."""

    def collect(results: Value, shape_row: Value) -> Value:
        if is_missing(results, shape_row):
            return missing_of(results, shape_row)
        assert isinstance(results, list)
        if leaves:
            remaining = iter(results)
            collected = _replace_leaves(shape_row, remaining)
            assert next(remaining, None) is None, "a leaf step gave more results than leaves"
            return collected
        if isinstance(shape_row, list):
            return results
        assert len(results) <= 1
        return results[0] if results else None

    return _apply_per_row(depth, collect, value, shape)


def _dynamic_entries(value: Value, depth: int) -> Value:
    """Per row of the first `depth` axes, an object's fields as `{key,
    value}` structs; null for anything else."""

    def entries(row: Value) -> Value:
        if is_missing(row):
            return missing_of(row)
        if not isinstance(row, dict):
            return None
        return [{"key": key, "value": field} for key, field in row.items()]

    return _apply_per_row(depth, entries, value)


def _cast(value: Value, target: NqlType, cast_if: bool, depth: int) -> Value:
    """Each element, one per row of the first `depth` axes, converted to
    `target`; a cast if gives null where a cast raises."""

    def cast_element(element: Value) -> Value:
        if element is SKIPPED:
            return SKIPPED
        try:
            return convert(element, target)
        except CastFailure as failure:
            if cast_if:
                return None
            raise ExecutionError(f"cannot cast {describe(element)} to {failure.target}") from None

    return _apply_per_row(depth, cast_element, value)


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
                return _project(input_value, columns, len(node.output_type.cardinality))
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
                    len(predicate.output_type.cardinality) - 1,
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
                return _aggregate(operand_value, function, len(node.output_type.cardinality))
            case lqp.SkipNullNode(input=input_node, depth=depth):
                return _apply_per_row(depth, _skip_null, self.execute(input_node))
            case lqp.RestoreNullNode(value=value, mask=mask, depth=depth):
                return _apply_per_row(depth, _restore_null, self.execute(value), self.execute(mask))
            case lqp.CoalesceNode(value=value, fallback=fallback, to_float=to_float):
                return _apply_per_row(
                    len(node.output_type.cardinality),
                    functools.partial(_coalesce, to_float=to_float),
                    self.execute(value),
                    self.execute(fallback),
                )
            case lqp.HasValueNode(operand=operand):
                return _apply_per_row(
                    len(node.output_type.cardinality),
                    _has_value,
                    self.execute(operand),
                )
            case lqp.AssertPresentNode(operand=operand, depth=depth):
                return _apply_per_row(depth, _assert_present, self.execute(operand))
            case lqp.DynamicFieldAccessNode(producer=producer, field_name=field_name):
                return _dynamic_field_access(
                    self.execute(producer), field_name, len(producer.output_type.cardinality)
                )
            case lqp.DynamicElementsNode(input=input_node, leaves=leaves):
                return _dynamic_elements(
                    self.execute(input_node),
                    len(input_node.output_type.cardinality),
                    leaves=leaves,
                )
            case lqp.DynamicCollectNode(value=value, shape=shape, leaves=leaves):
                return _dynamic_collect(
                    self.execute(value),
                    self.execute(shape),
                    len(shape.output_type.cardinality),
                    leaves=leaves,
                )
            case lqp.DynamicEntriesNode(operand=operand):
                return _dynamic_entries(self.execute(operand), len(operand.output_type.cardinality))
            case lqp.CastNode(operand=operand, target=target, cast_if=cast_if):
                return _cast(
                    self.execute(operand), target, cast_if, len(operand.output_type.cardinality)
                )
            case _:
                assert_never(node)
