import functools
from collections.abc import Callable, Hashable
from typing import assert_never, cast

from nql.catalog import SchemaCatalog
from nql.errors import ExecutionError
from nql.functions.kernels import Aggregate, attempt
from nql.planner import lqp
from nql.types import NqlType, is_optional_from, struct_element
from nql.values import ErrorValue, Value, error_among, first_error


def _apply_per_row(depth: int, function: Callable[..., Value], *values: Value) -> Value:
    """Applies `function` once per row of the first `depth` axes that `values`
    share: walks those list levels of all `values` in parallel and calls
    `function` with what each holds at that row, keeping the levels around
    the results. At depth 0 it is `function(*values)`. Where one of the
    `values` has an error value instead of a list on the way, the result
    there is that error: its rows are unknown. Otherwise, where one has a
    null list, the result there is null: a row that does not exist computes
    nothing."""
    assert depth >= 0
    if depth == 0:
        return function(*values)
    if (error := error_among(values)) is not None:
        return error
    if any(value is None for value in values):
        return None
    assert all(isinstance(value, list) for value in values)
    return [
        _apply_per_row(depth - 1, function, *row_values)
        for row_values in zip(*cast(list[list[Value]], values), strict=True)
    ]


def _field_access(value: Value, name: str, depth: int) -> Value:
    def read_field(struct: Value) -> Value:
        match struct:
            case None:
                return None
            case ErrorValue():
                return struct
            case dict():
                return struct[name]
            case _:
                raise AssertionError(f"field access on {struct!r}")

    return _apply_per_row(depth, read_field, value)


