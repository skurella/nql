from collections.abc import Callable, Hashable
from functools import partial
from typing import assert_never, cast

from nql.catalog import SchemaCatalog
from nql.errors import ExecutionError
from nql.functions.kernels import AggregateSignature, attempt
from nql.planner import lqp
from nql.types.catalog import Conversion
from nql.types.syntax import type_syntax
from nql.types.type import NqlType, cardinality_of, strip, struct_element
from nql.values import ErrorValue, Value, error_among, first_error


def _apply_per_row(
    depth: int,
    function: Callable[..., Value],
    *values: Value,
    skip_nulls_and_errors: bool = False,
) -> Value:
    """Applies `function` once per row of the first `depth` axes that `values`
    share: walks those list levels of all `values` in parallel and calls
    `function` with what each holds at that row, keeping the levels around
    the results. At depth 0 it is `function(*values)`. Where one of the
    `values` has an error value instead of a list on the way, the result
    there is that error: its rows are unknown. Otherwise, where one has a
    null list, the result there is null: a row that does not exist computes
    nothing. With `skip_nulls_and_errors` the rows themselves are checked
    the same way, so `function` sees only present values."""
    assert depth >= 0
    if depth == 0:
        if skip_nulls_and_errors:
            if (error := error_among(values)) is not None:
                return error
            if any(value is None for value in values):
                return None
        return function(*values)
    else:
        if (error := error_among(values)) is not None:
            return error
        if any(value is None for value in values):
            return None
        assert all(isinstance(value, list) for value in values)
        return [
            _apply_per_row(
                depth - 1, function, *row_values, skip_nulls_and_errors=skip_nulls_and_errors
            )
            for row_values in zip(*cast(list[list[Value]], values), strict=True)
        ]


def _list_of(*elements: Value) -> Value:
    """A list literal's list in one row: its elements' values there, each
    kept as it is, null and error values included."""
    return list(elements)


def _field_access(value: Value, name: str, depth: int) -> Value:
    def read_field(struct: Value) -> Value:
        assert isinstance(struct, dict), f"field access on {struct!r}"
        return struct[name]

    return _apply_per_row(depth, read_field, value, skip_nulls_and_errors=True)


def _struct(columns: dict[str, Value], depth: int) -> Value:
    """One struct per row of the first `depth` axes, from the columns'
    values at that row."""
    names = list(columns)

    def assemble(*field_values: Value) -> Value:
        return dict(zip(names, field_values, strict=True))

    return _apply_per_row(depth, assemble, *columns.values())


def _project(input_value: Value, value: Value, depth: int) -> Value:
    """The value `value` has in each row of the first `depth` axes of
    `input_value`. Where the input has an error value or a null list on the
    way to a row, so does the result. Where the input's row is null, the
    result is null, whatever `value` holds there; an error value in the
    input's row matters only where `value` reads it."""

    def value_in_row(input_row: Value, row_value: Value) -> Value:
        return None if input_row is None else row_value

    return _apply_per_row(depth, value_in_row, input_value, value)


def _lift(value: Value, donor_value: Value, zip_depth: int, broadcast_depth: int) -> Value:
    """Pair `value` with `donor_value` over their first `zip_depth` levels,
    then repeat it over the donor's next `broadcast_depth` levels (see
    lqp.LiftNode). The rest of `value` is kept as the inner value."""

    def broadcast(value_row: Value, donor_row: Value) -> Value:
        def repeat(_donor_item: Value) -> Value:
            return value_row

        return _apply_per_row(broadcast_depth, repeat, donor_row)

    return _apply_per_row(zip_depth, broadcast, value, donor_value)


