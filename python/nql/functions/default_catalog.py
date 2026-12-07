"""The default function catalog, written for the default type catalog
(`nql/types/default_catalog.py`): the arithmetic and comparison operators,
`=` and `!=` (with their `bool` signature), unary `-`, and `sum`, `min`, `max`
and `avg`, declared per primitive type. Another type catalog would come with
its own. `FUNCTION_CATALOG` holds them beside the language's own
(`nql/functions/language.py`).

Each signature has its own implementation, built from the operation its
types share and the Python class of its parameters' values (`typed`,
`typed_fold`): an implementation asserts that it gets values of that class,
so an operand the LQP builder failed to cast fails loudly."""

import operator
from collections.abc import Callable
from typing import Any, cast

from nql.errors import ExecutionError
from nql.functions import language
from nql.functions.catalog import FunctionCatalog
from nql.functions.declarations import ListFunction, ScalarAggregateFunction
from nql.functions.kernels import (
    Aggregate,
    AggregateApply,
    BinaryApply,
    BinaryOp,
    UnaryOp,
    typed,
    typed_fold,
)
from nql.functions.signatures import Signature
from nql.types.default_catalog import FLOAT, INT, TEXT
from nql.types.element import BOOL, PrimitiveType
from nql.values import Value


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


def _arithmetic_signatures(
    operation: Callable[[Any, Any], Value],
) -> tuple[Signature[BinaryOp, BinaryApply], ...]:
    """Two ints give an int, two floats a float."""
    return (
        Signature((INT, INT), INT, typed(int, operation)),
        Signature((FLOAT, FLOAT), FLOAT, typed(float, operation)),
    )


def _comparison_signatures(
    operation: Callable[[Any, Any], Value],
) -> tuple[Signature[BinaryOp, BinaryApply], ...]:
    """Two ints or two floats give a bool."""
    return (
        Signature((INT, INT), BOOL, typed(int, operation)),
        Signature((FLOAT, FLOAT), BOOL, typed(float, operation)),
    )


def _equality_signatures(
    operation: Callable[[Any, Any], Value],
) -> tuple[Signature[BinaryOp, BinaryApply], ...]:
    """Two ints, two floats, two texts or two bools give a bool."""
    return (
        *_comparison_signatures(operation),
        Signature((TEXT, TEXT), BOOL, typed(str, operation)),
        Signature((BOOL, BOOL), BOOL, typed(bool, operation)),
    )


BINARY_OPS: dict[str, BinaryOp] = {
    "+": BinaryOp("+", _arithmetic_signatures(operator.add), takes_null_and_error_elements=False),
    "-": BinaryOp("-", _arithmetic_signatures(operator.sub), takes_null_and_error_elements=False),
    "*": BinaryOp("*", _arithmetic_signatures(operator.mul), takes_null_and_error_elements=False),
    # Two ints divide into a float, exactly rounded: `7 / 2` is `3.5`.
    "/": BinaryOp(
        "/",
        (
            Signature((INT, INT), FLOAT, typed(int, _apply_div)),
            Signature((FLOAT, FLOAT), FLOAT, typed(float, _apply_div)),
        ),
        takes_null_and_error_elements=False,
    ),
    "//": BinaryOp(
        "//",
        (Signature((INT, INT), INT, typed(int, _apply_floordiv)),),
        takes_null_and_error_elements=False,
    ),
    # Floored, like `//`, so `a = (a // b) * b + a % b` holds for ints.
    "%": BinaryOp("%", _arithmetic_signatures(_apply_mod), takes_null_and_error_elements=False),
    "=": BinaryOp("=", _equality_signatures(operator.eq), takes_null_and_error_elements=False),
    "!=": BinaryOp("!=", _equality_signatures(operator.ne), takes_null_and_error_elements=False),
    "<": BinaryOp("<", _comparison_signatures(operator.lt), takes_null_and_error_elements=False),
    "<=": BinaryOp("<=", _comparison_signatures(operator.le), takes_null_and_error_elements=False),
    ">": BinaryOp(">", _comparison_signatures(operator.gt), takes_null_and_error_elements=False),
    ">=": BinaryOp(">=", _comparison_signatures(operator.ge), takes_null_and_error_elements=False),
}

UNARY_OPS: dict[str, UnaryOp] = {
    "-": UnaryOp(
        "-",
        (
            Signature((INT,), INT, typed(int, operator.neg)),
            Signature((FLOAT,), FLOAT, typed(float, operator.neg)),
        ),
        takes_null_and_error_elements=False,
    ),
}


def _sum_from(zero: int | float) -> Callable[[list[Value]], Value]:
    """`sum`, starting from `zero`: `0` for ints, `0.0` for floats. Added
    one by one, left to right: Python's `sum` of floats compensates for
    rounding, which would change results."""

    def fold(values: list[Value]) -> Value:
        total = zero
        for value in cast(list[int | float], values):
            total += value
        return total

    return fold


def _apply_min(values: list[Value]) -> Value:
    if not values:
        return None
    return min(cast(list[int | float], values))


def _apply_max(values: list[Value]) -> Value:
    if not values:
        return None
    return max(cast(list[int | float], values))


def _apply_avg(values: list[Value]) -> Value:
    if not values:
        return None
    total = _sum_from(0.0)(values)
    return cast(float, total) / len(values)


def _same_numeric_signatures(
    fold_for: Callable[[type[int] | type[float]], Callable[[list[Value]], Value]],
) -> tuple[Signature[Aggregate, AggregateApply], ...]:
    """A list of ints gives an int, a list of floats a float; `fold_for`
    gives the fold for the Python class of the elements."""
    signatures: list[Signature[Aggregate, AggregateApply]] = []
    value_classes: tuple[tuple[PrimitiveType, type[int] | type[float]], ...] = (
        (INT, int),
        (FLOAT, float),
    )
    for element, value_class in value_classes:
        fold = typed_fold(value_class, fold_for(value_class))
        signatures.append(Signature((element,), element, fold))
    return tuple(signatures)


LIST_FUNCTIONS: dict[str, ListFunction] = {
    "sum": ScalarAggregateFunction(
        "sum",
        signatures=_same_numeric_signatures(lambda value_class: _sum_from(value_class())),
        optional_result=False,
        takes_error_elements=False,
    ),
    "min": ScalarAggregateFunction(
        "min",
        signatures=_same_numeric_signatures(lambda _value_class: _apply_min),
        optional_result=True,
        takes_error_elements=False,
    ),
    "max": ScalarAggregateFunction(
        "max",
        signatures=_same_numeric_signatures(lambda _value_class: _apply_max),
        optional_result=True,
        takes_error_elements=False,
    ),
    # A list of ints gets an implicit cast to float.
    "avg": ScalarAggregateFunction(
        "avg",
        signatures=(Signature((FLOAT,), FLOAT, typed_fold(float, _apply_avg)),),
        optional_result=True,
        takes_error_elements=False,
    ),
}

# What the LQP builder uses when given no function catalog; it holds the
# language's functions too, since the builder does not add them itself.
FUNCTION_CATALOG = FunctionCatalog(
    {**language.LIST_FUNCTIONS, **LIST_FUNCTIONS},
    {**language.BINARY_OPS, **BINARY_OPS},
    {**language.UNARY_OPS, **UNARY_OPS},
)
