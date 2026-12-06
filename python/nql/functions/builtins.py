"""The built-in functions and operators."""

from collections.abc import Callable
from functools import partial

from nql.errors import ExecutionError
from nql.functions.declarations import (
    AggregateFunction,
    FlattenFunction,
    GroupFunction,
    HasValueFunction,
    ListFunction,
)
from nql.functions.kernels import BinaryOp, UnaryOp, per_element
from nql.types import default_catalog
from nql.types.alignments import with_fresh_first_list
from nql.types.cardinality import Minted
from nql.types.element import BOOL, ElementType
from nql.types.type import NqlType
from nql.values import Value, error_among


def _numeric(left_element_type: ElementType, right_element_type: ElementType) -> ElementType | None:
    if left_element_type == default_catalog.INT and right_element_type == default_catalog.INT:
        return default_catalog.INT
    if left_element_type in (default_catalog.INT, default_catalog.FLOAT) and right_element_type in (
        default_catalog.INT,
        default_catalog.FLOAT,
    ):
        return default_catalog.FLOAT
    return None


def _float_division(
    left_element_type: ElementType, right_element_type: ElementType
) -> ElementType | None:
    if left_element_type in (default_catalog.INT, default_catalog.FLOAT) and right_element_type in (
        default_catalog.INT,
        default_catalog.FLOAT,
    ):
        return default_catalog.FLOAT
    return None


def _ints(left_element_type: ElementType, right_element_type: ElementType) -> ElementType | None:
    if left_element_type == default_catalog.INT and right_element_type == default_catalog.INT:
        return default_catalog.INT
    return None


def _numeric_comparison(
    left_element_type: ElementType, right_element_type: ElementType
) -> ElementType | None:
    if left_element_type in (default_catalog.INT, default_catalog.FLOAT) and right_element_type in (
        default_catalog.INT,
        default_catalog.FLOAT,
    ):
        return BOOL
    return None


def _equality(
    left_element_type: ElementType, right_element_type: ElementType
) -> ElementType | None:
    if (
        left_element_type
        in (default_catalog.INT, default_catalog.FLOAT, default_catalog.TEXT, BOOL)
        and right_element_type == left_element_type
    ):
        return BOOL
    if left_element_type in (default_catalog.INT, default_catalog.FLOAT) and right_element_type in (
        default_catalog.INT,
        default_catalog.FLOAT,
    ):
        return BOOL
    return None


def _bool(left_element_type: ElementType, right_element_type: ElementType) -> ElementType | None:
    if left_element_type == BOOL and right_element_type == BOOL:
        return BOOL
    return None


def _apply_div(a: Value, b: Value) -> Value:
    if b == 0:
        raise ExecutionError("division by zero")
    return a / b  # type: ignore[operator]


def _apply_floordiv(a: Value, b: Value) -> Value:
    if b == 0:
        raise ExecutionError("division by zero")
    return a // b  # type: ignore[operator]


def _apply_mod(a: Value, b: Value) -> Value:
    if b == 0:
        raise ExecutionError("modulo by zero")
    return a % b  # type: ignore[operator]


def _neg(element_type: ElementType) -> ElementType | None:
    return element_type if element_type in (default_catalog.INT, default_catalog.FLOAT) else None


def _not(element_type: ElementType) -> ElementType | None:
    return element_type if element_type == BOOL else None


def _logical(deciding: bool) -> Callable[[Value, Value], Value]:
    """`and` (`deciding` false) or `or` (`deciding` true), pointwise, in
    SQL's three-valued logic: a side equal to `deciding` gives it whatever
    the other side is, even an error value; otherwise an error value on
    either side gives that error, and a null side gives null
    (docs/types.md). A list that is an error value or null as a whole gives
    that, since its elements are unknown."""

    def wrapped(a: Value, b: Value) -> Value:
        if isinstance(a, list) and isinstance(b, list):
            return [wrapped(x, y) for x, y in zip(a, b, strict=True)]
        if a is deciding or b is deciding:
            return deciding
        if (error := error_among((a, b))) is not None:
            return error
        if a is None or b is None:
            return None
        assert type(a) is bool and type(b) is bool
        return not deciding

    return wrapped


BINARY_OPS: dict[str, BinaryOp] = {
    "+": BinaryOp("+", _numeric, per_element(lambda a, b: a + b)),  # type: ignore[operator]
    "-": BinaryOp("-", _numeric, per_element(lambda a, b: a - b)),  # type: ignore[operator]
    "*": BinaryOp("*", _numeric, per_element(lambda a, b: a * b)),  # type: ignore[operator]
    "/": BinaryOp("/", _float_division, per_element(_apply_div)),
    "//": BinaryOp("//", _ints, per_element(_apply_floordiv)),
    # Floored, like `//`, so `a = (a // b) * b + a % b` holds for ints.
    "%": BinaryOp("%", _numeric, per_element(_apply_mod)),
    "=": BinaryOp("=", _equality, per_element(lambda a, b: a == b)),
    "!=": BinaryOp("!=", _equality, per_element(lambda a, b: a != b)),
    "<": BinaryOp("<", _numeric_comparison, per_element(lambda a, b: a < b)),  # type: ignore[operator]
    "<=": BinaryOp("<=", _numeric_comparison, per_element(lambda a, b: a <= b)),  # type: ignore[operator]
    ">": BinaryOp(">", _numeric_comparison, per_element(lambda a, b: a > b)),  # type: ignore[operator]
    ">=": BinaryOp(">=", _numeric_comparison, per_element(lambda a, b: a >= b)),  # type: ignore[operator]
    "and": BinaryOp("and", _bool, _logical(deciding=False)),
    "or": BinaryOp("or", _bool, _logical(deciding=True)),
}