def _project(input_value: Value, columns: dict[str, Value], depth: int) -> Value:
    """One struct per row of the first `depth` axes, from the columns'
    values at that row. The input gives the rows even when there are no
    columns (`customers.{}`), and may have more axes than `depth`."""
    names = list(columns)

    def assemble(_input_row: Value, *field_values: Value) -> Value:
        return dict(zip(names, field_values, strict=True))

    return _apply_per_row(depth, assemble, input_value, *columns.values())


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
        if (error := error_among([elements, keeps])) is not None:
            return error
        if elements is None:
            # A null list, in a row a step on an optional value skips.
            return None
        assert isinstance(elements, list)
        assert isinstance(keeps, list)
        if (error := error_among(keeps)) is not None:
            return error
        if any(keep is None for keep in keeps):
            # A predicate over a null lifted in, in a row a step on an
            # optional value skips.
            return None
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
    occurrence. A key that holds an error value makes the groups there that
    error, since the groups are unknown; a row that is an error value joins
    its key's group as it is."""

    def group_rows(rows: Value, row_keys: Value) -> Value:
        if (error := error_among([rows, row_keys])) is not None:
            return error
        if rows is None:
            # A null list, in a row a step on an optional value skips.
            return None
        assert isinstance(rows, list)
        assert isinstance(row_keys, list)
        if (error := first_error(row_keys)) is not None:
            return error
        groups: dict[Hashable, tuple[dict[str, Value], list[Value]]] = {}
        for row, row_key in zip(rows, row_keys, strict=True):
            assert isinstance(row_key, dict)
            value_row: Value
            match row:
                case ErrorValue():
                    value_row = row
                case None:
                    # A null in a row a step on an optional value skips.
                    value_row = row
                case dict():
                    value_row = {name: field for name, field in row.items() if name not in dropped}
                case _:
                    raise AssertionError(f"a group row {row!r}")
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
    Empty and null nested lists contribute no elements; a nested list that
    is an error value makes the whole result that error."""
    assert depth >= 1
    match value:
        case ErrorValue():
            return value
        case None:
            # A null list, in a row a step on an optional value skips.
            return value
        case list():
            pass
        case _:
            raise AssertionError(f"flatten of {value!r}")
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

    return _apply_per_row(context_depth, concatenate, value)


def _aggregate(
    value: Value, function: Aggregate, result_depth: int, *, optional_elements: bool
) -> Value:
    """Once per row of the aggregate's result cardinality, its first
    `result_depth` axes, reduces the list there with `function`: its
    elements are the values on the operand's next axis, lists when the
    operand has more axes. A list that is an error value gives that error;
    so does an element that is one, unless the function takes error
    elements. A function that raises gives an error value.
    `optional_elements` says whether the operand's type lets its elements
    be null."""

    def fold(operand_row: Value) -> Value:
        match operand_row:
            case ErrorValue():
                return operand_row
            case None:
                # A null list, in a row a step on an optional value skips.
                return operand_row
            case list():
                pass
            case _:
                raise AssertionError(f"an aggregate of {operand_row!r}")
        if not function.takes_error_elements and (error := error_among(operand_row)) is not None:
            return error
        # A null element where the type says present was lifted in, in a
        # row a step on an optional value skips.
        skipped_row = not optional_elements and any(item is None for item in operand_row)
        if skipped_row:
            return None
        return attempt(lambda: function.apply(operand_row))

    return _apply_per_row(result_depth, fold, value)


def _coalesce(value: Value, fallback: Value, *, to_float: bool) -> Value:
    """`value ?? fallback`: the fallback, and its error, matter only where
    the value is null; an error value on the left gives that error."""
    chosen = fallback if value is None else value
    if to_float and type(chosen) is int:
        return attempt(lambda: float(chosen))
    return chosen


def _has_value(value: Value) -> Value:
    """Whether `value` is present; an error value gives that error."""
    if isinstance(value, ErrorValue):
        return value
    return value is not None


def _restore_null(value: Value, mask: Value, depth: int) -> Value:
    """`value` made null in each row of its first `depth` axes where `mask`
    is null (lqp.RestoreNullNode): what `value` holds there, error values
    included, is dropped. An error value in `mask` gives that error."""
    match mask:
        case None | ErrorValue():
            return mask
        case _:
            pass
    if depth == 0:
        return value
    if isinstance(value, ErrorValue):
        return value
    assert isinstance(mask, list)
    assert isinstance(value, list)
    return [
        _restore_null(value_row, mask_row, depth - 1)
        for value_row, mask_row in zip(value, mask, strict=True)
    ]


def _assert_present(value: Value) -> Value:
    if value is None:
        return ErrorValue("'!' found null")
    return value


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
            case lqp.ProjectionNode(fields=fields, input=input_node):
                if input_node is None:
                    return {name: self._value(child) for name, child in fields}
                input_value = self._value(input_node)
                columns = {name: self._value(child) for name, child in fields}
                return _project(input_value, columns, len(node.output_type.cardinality))
            case lqp.FieldAccessNode(producer=producer, field_name=field_name):
                return _field_access(
                    self._value(producer),
                    field_name,
                    len(producer.output_type.cardinality),
                )
            case lqp.LiftNode(producer=producer, donor=donor, zip_depth=zip_depth):
                producer_value = self._value(producer)
                donor_value = self._value(donor)
                return _lift(
                    producer_value,
                    donor_value,
                    zip_depth,
                    len(donor.output_type.cardinality) - zip_depth,
                )
            case lqp.FilterNode(input=input_node, predicate=predicate):
                input_value = self._value(input_node)
                predicate_value = self._value(predicate)
                return _filter(
                    input_value,
                    predicate_value,
                    len(predicate.output_type.cardinality) - 1,
                )
            case lqp.GroupByNode(input=input_node, key=key_node, output_type=output_type):
                input_value = self._value(input_node)
                return _group_by(
                    input_value,
                    self._value(key_node),
                    _group_dropped_fields(input_node.output_type, output_type),
                    len(output_type.cardinality) - 1,
                )
            case lqp.FlattenNode(input=input_node, output_type=output_type):
                return _flatten(
                    self._value(input_node),
                    len(output_type.cardinality) - 1,
                    len(input_node.output_type.cardinality),
                )
            case lqp.BinaryExprNode(op=operator, left=left, right=right):
                return operator.apply(self._value(left), self._value(right))
            case lqp.UnaryExprNode(op=operator, operand=operand):
                return operator.apply(self._value(operand))
            case lqp.AggregateNode(function=function, operand=operand):
                operand_value = self._value(operand)
                result_depth = len(node.output_type.cardinality)
                optional_elements = is_optional_from(operand.output_type, result_depth + 1)
                return _aggregate(
                    operand_value, function, result_depth, optional_elements=optional_elements
                )
            case lqp.AssumePresentNode(input=input_node):
                # Only the type changes: a null value stays null, and the
                # RestoreNullNode over the body makes its rows null again.
                return self._value(input_node)
            case lqp.RestoreNullNode(value=value, mask=mask, depth=depth):
                return _restore_null(self._value(value), self._value(mask), depth)
            case lqp.CoalesceNode(value=value, fallback=fallback, to_float=to_float):
                return _apply_per_row(
                    len(node.output_type.cardinality),
                    functools.partial(_coalesce, to_float=to_float),
                    self._value(value),
                    self._value(fallback),
                )
            case lqp.HasValueNode(operand=operand):
                return _apply_per_row(
                    len(node.output_type.cardinality),
                    _has_value,
                    self._value(operand),
                )
            case lqp.AssertPresentNode(operand=operand, depth=depth):
                return _apply_per_row(depth, _assert_present, self._value(operand))
            case _:
                assert_never(node)
