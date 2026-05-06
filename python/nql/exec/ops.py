from collections.abc import Callable
from dataclasses import dataclass

from nql.exec.values import Value
from nql.types import (
    BoolType,
    DynType,
    FloatType,
    IntType,
    NqlType,
    TextType,
    common_cardinality,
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


def _numeric(left_type: NqlType, right_type: NqlType) -> NqlType | None:
    cardinality = common_cardinality(left_type.cardinality, right_type.cardinality)
    if cardinality is None:
        return None
    if isinstance(left_type, DynType) or isinstance(right_type, DynType):
        # Either operand could be int or float at runtime — the result
        # type can't be pinned down statically, so it stays dyn.
        return DynType(cardinality=cardinality)
    if isinstance(left_type, IntType) and isinstance(right_type, IntType):
        return IntType(cardinality=cardinality)
    if isinstance(left_type, (IntType, FloatType)) and isinstance(right_type, (IntType, FloatType)):
        return FloatType(cardinality=cardinality)
    return None


def _numeric_comparison(left_type: NqlType, right_type: NqlType) -> NqlType | None:
    cardinality = common_cardinality(left_type.cardinality, right_type.cardinality)
    if cardinality is None:
        return None
    numeric_or_dyn = (IntType, FloatType, DynType)
    if isinstance(left_type, numeric_or_dyn) and isinstance(right_type, numeric_or_dyn):
        return BoolType(cardinality=cardinality)
    return None


def _equality(left_type: NqlType, right_type: NqlType) -> NqlType | None:
    cardinality = common_cardinality(left_type.cardinality, right_type.cardinality)
    if cardinality is None:
        return None
    if isinstance(left_type, DynType) or isinstance(right_type, DynType):
        # Either side is dyn — defer the type match to runtime equality.
        return BoolType(cardinality=cardinality)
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
    bool_or_dyn = (BoolType, DynType)
    if isinstance(left_type, bool_or_dyn) and isinstance(right_type, bool_or_dyn):
        return BoolType(cardinality=cardinality)
    return None


def _apply_div(a: Value, b: Value) -> Value:
    if isinstance(a, int) and isinstance(b, int):
        return a // b
    return a / b  # type: ignore[operator]


def _neg(nql_type: NqlType) -> NqlType | None:
    if isinstance(nql_type, DynType):
        return nql_type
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
