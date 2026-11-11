from collections.abc import Callable
from dataclasses import dataclass, replace

from nql.exec.values import Value
from nql.types import (
    BoolType,
    Cardinality,
    FloatType,
    IntType,
    NqlType,
    TextType,
    common_cardinality,
    longest_common_prefix,
)


@dataclass(frozen=True)
class BinaryOp:
    symbol: str
    resolve: Callable[[NqlType, NqlType], NqlType | None]
    apply: Callable[[Value, Value], Value]


@dataclass(frozen=True)
class UnaryOp:
    symbol: str
    resolve: Callable[[NqlType], NqlType | None]
    apply: Callable[[Value], Value]


@dataclass(frozen=True)
class AggregateOp:
    """A unary-shaped reducer that folds every cardinality axis of its
    operand that it does not share with the enclosing context `K`.
    `resolve` takes the full operand type plus `K` and returns the full
    result type, at the shared prefix of the two. `apply` folds a flat
    list of element values to one result value — no broadcasting wrapper,
    since the executor handles the outer-list recursion and the
    flattening of the folded axes.

    Folding several axes into one flat list is order-independent only
    because all implemented aggregates are commutative; an order-sensitive
    aggregate would see values outermost axis first."""

    name: str
    resolve: Callable[[NqlType, Cardinality], NqlType | None]
    apply: Callable[[list[Value]], Value]


def _numeric(left_type: NqlType, right_type: NqlType) -> NqlType | None:
    cardinality = common_cardinality(left_type.cardinality, right_type.cardinality)
    if cardinality is None:
        return None
    if isinstance(left_type, IntType) and isinstance(right_type, IntType):
        return IntType(cardinality=cardinality)
    if isinstance(left_type, (IntType, FloatType)) and isinstance(right_type, (IntType, FloatType)):
        return FloatType(cardinality=cardinality)
    return None


def _numeric_comparison(left_type: NqlType, right_type: NqlType) -> NqlType | None:
    cardinality = common_cardinality(left_type.cardinality, right_type.cardinality)
    if cardinality is None:
        return None
    if isinstance(left_type, (IntType, FloatType)) and isinstance(right_type, (IntType, FloatType)):
        return BoolType(cardinality=cardinality)
    return None


def _equality(left_type: NqlType, right_type: NqlType) -> NqlType | None:
    cardinality = common_cardinality(left_type.cardinality, right_type.cardinality)
    if cardinality is None:
        return None
    scalar_types = (IntType, FloatType, TextType, BoolType)
    if isinstance(left_type, scalar_types) and isinstance(right_type, type(left_type)):
        return BoolType(cardinality=cardinality)
    if isinstance(left_type, (IntType, FloatType)) and isinstance(right_type, (IntType, FloatType)):
        return BoolType(cardinality=cardinality)
    return None


def _bool(left_type: NqlType, right_type: NqlType) -> NqlType | None:
    cardinality = common_cardinality(left_type.cardinality, right_type.cardinality)
    if cardinality is None:
        return None
    if isinstance(left_type, BoolType) and isinstance(right_type, BoolType):
        return BoolType(cardinality=cardinality)
    return None


def _apply_div(a: Value, b: Value) -> Value:
    if isinstance(a, int) and isinstance(b, int):
        return a // b
    return a / b  # type: ignore[operator]


def _neg(nql_type: NqlType) -> NqlType | None:
    return nql_type if isinstance(nql_type, (IntType, FloatType)) else None


def _not(nql_type: NqlType) -> NqlType | None:
    return nql_type if isinstance(nql_type, BoolType) else None


def _binary(scalar: Callable[[Value, Value], Value]) -> Callable[[Value, Value], Value]:
    """Lifts a scalar binary op to support same-length list operands.
    Stage-1 typing rejects mixed-K operands, so the only mixed shape that
    can reach apply is list×list (both columns at the same alignment)."""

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


def aggregate_cardinality(
    operand_cardinality: Cardinality, context: Cardinality
) -> Cardinality | None:
    """The result cardinality of an aggregate whose operand is at
    `operand_cardinality`, evaluated in `context`: the axes the operand
    shares with the context. Every remaining operand axis is folded. None
    when there is no remaining axis, i.e. nothing to fold."""
    shared = longest_common_prefix(operand_cardinality, context)
    if len(operand_cardinality) == len(shared):
        return None
    return shared


def _aggregate_result(
    operand_type: NqlType,
    context: Cardinality,
    element_resolve: Callable[[NqlType], NqlType | None],
) -> NqlType | None:
    cardinality = aggregate_cardinality(operand_type.cardinality, context)
    if cardinality is None:
        return None
    element_type = element_resolve(replace(operand_type, cardinality=()))
    if element_type is None:
        return None
    return replace(element_type, cardinality=cardinality)


def _count_element_resolve(_element_type: NqlType) -> NqlType:
    return IntType()


def _numeric_element_resolve(element_type: NqlType) -> NqlType | None:
    if isinstance(element_type, IntType):
        return IntType()
    if isinstance(element_type, FloatType):
        return FloatType()
    return None


def _avg_element_resolve(element_type: NqlType) -> NqlType | None:
    if isinstance(element_type, (IntType, FloatType)):
        return FloatType()
    return None


def _count_resolve(operand_type: NqlType, context: Cardinality) -> NqlType | None:
    return _aggregate_result(operand_type, context, _count_element_resolve)


def _sum_min_max_resolve(operand_type: NqlType, context: Cardinality) -> NqlType | None:
    return _aggregate_result(operand_type, context, _numeric_element_resolve)


def _avg_resolve(operand_type: NqlType, context: Cardinality) -> NqlType | None:
    return _aggregate_result(operand_type, context, _avg_element_resolve)


def _apply_count(values: list[Value]) -> Value:
    return len(values)


def _apply_sum(values: list[Value]) -> Value:
    total: int | float = 0
    for v in values:
        assert isinstance(v, (int, float)) and not isinstance(v, bool)
        total += v
    return total


def _apply_min(values: list[Value]) -> Value:
    assert values, "min of empty input"
    for v in values:
        assert isinstance(v, (int, float)) and not isinstance(v, bool)
    return min(values)  # type: ignore[type-var]


def _apply_max(values: list[Value]) -> Value:
    assert values, "max of empty input"
    for v in values:
        assert isinstance(v, (int, float)) and not isinstance(v, bool)
    return max(values)  # type: ignore[type-var]


def _apply_avg(values: list[Value]) -> Value:
    assert values, "avg of empty input"
    total: float = 0.0
    for v in values:
        assert isinstance(v, (int, float)) and not isinstance(v, bool)
        total += v
    return total / len(values)


AGGREGATE_OPS: dict[str, AggregateOp] = {
    "count": AggregateOp("count", _count_resolve, _apply_count),
    "sum": AggregateOp("sum", _sum_min_max_resolve, _apply_sum),
    "min": AggregateOp("min", _sum_min_max_resolve, _apply_min),
    "max": AggregateOp("max", _sum_min_max_resolve, _apply_max),
    "avg": AggregateOp("avg", _avg_resolve, _apply_avg),
}
