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
from nql.types import BoolType, ElementType, FloatType, IntType, TextType
from nql.values import ErrorValue, Value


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
    try:
        return a / b  # type: ignore[operator]
    except OverflowError as error:
        raise ExecutionError("operand or result too large for a float") from error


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
        for side in (a, b):
            if isinstance(side, ErrorValue):
                return side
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


def _count_resolve(_element_type: ElementType) -> ElementType:
    return IntType()


def _sum_min_max_resolve(element_type: ElementType) -> ElementType | None:
    if isinstance(element_type, IntType):
        return IntType()
    if isinstance(element_type, FloatType):
        return FloatType()
    return None


def _avg_resolve(element_type: ElementType) -> ElementType | None:
    if isinstance(element_type, (IntType, FloatType)):
        return FloatType()
    return None


def _bool_resolve(element_type: ElementType) -> ElementType | None:
    return BoolType() if isinstance(element_type, BoolType) else None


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
        raise ExecutionError("min of an empty input")
    for v in values:
        assert isinstance(v, (int, float)) and not isinstance(v, bool)
    return min(values)  # type: ignore[type-var]


def _apply_max(values: list[Value]) -> Value:
    if not values:
        raise ExecutionError("max of an empty input")
    for v in values:
        assert isinstance(v, (int, float)) and not isinstance(v, bool)
    return max(values)  # type: ignore[type-var]


def _apply_avg(values: list[Value]) -> Value:
    if not values:
        raise ExecutionError("avg of an empty input")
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
    for v in values:
        if isinstance(v, ErrorValue):
            return v
        assert isinstance(v, bool)
    return not deciding


def _apply_any(values: list[Value]) -> Value:
    return _fold_logical(values, deciding=True)


def _apply_all(values: list[Value]) -> Value:
    return _fold_logical(values, deciding=False)


LIST_FUNCTIONS: dict[str, ListFunction] = {
    "count": AggregateFunction(
        "count",
        _count_resolve,
        _apply_count,
        accepts_lists=True,
        accepts_optional_elements=True,
        takes_error_elements=True,
    ),
    "sum": AggregateFunction(
        "sum", _sum_min_max_resolve, _apply_sum, accepts_optional_elements=False
    ),
    "min": AggregateFunction(
        "min", _sum_min_max_resolve, _apply_min, accepts_optional_elements=False
    ),
    "max": AggregateFunction(
        "max", _sum_min_max_resolve, _apply_max, accepts_optional_elements=False
    ),
    "avg": AggregateFunction("avg", _avg_resolve, _apply_avg, accepts_optional_elements=False),
    "any": AggregateFunction(
        "any",
        _bool_resolve,
        _apply_any,
        accepts_optional_elements=False,
        takes_error_elements=True,
    ),
    "all": AggregateFunction(
        "all",
        _bool_resolve,
        _apply_all,
        accepts_optional_elements=False,
        takes_error_elements=True,
    ),
    "group": GroupFunction("group"),
    "flatten": FlattenFunction("flatten"),
    "has_value": HasValueFunction("has_value"),
}