UNARY_OPS: dict[str, UnaryOp] = {
    "-": UnaryOp("-", _neg, per_element(lambda a: -a)),  # type: ignore[operator]
    "not": UnaryOp("not", _not, per_element(lambda a: not a)),
}


def _count_type(_element: NqlType) -> NqlType:
    """`count` counts any elements, lists and null ones included."""
    return NqlType(default_catalog.INT, optional=False)


def _scalar_aggregate_type(
    name: str,
    element: NqlType,
    *,
    resolve: Callable[[ElementType], ElementType | None],
    optional_result: bool,
) -> NqlType | str:
    """The result type of an aggregate that takes a list of scalar elements
    that are not optional: `resolve` types one element, and the result may be null
    when `optional_result` says so (`min` of an empty list)."""
    result_element = resolve(element.element)
    if result_element is None:
        return f"aggregate '{name}' not supported for this type"
    if element.cardinality:
        return (
            f"aggregate '{name}' takes a list of scalar elements, but each element here"
            f" is a list; flatten first: {name}(flatten(...))"
        )
    if element.optional:
        return f"aggregate '{name}' takes a list of elements that are not optional"
    return NqlType(result_element, optional=optional_result)


def _numeric_element(element_type: ElementType) -> ElementType | None:
    match element_type:
        case default_catalog.INT | default_catalog.FLOAT:
            return element_type
        case _:
            return None


def _float_element(element_type: ElementType) -> ElementType | None:
    match element_type:
        case default_catalog.INT | default_catalog.FLOAT:
            return default_catalog.FLOAT
        case _:
            return None


def _bool_element(element_type: ElementType) -> ElementType | None:
    return BOOL if element_type == BOOL else None


def _apply_count(values: list[Value]) -> Value:
    return len(values)


def _single_type(element: NqlType) -> NqlType:
    """`single` gives its one element, whatever it is, a list included. The
    element's lists keep their rows but no longer belong to the row of the
    list they came from, so the first list on each path into it gets a
    fresh alignment, minted as picked (docs/alignment-identity.md)."""
    return with_fresh_first_list(element, Minted.PICKED, {})


def _apply_single(values: list[Value]) -> Value:
    """The one element, whatever it is, an error value included."""
    if len(values) != 1:
        raise ExecutionError(f"single needs exactly one element, got {len(values)} elements")
    return values[0]


def _apply_sum(values: list[Value]) -> Value:
    total: int | float = 0
    for v in values:
        assert isinstance(v, (int, float)) and not isinstance(v, bool)
        total += v
    return total


def _apply_min(values: list[Value]) -> Value:
    if not values:
        return None
    for v in values:
        assert isinstance(v, (int, float)) and not isinstance(v, bool)
    return min(values)  # type: ignore[type-var]


def _apply_max(values: list[Value]) -> Value:
    if not values:
        return None
    for v in values:
        assert isinstance(v, (int, float)) and not isinstance(v, bool)
    return max(values)  # type: ignore[type-var]


def _apply_avg(values: list[Value]) -> Value:
    if not values:
        return None
    total: float = 0.0
    for v in values:
        assert isinstance(v, (int, float)) and not isinstance(v, bool)
        total += v
    return total / len(values)


def _fold_logical(values: list[Value], deciding: bool) -> Value:
    """`any` (`deciding` true) or `all` (`deciding` false): the elements
    joined by `or` or `and`, so an element equal to `deciding` decides even
    where another element is an error value."""
    if any(v is deciding for v in values):
        return deciding
    if (error := error_among(values)) is not None:
        return error
    assert all(isinstance(v, bool) for v in values)
    return not deciding


def _apply_any(values: list[Value]) -> Value:
    return _fold_logical(values, deciding=True)


def _apply_all(values: list[Value]) -> Value:
    return _fold_logical(values, deciding=False)


LIST_FUNCTIONS: dict[str, ListFunction] = {
    "count": AggregateFunction("count", _count_type, _apply_count, takes_error_elements=True),
    "single": AggregateFunction("single", _single_type, _apply_single, takes_error_elements=True),
    "sum": AggregateFunction(
        "sum",
        partial(_scalar_aggregate_type, "sum", resolve=_numeric_element, optional_result=False),
        _apply_sum,
        takes_error_elements=False,
    ),
    "min": AggregateFunction(
        "min",
        partial(_scalar_aggregate_type, "min", resolve=_numeric_element, optional_result=True),
        _apply_min,
        takes_error_elements=False,
    ),
    "max": AggregateFunction(
        "max",
        partial(_scalar_aggregate_type, "max", resolve=_numeric_element, optional_result=True),
        _apply_max,
        takes_error_elements=False,
    ),
    "avg": AggregateFunction(
        "avg",
        partial(_scalar_aggregate_type, "avg", resolve=_float_element, optional_result=True),
        _apply_avg,
        takes_error_elements=False,
    ),
    "any": AggregateFunction(
        "any",
        partial(_scalar_aggregate_type, "any", resolve=_bool_element, optional_result=False),
        _apply_any,
        takes_error_elements=True,
    ),
    "all": AggregateFunction(
        "all",
        partial(_scalar_aggregate_type, "all", resolve=_bool_element, optional_result=False),
        _apply_all,
        takes_error_elements=True,
    ),
    "group": GroupFunction("group"),
    "flatten": FlattenFunction("flatten"),
    "has_value": HasValueFunction("has_value"),
}
