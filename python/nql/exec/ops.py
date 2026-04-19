from collections.abc import Callable
from dataclasses import dataclass

from nql.exec.values import Value
from nql.types import FloatType, IntType, NqlType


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


def _numeric(lt: NqlType, rt: NqlType) -> NqlType | None:
    if isinstance(lt, IntType) and isinstance(rt, IntType):
        return IntType()
    if isinstance(lt, (IntType, FloatType)) and isinstance(rt, (IntType, FloatType)):
        return FloatType()
    return None


def _apply_div(a: Value, b: Value) -> Value:
    if isinstance(a, int) and isinstance(b, int):
        return a // b
    return a / b  # type: ignore[operator]


def _neg(t: NqlType) -> NqlType | None:
    return t if isinstance(t, (IntType, FloatType)) else None


BINARY_OPS: dict[str, BinaryOp] = {
    "+": BinaryOp("+", _numeric, lambda a, b: a + b),  # type: ignore[operator]
    "-": BinaryOp("-", _numeric, lambda a, b: a - b),  # type: ignore[operator]
    "*": BinaryOp("*", _numeric, lambda a, b: a * b),  # type: ignore[operator]
    "/": BinaryOp("/", _numeric, _apply_div),
}

UNARY_OPS: dict[str, UnaryOp] = {
    "-": UnaryOp("-", _neg, lambda a: -a),  # type: ignore[operator]
}
