from collections.abc import Callable
from dataclasses import dataclass

from nql.errors import ExecutionError
from nql.exec.values import Value
from nql.types import BoolType, ElementType, FloatType, IntType, TextType


@dataclass(frozen=True)
class BinaryOp:
    """`resolve` types one pair of elements: it takes the operands' element
    types and returns the result's element type, or None if the operator
    does not apply. The result cardinality is decided separately, by the
    annotator."""

    symbol: str
    resolve: Callable[[ElementType, ElementType], ElementType | None]
    apply: Callable[[Value, Value], Value]


@dataclass(frozen=True)
class UnaryOp:
    """`resolve` types one element: it takes the operand's element type and
    returns the result's element type, or None if the operator does not
    apply. The result has the operand's cardinality, which the annotator
    applies."""

    symbol: str
    resolve: Callable[[ElementType], ElementType | None]
    apply: Callable[[Value], Value]


@dataclass(frozen=True)
class AggregateOp:
    """A unary-shaped reducer. `resolve` types one element: it takes the
    operand's element type and returns the result's element type, or None
    if the aggregate does not apply. The result cardinality is decided
    separately, by the annotator. `apply` folds a flat list of element
    values to one result value — no broadcasting wrapper, since the
    executor handles the outer-list recursion and the flattening of the
    folded axes.

    Folding several axes into one flat list is order-independent only
    because all implemented aggregates are commutative; an order-sensitive
    aggregate would see values outermost axis first."""

    name: str
    resolve: Callable[[ElementType], ElementType | None]
    apply: Callable[[list[Value]], Value]


def _numeric(left_element_type: ElementType, right_element_type: ElementType) -> ElementType | None:
    if isinstance(left_element_type, IntType) and isinstance(right_element_type, IntType):
        return IntType()
    if isinstance(left_element_type, (IntType, FloatType)) and isinstance(
        right_element_type, (IntType, FloatType)
    ):
        return FloatType()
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
    if isinstance(a, int) and isinstance(b, int):
        return a // b
    return a / b  # type: ignore[operator]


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
        if isinstance(a, list) and isinstance(b, list):
            return [wrapped(x, y) for x, y in zip(a, b, strict=True)]
        assert not isinstance(a, list) and not isinstance(b, list)
        return scalar(a, b)

    return wrapped


def _unary(scalar: Callable[[Value], Value]) -> Callable[[Value], Value]:
    def wrapped(a: Value) -> Value:
        if isinstance(a, list):
            return [wrapped(x) for x in a]
        assert not isinstance(a, list)
        return scalar(a)

    return wrapped


BINARY_OPS: dict[str, BinaryOp] = {
    "+": BinaryOp("+", _numeric, _binary(lambda a, b: a + b)),  # type: ignore[operator]
    "-": BinaryOp("-", _numeric, _binary(lambda a, b: a - b)),  # type: ignore[operator]
    "*": BinaryOp("*", _numeric, _binary(lambda a, b: a * b)),  # type: ignore[operator]
    "/": BinaryOp("/", _numeric, _binary(_apply_div)),
    # Floored, like `/` on two ints, so `a = (a / b) * b + a % b` holds for ints.
    "%": BinaryOp("%", _numeric, _binary(_apply_mod)),
    "=": BinaryOp("=", _equality, _binary(lambda a, b: a == b)),
    "!=": BinaryOp("!=", _equality, _binary(lambda a, b: a != b)),
    "<": BinaryOp("<", _numeric_comparison, _binary(lambda a, b: a < b)),  # type: ignore[operator]
    "<=": BinaryOp("<=", _numeric_comparison, _binary(lambda a, b: a <= b)),  # type: ignore[operator]
    ">": BinaryOp(">", _numeric_comparison, _binary(lambda a, b: a > b)),  # type: ignore[operator]
    ">=": BinaryOp(">=", _numeric_comparison, _binary(lambda a, b: a >= b)),  # type: ignore[operator]
    "and": BinaryOp("and", _bool, _binary(lambda a, b: a and b)),
    "or": BinaryOp("or", _bool, _binary(lambda a, b: a or b)),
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


def _apply_any(values: list[Value]) -> Value:
    for v in values:
        assert isinstance(v, bool)
    return any(values)


def _apply_all(values: list[Value]) -> Value:
    for v in values:
        assert isinstance(v, bool)
    return all(values)


AGGREGATE_OPS: dict[str, AggregateOp] = {
    "count": AggregateOp("count", _count_resolve, _apply_count),
    "sum": AggregateOp("sum", _sum_min_max_resolve, _apply_sum),
    "min": AggregateOp("min", _sum_min_max_resolve, _apply_min),
    "max": AggregateOp("max", _sum_min_max_resolve, _apply_max),
    "avg": AggregateOp("avg", _avg_resolve, _apply_avg),
    "any": AggregateOp("any", _bool_resolve, _apply_any),
    "all": AggregateOp("all", _bool_resolve, _apply_all),
}