def _filter(value: Value, predicate: Value, depth: int) -> Value:
    """Keeps the elements of each list on axis `depth` whose predicate is
    true; an element may itself be a list, when the input has more axes
    than the predicate. An element that is an error value is kept or
    dropped like any other; a predicate that is an error value makes the
    list there that error, since it is unknown which elements to keep."""

    def keep_matching(elements: Value, keeps: Value) -> Value:
        assert isinstance(elements, list)
        assert isinstance(keeps, list)
        if (error := error_among(keeps)) is not None:
            return error
        assert all(type(keep) is bool for keep in keeps)
        return [element for element, keep in zip(elements, keeps, strict=True) if keep]

    return _apply_per_row(depth, keep_matching, value, predicate, skip_nulls_and_errors=True)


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
    occurrence. A key that holds an error value makes the groups there that
    error, since the groups are unknown; a row that is an error value joins
    its key's group as it is."""

    def group_rows(rows: Value, row_keys: Value) -> Value:
        assert isinstance(rows, list)
        assert isinstance(row_keys, list)
        if (error := first_error(row_keys)) is not None:
            return error
        groups: dict[Hashable, tuple[dict[str, Value], list[Value]]] = {}
        for row, row_key in zip(rows, row_keys, strict=True):
            assert isinstance(row_key, dict)
            value_row: Value
            if isinstance(row, ErrorValue):
                value_row = row
            else:
                assert isinstance(row, dict)
                value_row = {name: field for name, field in row.items() if name not in dropped}
            groups.setdefault(_frozen(row_key), (row_key, []))[1].append(value_row)
        return [{"key": group_key, "value": members} for group_key, members in groups.values()]

    return _apply_per_row(context_depth, group_rows, value, key, skip_nulls_and_errors=True)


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
    Empty and null nested lists contribute no elements; a nested list that
    is an error value makes the whole result that error."""
    assert depth >= 1
    if isinstance(value, ErrorValue):
        return value
    assert isinstance(value, list)
    if depth == 1:
        return value
    elements: list[Value] = []
    for item in value:
        if item is None:
            continue
        inner = _concatenate_axes(item, depth - 1)
        if isinstance(inner, ErrorValue):
            return inner
        assert isinstance(inner, list)
        elements.extend(inner)
    return elements


def _flatten(value: Value, context_depth: int, input_depth: int) -> Value:
    """Once per row of the first `context_depth` axes, the remaining
    `input_depth - context_depth` axes of `value` concatenated into one list."""

    def concatenate(nested: Value) -> Value:
        return _concatenate_axes(nested, input_depth - context_depth)

    return _apply_per_row(context_depth, concatenate, value, skip_nulls_and_errors=True)


def _error_down_to(value: Value, depth: int) -> ErrorValue | None:
    """The first error value among the values `depth` levels in and the
    lists on the way to them. One deeper, or in a struct's field, is not
    looked for."""
    if isinstance(value, ErrorValue):
        return value
    if depth == 0:
        return None
    if value is None:
        return None
    assert isinstance(value, list)
    for item in value:
        if (error := _error_down_to(item, depth - 1)) is not None:
            return error
    return None


def _convert_element(conversion: Conversion, element: Value) -> Value:
    """`element` converted, or an error value if it does not convert."""
    return attempt(lambda: conversion.apply(element))


def _cast(
    value: Value,
    conversion: Conversion | None,
    depth: int,
    target_type: NqlType,
    dropped_levels: tuple[int, ...],
    *,
    cast_if: bool,
) -> Value:
    """Once per row of the first `depth` axes, the value there cast to
    `target_type`, the type it has at `depth`, as a whole. The cast reads the
    levels whose `?` it drops, `dropped_levels`, and with a `conversion` the
    elements. An error value at or above the deepest level it reads is the
    result. Otherwise a null at a dropped `?` fails the value, and so does
    an element that does not convert. A failed value is its error value, or
    null under `cast_if`."""
    element_level = len(cardinality_of(target_type))

    # A cast that reads nothing keeps the value.
    read_levels = dropped_levels if conversion is None else (*dropped_levels, element_level)
    if not read_levels:
        return value
    deepest_read_level = max(read_levels)

    # The error value for a null at each level whose `?` the cast drops.
    null_errors: dict[int, ErrorValue] = {}
    for level in dropped_levels:
        level_type = strip(target_type, level)
        null_errors[level] = ErrorValue(
            f"'{type_syntax(level_type)}' is not optional, but found null"
        )

    def cast_whole(whole: Value) -> Value:
        # An error value the cast reads is the result, under `cast_if` too.
        if (error := _error_down_to(whole, deepest_read_level)) is not None:
            return error

        # A null at a dropped `?` becomes an error value.
        result = whole
        for level, null_error in null_errors.items():
            result = _null_as_error(result, level, null_error)

        # So does an element that does not convert.
        if conversion is not None:
            result = _apply_per_row(
                element_level,
                partial(_convert_element, conversion),
                result,
                skip_nulls_and_errors=True,
            )

        # Either fails the whole value.
        if (failure := _error_down_to(result, deepest_read_level)) is not None:
            return None if cast_if else failure
        return result

    return _apply_per_row(depth, cast_whole, value)


def _aggregate(value: Value, signature: AggregateSignature, context_depth: int) -> Value:
    """Once per row of the aggregate's enclosing context K, the first
    `context_depth` axes, reduces the list there with `signature.apply`: its
    elements are the values on the operand's next axis, lists when the
    operand has more axes. A list that is null gives null, and one that is
    an error value gives that error; so does an element that is one, unless
    the aggregate takes error elements. An `apply` that raises gives an error
    value."""

    def fold(operand_row: Value) -> Value:
        assert isinstance(operand_row, list)
        if (
            not signature.declared_by.takes_error_elements
            and (error := error_among(operand_row)) is not None
        ):
            return error
        return attempt(lambda: signature.apply(operand_row))

    return _apply_per_row(context_depth, fold, value, skip_nulls_and_errors=True)


def _coalesce(value: Value, fallback: Value) -> Value:
    """`value ?? fallback`: the fallback, and its error, matter only where
    the value is null; an error value on the left gives that error."""
    return fallback if value is None else value


def _has_value(value: Value) -> Value:
    """Whether `value` is present; an error value gives that error."""
    if isinstance(value, ErrorValue):
        return value
    return value is not None


def _null_as_error(value: Value, depth: int, error: ErrorValue) -> Value:
    """`value` with each null `depth` levels in replaced by `error`."""

    def replace(row: Value) -> Value:
        return error if row is None else row

    return _apply_per_row(depth, replace, value)


class Executor:
    """Memoizes node values per executor, so any LQP node shared between
    multiple parents (a sibling-ref direct edge, or a FieldAccessNode
    shared across uses within a projection) is evaluated once."""

    def __init__(self, catalog: SchemaCatalog) -> None:
        self._catalog = catalog
        self._values: dict[lqp.LQPNode, Value] = {}

    def execute(self, node: lqp.LQPNode) -> Value:
        """The value of `node`; if it holds error values, one of them is
        raised as an ExecutionError (which one is not specified). Error
        values that `node`'s value does not hold are never raised."""
        value = self._value(node)
        if (error := first_error(value)) is not None:
            raise ExecutionError(error.message)
        return value

    def _value(self, node: lqp.LQPNode) -> Value:
        if node not in self._values:
            try:
                self._values[node] = self._eval(node)
            except ExecutionError as error:
                raise AssertionError(
                    f"{type(node).__name__} raised instead of giving an error value"
                ) from error
        return self._values[node]

    def _eval(self, node: lqp.LQPNode) -> Value:
        match node:
            case lqp.LiteralNode(value=value):
                return value
            case lqp.ScanNode(key=key):
                return self._catalog.get_value(key)
            case lqp.StructNode(fields=fields):
                columns = {name: self._value(child) for name, child in fields}
                return _struct(columns, len(cardinality_of(node.output_type)))
            case lqp.ProjectionNode(input=input_node, value=value_node, depth=depth):
                return _project(self._value(input_node), self._value(value_node), depth)
            case lqp.ListLiteralNode(elements=elements, depth=depth):
                return _apply_per_row(
                    depth, _list_of, *(self._value(element) for element in elements)
                )
            case lqp.FieldAccessNode(producer=producer, field_name=field_name):
                return _field_access(
                    self._value(producer),
                    field_name,
                    len(cardinality_of(producer.output_type)),
                )
            case lqp.LiftNode(producer=producer, donor=donor, zip_depth=zip_depth, depth=depth):
                producer_value = self._value(producer)
                donor_value = self._value(donor)
                return _lift(producer_value, donor_value, zip_depth, depth - zip_depth)
            case lqp.FilterNode(input=input_node, predicate=predicate):
                input_value = self._value(input_node)
                predicate_value = self._value(predicate)
                return _filter(
                    input_value,
                    predicate_value,
                    len(cardinality_of(predicate.output_type)) - 1,
                )
            case lqp.GroupByNode(input=input_node, key=key_node, output_type=output_type):
                input_value = self._value(input_node)
                return _group_by(
                    input_value,
                    self._value(key_node),
                    _group_dropped_fields(input_node.output_type, output_type),
                    len(cardinality_of(output_type)) - 1,
                )
            case lqp.FlattenNode(input=input_node, output_type=output_type):
                return _flatten(
                    self._value(input_node),
                    len(cardinality_of(output_type)) - 1,
                    len(cardinality_of(input_node.output_type)),
                )
            case lqp.FunctionNode(signature=signature, arguments=arguments):
                argument_values = [self._value(argument) for argument in arguments]
                return _apply_per_row(
                    len(cardinality_of(node.output_type)),
                    lambda *elements: attempt(lambda: signature.apply(*elements)),
                    *argument_values,
                    skip_nulls_and_errors=not signature.declared_by.takes_null_and_error_elements,
                )
            case lqp.AggregateNode(signature=signature, operand=operand):
                operand_value = self._value(operand)
                return _aggregate(operand_value, signature, node.context_depth)
            case lqp.CastNode(operand=operand, depth=depth, conversion=conversion, cast_if=cast_if):
                return _cast(
                    self._value(operand),
                    conversion,
                    depth,
                    node.target_type,
                    node.dropped_levels,
                    cast_if=cast_if,
                )
            case lqp.CoalesceNode(value=value, fallback=fallback):
                return _apply_per_row(
                    len(cardinality_of(node.output_type)),
                    _coalesce,
                    self._value(value),
                    self._value(fallback),
                )
            case lqp.HasValueNode(operand=operand):
                return _apply_per_row(
                    len(cardinality_of(node.output_type)),
                    _has_value,
                    self._value(operand),
                )
            case _:
                assert_never(node)
