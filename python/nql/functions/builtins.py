"""The built-in functions and operators."""

from collections.abc import Callable

from nql.errors import ExecutionError
from nql.functions.declarations import (
    AggregateFunction,
    EntriesFunction,
    FlattenFunction,
    GroupFunction,
    HasValueFunction,
    ListFunction,
)
from nql.functions.kernels import BinaryOp, UnaryOp
from nql.types import BoolType, ElementType, FloatType, IntType, TextType
from nql.values import SKIPPED, Value, is_missing, missing_of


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


def _binary(scalar: Callable[[Value, Value], Value]) -> Callable[[Value, Value], Value]:
    """Applies a scalar binary op pointwise over same-length list operands.
    The LQP lifts an operand that is one value per row to the other operand,
    so the only mixed shape that can reach apply is list×list at the same
    cardinality."""

    def wrapped(a: Value, b: Value) -> Value:
        # A null operand gives null, a null list as a whole or an element.
        if is_missing(a, b):
            return missing_of(a, b)
        if isinstance(a, list) and isinstance(b, list):
            return [wrapped(x, y) for x, y in zip(a, b, strict=True)]
        assert not isinstance(a, list) and not isinstance(b, list)
        return scalar(a, b)

    return wrapped


def _logical(deciding: bool) -> Callable[[Value, Value], Value]:
    """`and` (`deciding` false) or `or` (`deciding` true), pointwise, in
    SQL's three-valued logic: a side equal to `deciding` gives it whatever
    the other side is; otherwise a null side gives null (docs/types.md). A
    null list gives null."""

    def wrapped(a: Value, b: Value) -> Value:
        if a is SKIPPED or b is SKIPPED:
            return SKIPPED
        if isinstance(a, list) and isinstance(b, list):
            return [wrapped(x, y) for x, y in zip(a, b, strict=True)]
        if a is deciding or b is deciding:
            return deciding
        if is_missing(a, b):
            return missing_of(a, b)
        return not deciding

    return wrapped


def _unary(scalar: Callable[[Value], Value]) -> Callable[[Value], Value]:
    def wrapped(a: Value) -> Value:
        if is_missing(a):
            return missing_of(a)
        if isinstance(a, list):
            return [wrapped(x) for x in a]
        assert not isinstance(a, list)
        return scalar(a)

    return wrapped


BINARY_OPS: dict[str, BinaryOp] = {
    "+": BinaryOp("+", _numeric, _binary(lambda a, b: a + b)),  # type: ignore[operator]
    "-": BinaryOp("-", _numeric, _binary(lambda a, b: a - b)),  # type: ignore[operator]
    "*": BinaryOp("*", _numeric, _binary(lambda a, b: a * b)),  # type: ignore[operator]
    "/": BinaryOp("/", _float_division, _binary(_apply_div)),
    "//": BinaryOp("//", _ints, _binary(_apply_floordiv)),
    # Floored, like `//`, so `a = (a // b) * b + a % b` holds for ints.
    "%": BinaryOp("%", _numeric, _binary(_apply_mod)),
    "=": BinaryOp("=", _equality, _binary(lambda a, b: a == b)),
    "!=": BinaryOp("!=", _equality, _binary(lambda a, b: a != b)),
    "<": BinaryOp("<", _numeric_comparison, _binary(lambda a, b: a < b)),  # type: ignore[operator]
    "<=": BinaryOp("<=", _numeric_comparison, _binary(lambda a, b: a <= b)),  # type: ignore[operator]
    ">": BinaryOp(">", _numeric_comparison, _binary(lambda a, b: a > b)),  # type: ignore[operator]
    ">=": BinaryOp(">=", _numeric_comparison, _binary(lambda a, b: a >= b)),  # type: ignore[operator]
    "and": BinaryOp("and", _bool, _logical(deciding=False)),
    "or": BinaryOp("or", _bool, _logical(deciding=True)),
}

UNARY_OPS: dict[str, UnaryOp] = {
    "-": UnaryOp("-", _neg, _unary(lambda a: -a)),  # type: ignore[operator]
    "not": UnaryOp("not", _not, _unary(lambda a: not a)),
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


def _apply_any(values: list[Value]) -> Value:
    for v in values:
        assert isinstance(v, bool)
    return any(values)


def _apply_all(values: list[Value]) -> Value:
    for v in values:
        assert isinstance(v, bool)
    return all(values)


LIST_FUNCTIONS: dict[str, ListFunction] = {
    "count": AggregateFunction(
        "count",
        _count_resolve,
        _apply_count,
        accepts_lists=True,
        accepts_optional_elements=True,
        optional_result=False,
    ),
    "sum": AggregateFunction(
        "sum",
        _sum_min_max_resolve,
        _apply_sum,
        accepts_lists=False,
        accepts_optional_elements=False,
        optional_result=False,
    ),
    "min": AggregateFunction(
        "min",
        _sum_min_max_resolve,
        _apply_min,
        accepts_lists=False,
        accepts_optional_elements=False,
        optional_result=True,
    ),
    "max": AggregateFunction(
        "max",
        _sum_min_max_resolve,
        _apply_max,
        accepts_lists=False,
        accepts_optional_elements=False,
        optional_result=True,
    ),
    "avg": AggregateFunction(
        "avg",
        _avg_resolve,
        _apply_avg,
        accepts_lists=False,
        accepts_optional_elements=False,
        optional_result=True,
    ),
    "any": AggregateFunction(
        "any",
        _bool_resolve,
        _apply_any,
        accepts_lists=False,
        accepts_optional_elements=False,
        optional_result=False,
    ),
    "all": AggregateFunction(
        "all",
        _bool_resolve,
        _apply_all,
        accepts_lists=False,
        accepts_optional_elements=False,
        optional_result=False,
    ),
    "group": GroupFunction("group"),
    "flatten": FlattenFunction("flatten"),
    "has_value": HasValueFunction("has_value"),
    "entries": EntriesFunction("entries"),
}
