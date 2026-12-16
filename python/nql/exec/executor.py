from collections.abc import Callable, Hashable
from typing import assert_never, cast

from nql.catalog import SchemaCatalog
from nql.errors import ExecutionError
from nql.functions.kernels import AggregateSignature, SortKey, attempt
from nql.planner import lqp
from nql.types.type import NqlType, cardinality_of, struct_element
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


def _pointwise(
    depth: int,
    apply: Callable[..., Value],
    *operands: Value,
    takes_null_and_error_elements: bool,
) -> Value:
    """`apply` once per element of `operands`, which share their first
    `depth` axes (`_apply_per_row`: an error value or null in place of a list
    gives that error or null). At the elements, unless
    `takes_null_and_error_elements`, an element that is an error value gives
    that error, otherwise a null element gives null, so `apply` sees only
    present values. An `apply` that raises ExecutionError or OverflowError
    gives an error value."""

    def apply_to_elements(*elements: Value) -> Value:
        if not takes_null_and_error_elements:
            if (error := error_among(elements)) is not None:
                return error
            if any(element is None for element in elements):
                return None
        return attempt(lambda: apply(*elements))

    return _apply_per_row(depth, apply_to_elements, *operands)


def _sort(value: Value, keys: Value, sort_key: SortKey, context_depth: int) -> Value:
    """Once per row of the first `context_depth` axes, the list of elements
    on the next axis, reordered stably by their keys; an element that is a
    list moves whole. A key that holds an error value, at any depth, makes
    the list there that error, since the order is unknown; an element that
    is an error value moves like any other."""

    def sort_rows(rows: Value, row_keys: Value) -> Value:
        if (error := error_among([rows, row_keys])) is not None:
            return error
        assert isinstance(rows, list)
        assert isinstance(row_keys, list)
        if (error := first_error(row_keys)) is not None:
            return error
        order = sorted(range(len(rows)), key=lambda index: sort_key(row_keys[index]))
        return [rows[index] for index in order]

    return _apply_per_row(context_depth, sort_rows, value, keys)


def _list_of(*elements: Value) -> Value:
    """A list literal's list in one row: its elements' values there, each
    kept as it is, null and error values included."""
    return list(elements)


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
        assert isinstance(elements, list)
        assert isinstance(keeps, list)
        if (error := error_among(keeps)) is not None:
            return error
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

    return _apply_per_row(context_depth, concatenate, value)


def _aggregate(value: Value, signature: AggregateSignature, context_depth: int) -> Value:
    """Once per row of the aggregate's enclosing context K, the first
    `context_depth` axes, reduces the list there with `signature.apply`: its
    elements are the values on the operand's next axis, lists when the
    operand has more axes. A list that is an error value gives that error;
    so does an element that is one, unless the aggregate takes error
    elements. An `apply` that raises gives an error value."""

    def fold(operand_row: Value) -> Value:
        if isinstance(operand_row, ErrorValue):
            return operand_row
        assert isinstance(operand_row, list)
        if (
            not signature.declared_by.takes_error_elements
            and (error := error_among(operand_row)) is not None
        ):
            return error
        return attempt(lambda: signature.apply(operand_row))

    return _apply_per_row(context_depth, fold, value)


def _coalesce(value: Value, fallback: Value) -> Value:
    """`value ?? fallback`: the fallback, and its error, matter only where
    the value is null; an error value on the left gives that error."""
    return fallback if value is None else value


def _has_value(value: Value) -> Value:
    """Whether `value` is present; an error value gives that error."""
    if isinstance(value, ErrorValue):
        return value
    return value is not None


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
                return _project(input_value, columns, len(cardinality_of(node.output_type)))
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
            case lqp.LiftNode(producer=producer, donor=donor, zip_depth=zip_depth):
                producer_value = self._value(producer)
                donor_value = self._value(donor)
                return _lift(
                    producer_value,
                    donor_value,
                    zip_depth,
                    len(cardinality_of(donor.output_type)) - zip_depth,
                )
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
            case lqp.SortNode(input=input_node, key=key_node, sort_key=sort_key):
                return _sort(
                    self._value(input_node),
                    self._value(key_node),
                    sort_key,
                    len(cardinality_of(key_node.output_type)) - 1,
                )
            case lqp.FunctionNode(signature=signature, arguments=arguments):
                argument_values = [self._value(argument) for argument in arguments]
                return _pointwise(
                    len(cardinality_of(node.output_type)),
                    signature.apply,
                    *argument_values,
                    takes_null_and_error_elements=(
                        signature.declared_by.takes_null_and_error_elements
                    ),
                )
            case lqp.AggregateNode(signature=signature, operand=operand):
                operand_value = self._value(operand)
                return _aggregate(operand_value, signature, node.context_depth)
            case lqp.CastNode(operand=operand, conversion=conversion):
                # Each element converted, at every level of the operand's
                # lists; a conversion takes only present values, so nulls and
                # error values pass through.
                operand_value = self._value(operand)
                return _pointwise(
                    len(cardinality_of(node.output_type)),
                    conversion.apply,
                    operand_value,
                    takes_null_and_error_elements=False,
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
            case lqp.AssertPresentNode(operand=operand, depth=depth):
                return _apply_per_row(depth, _assert_present, self._value(operand))
            case _:
                assert_never(node)
