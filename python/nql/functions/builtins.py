"""The built-in functions and operators."""

from collections.abc import Callable

from nql.errors import ExecutionError
from nql.functions.declarations import (
    AggregateFunction,
    FlattenFunction,
    GroupFunction,
    HasValueFunction,
    ListFunction,
)
from nql.functions.kernels import BinaryOp, UnaryOp, per_element
from nql.types import BoolType, ElementType, FloatType, IntType, NqlType, TextType
from nql.values import Value, error_among


def _numeric(left_element_type: ElementType, right_element_type: ElementType) -> ElementType | None:
    if isinstance(left_element_type, IntType) and isinstance(right_element_type, IntType):
        return IntType()
    if isinstance(left_element_type, (IntType, FloatType)) and isinstance(
        right_element_type, (IntType, FloatType)
    ):
        return FloatType()
    return None


def _float_division(
    left_element_type: ElementType, right_element_type: ElementType
) -> ElementType | None:
    if isinstance(left_element_type, (IntType, FloatType)) and isinstance(
        right_element_type, (IntType, FloatType)
    ):
        return FloatType()
    return None


def _ints(left_element_type: ElementType, right_element_type: ElementType) -> ElementType | None:
    if isinstance(left_element_type, IntType) and isinstance(right_element_type, IntType):
        return IntType()
    return None


def _numeric_comparison(
    left_element_type: ElementType, right_element_type: ElementType
) -> ElementType | None:
    if isinstance(left_element_type, (IntType, FloatType)) and isinstance(
        right_element_type, (IntType, FloatType)
    ):
        return BoolType()
    return None


def _equality(
    left_element_type: ElementType, right_element_type: ElementType
) -> ElementType | None:
    scalar_types = (IntType, FloatType, TextType, BoolType)
    if isinstance(left_element_type, scalar_types) and isinstance(
        right_element_type, type(left_element_type)
    ):
        return BoolType()
    if isinstance(left_element_type, (IntType, FloatType)) and isinstance(
        right_element_type, (IntType, FloatType)
    ):
        return BoolType()
    return None


def _bool(left_element_type: ElementType, right_element_type: ElementType) -> ElementType | None:
    if isinstance(left_element_type, BoolType) and isinstance(right_element_type, BoolType):
        return BoolType()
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
    return element_type if isinstance(element_type, (IntType, FloatType)) else None


def _not(element_type: ElementType) -> ElementType | None:
    return element_type if isinstance(element_type, BoolType) else None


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
    return NqlType(IntType(), optional=False)


def _scalar_aggregate_type(
    name: str,
    element: NqlType,
    resolve: Callable[[ElementType], ElementType | None],
    *,
    optional_result: bool,
) -> NqlType | str:
    """The result type of an aggregate that takes scalar elements that are
    not optional: `resolve` types one element, and the result may be null
    when `optional_result` says so (`min` of an empty list)."""
    result_element = resolve(element.element)
    if result_element is None:
        return f"aggregate '{name}' not supported for this type"
    if element.cardinality:
        return (
            f"aggregate '{name}' takes scalar elements, but each element here"
            f" is a list; flatten first: {name}(flatten(...))"
        )
    if element.optional:
        return f"aggregate '{name}' takes elements that are not optional"
    return NqlType(result_element, optional=optional_result)


def _numeric_element(element_type: ElementType) -> ElementType | None:
    match element_type:
        case IntType() | FloatType():
            return element_type
        case _:
            return None


def _float_element(element_type: ElementType) -> ElementType | None:
    match element_type:
        case IntType() | FloatType():
            return FloatType()
        case _:
            return None


def _bool_element(element_type: ElementType) -> ElementType | None:
    match element_type:
        case BoolType():
            return BoolType()
        case _:
            return None


def _sum_type(element: NqlType) -> NqlType | str:
    return _scalar_aggregate_type("sum", element, _numeric_element, optional_result=False)


def _min_type(element: NqlType) -> NqlType | str:
    return _scalar_aggregate_type("min", element, _numeric_element, optional_result=True)


def _max_type(element: NqlType) -> NqlType | str:
    return _scalar_aggregate_type("max", element, _numeric_element, optional_result=True)


def _avg_type(element: NqlType) -> NqlType | str:
    return _scalar_aggregate_type("avg", element, _float_element, optional_result=True)


def _any_type(element: NqlType) -> NqlType | str:
    return _scalar_aggregate_type("any", element, _bool_element, optional_result=False)


def _all_type(element: NqlType) -> NqlType | str:
    return _scalar_aggregate_type("all", element, _bool_element, optional_result=False)


def _apply_count(values: list[Value]) -> Value:
    return len(values)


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
    "sum": AggregateFunction("sum", _sum_type, _apply_sum, takes_error_elements=False),
    "min": AggregateFunction("min", _min_type, _apply_min, takes_error_elements=False),
    "max": AggregateFunction("max", _max_type, _apply_max, takes_error_elements=False),
    "avg": AggregateFunction("avg", _avg_type, _apply_avg, takes_error_elements=False),
    "any": AggregateFunction("any", _any_type, _apply_any, takes_error_elements=True),
    "all": AggregateFunction("all", _all_type, _apply_all, takes_error_elements=True),
    "group": GroupFunction("group"),
    "flatten": FlattenFunction("flatten"),
    "has_value": HasValueFunction("has_value"),
}
