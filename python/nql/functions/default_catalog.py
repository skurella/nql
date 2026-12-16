"""The default function catalog: the scalar functions, which are the
operators other than `??` and `!` (`SCALAR_FUNCTIONS`), declared on the
language's types, `bool` and `type`, and on the default type catalog's types
(`nql/types/default_catalog.py`); and the list functions `count`, `single`,
`sum`, `min`, `max`, `avg`, `any`, `all`, `group`, `flatten` and `has_value`
(`LIST_FUNCTIONS`). `FUNCTION_CATALOG` holds them all.

Each signature has its own implementation, built from the operation its
types share and the Python class of its parameters' values (`_typed`,
`_typed_fold`): an implementation asserts that it gets values of that class,
so an operand the LQP builder failed to cast fails loudly."""

import operator
from collections.abc import Callable
from typing import Any, cast, overload

from nql.errors import ExecutionError
from nql.functions.catalog import FunctionCatalog
from nql.functions.declarations import (
    CountFunction,
    DeclaredScalarFunction,
    FlattenFunction,
    GroupFunction,
    HasValueFunction,
    ListFunction,
    ScalarAggregateFunction,
    ScalarFunction,
    SingleFunction,
)
from nql.functions.kernels import AggregateApply, ScalarApply
from nql.functions.signatures import Signature
from nql.types.default_catalog import FLOAT, INT, TEXT
from nql.types.element import BOOL, TYPE, PrimitiveType
from nql.values import TypeValue, Value, error_among


@overload
def _typed(value_class: type, operation: Callable[[Any], Value]) -> ScalarApply: ...
@overload
def _typed(value_class: type, operation: Callable[[Any, Any], Value]) -> ScalarApply: ...
def _typed(value_class: type, operation: Callable[..., Value]) -> ScalarApply:
    """`operation` of one element per operand, each a value of
    `value_class`, the Python class of its signature's parameter types:
    `int` for `int`, `bool` for `bool`."""

    def checked(*operands: Value) -> Value:
        for operand in operands:
            assert type(operand) is value_class, (
                f"{operand!r} is not a value of {value_class.__name__}"
            )
        return operation(*operands)

    return checked


def _typed_fold(value_class: type, fold: Callable[[list[Value]], Value]) -> AggregateApply:
    """`fold` of a list whose elements are values of `value_class`, the
    Python class of its signature's parameter type."""

    def checked(values: list[Value]) -> Value:
        for value in values:
            assert type(value) is value_class, f"{value!r} is not a value of {value_class.__name__}"
        return fold(values)

    return checked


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


def _logical(deciding: bool) -> Callable[[Value, Value], Value]:
    """`and` (`deciding` false) or `or` (`deciding` true) of one element per
    side, in SQL's three-valued logic: a side equal to `deciding` gives it
    whatever the other side is, even an error value; otherwise an error value
    on either side gives that error, and a null side gives null
    (docs/language/operators.md)."""

    def apply(left: Value, right: Value) -> Value:
        if any(side is deciding for side in (left, right)):
            return deciding
        if (error := error_among((left, right))) is not None:
            return error
        if left is None:
            return None
        if right is None:
            return None
        assert type(left) is bool
        assert type(right) is bool
        return not deciding

    return apply


# The names of an operator's parameters, and of an aggregate's.
_LEFT_RIGHT = ("left", "right")
_OPERAND = ("operand",)


def _arithmetic_signatures(
    operation: Callable[[Any, Any], Value],
) -> tuple[Signature[ScalarApply], ...]:
    """Two ints give an int, two floats a float."""
    return (
        Signature((INT, INT), INT, _typed(int, operation), parameter_names=_LEFT_RIGHT),
        Signature((FLOAT, FLOAT), FLOAT, _typed(float, operation), parameter_names=_LEFT_RIGHT),
    )


def _comparison_signatures(
    operation: Callable[[Any, Any], Value],
) -> tuple[Signature[ScalarApply], ...]:
    """Two ints or two floats give a bool."""
    return (
        Signature((INT, INT), BOOL, _typed(int, operation), parameter_names=_LEFT_RIGHT),
        Signature((FLOAT, FLOAT), BOOL, _typed(float, operation), parameter_names=_LEFT_RIGHT),
    )


def _equality_signatures(
    operation: Callable[[Any, Any], Value],
) -> tuple[Signature[ScalarApply], ...]:
    """Two ints, two floats, two texts or two bools give a bool."""
    return (
        *_comparison_signatures(operation),
        Signature((TEXT, TEXT), BOOL, _typed(str, operation), parameter_names=_LEFT_RIGHT),
        Signature((BOOL, BOOL), BOOL, _typed(bool, operation), parameter_names=_LEFT_RIGHT),
    )


def _optional(type_value: TypeValue) -> Value:
    """The optional type of a type that is not optional: `int?` of `int`. A
    type is optional at most once, so `?` of `int?` raises."""
    if type_value.optional:
        raise ExecutionError(f"type '{type_value}' is already optional")
    return TypeValue(type_value.kind, optional=True)


SCALAR_FUNCTIONS: dict[str, ScalarFunction] = {
    "+": DeclaredScalarFunction(
        "+", _arithmetic_signatures(operator.add), takes_null_and_error_elements=False
    ),
    # Subtraction, and negation with one operand.
    "-": DeclaredScalarFunction(
        "-",
        (
            *_arithmetic_signatures(operator.sub),
            Signature((INT,), INT, _typed(int, operator.neg), parameter_names=_OPERAND),
            Signature((FLOAT,), FLOAT, _typed(float, operator.neg), parameter_names=_OPERAND),
        ),
        takes_null_and_error_elements=False,
    ),
    "*": DeclaredScalarFunction(
        "*", _arithmetic_signatures(operator.mul), takes_null_and_error_elements=False
    ),
    # Two ints divide into a float, exactly rounded: `7 / 2` is `3.5`.
    "/": DeclaredScalarFunction(
        "/",
        (
            Signature((INT, INT), FLOAT, _typed(int, _apply_div), parameter_names=_LEFT_RIGHT),
            Signature(
                (FLOAT, FLOAT), FLOAT, _typed(float, _apply_div), parameter_names=_LEFT_RIGHT
            ),
        ),
        takes_null_and_error_elements=False,
    ),
    "//": DeclaredScalarFunction(
        "//",
        (Signature((INT, INT), INT, _typed(int, _apply_floordiv), parameter_names=_LEFT_RIGHT),),
        takes_null_and_error_elements=False,
    ),
    # Floored, like `//`, so `a = (a // b) * b + a % b` holds for ints.
    "%": DeclaredScalarFunction(
        "%", _arithmetic_signatures(_apply_mod), takes_null_and_error_elements=False
    ),
    "=": DeclaredScalarFunction(
        "=", _equality_signatures(operator.eq), takes_null_and_error_elements=False
    ),
    "!=": DeclaredScalarFunction(
        "!=", _equality_signatures(operator.ne), takes_null_and_error_elements=False
    ),
    "<": DeclaredScalarFunction(
        "<", _comparison_signatures(operator.lt), takes_null_and_error_elements=False
    ),
    "<=": DeclaredScalarFunction(
        "<=", _comparison_signatures(operator.le), takes_null_and_error_elements=False
    ),
    ">": DeclaredScalarFunction(
        ">", _comparison_signatures(operator.gt), takes_null_and_error_elements=False
    ),
    ">=": DeclaredScalarFunction(
        ">=", _comparison_signatures(operator.ge), takes_null_and_error_elements=False
    ),
    "and": DeclaredScalarFunction(
        "and",
        (Signature((BOOL, BOOL), BOOL, _logical(deciding=False), parameter_names=_LEFT_RIGHT),),
        takes_null_and_error_elements=True,
    ),
    "or": DeclaredScalarFunction(
        "or",
        (Signature((BOOL, BOOL), BOOL, _logical(deciding=True), parameter_names=_LEFT_RIGHT),),
        takes_null_and_error_elements=True,
    ),
    "not": DeclaredScalarFunction(
        "not",
        (Signature((BOOL,), BOOL, _typed(bool, operator.not_), parameter_names=_OPERAND),),
        takes_null_and_error_elements=False,
    ),
    "?": DeclaredScalarFunction(
        "?",
        (Signature((TYPE,), TYPE, _typed(TypeValue, _optional), parameter_names=_OPERAND),),
        takes_null_and_error_elements=False,
    ),
}


def _apply_count(values: list[Value]) -> Value:
    return len(values)


def _apply_single(values: list[Value]) -> Value:
    """The one element, whatever it is, an error value included."""
    if len(values) != 1:
        raise ExecutionError(f"single needs exactly one element, got {len(values)} elements")
    return values[0]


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


def _same_numeric_signatures(
    fold_for: Callable[[type[int] | type[float]], Callable[[list[Value]], Value]],
) -> tuple[Signature[AggregateApply], ...]:
    """A list of ints gives an int, a list of floats a float; `fold_for`
    gives the fold for the Python class of the elements."""
    signatures: list[Signature[AggregateApply]] = []
    value_classes: tuple[tuple[PrimitiveType, type[int] | type[float]], ...] = (
        (INT, int),
        (FLOAT, float),
    )
    for element, value_class in value_classes:
        fold = _typed_fold(value_class, fold_for(value_class))
        signatures.append(Signature((element,), element, fold, parameter_names=_OPERAND))
    return tuple(signatures)


LIST_FUNCTIONS: dict[str, ListFunction] = {
    "count": CountFunction(
        "count",
        result=INT,
        apply=_apply_count,
        takes_error_elements=True,
    ),
    "single": SingleFunction("single", apply=_apply_single, takes_error_elements=True),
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
        signatures=(
            Signature((FLOAT,), FLOAT, _typed_fold(float, _apply_avg), parameter_names=_OPERAND),
        ),
        optional_result=True,
        takes_error_elements=False,
    ),
    "any": ScalarAggregateFunction(
        "any",
        signatures=(Signature((BOOL,), BOOL, _apply_any, parameter_names=_OPERAND),),
        optional_result=False,
        takes_error_elements=True,
    ),
    "all": ScalarAggregateFunction(
        "all",
        signatures=(Signature((BOOL,), BOOL, _apply_all, parameter_names=_OPERAND),),
        optional_result=False,
        takes_error_elements=True,
    ),
    "group": GroupFunction("group"),
    "flatten": FlattenFunction("flatten"),
    "has_value": HasValueFunction("has_value"),
}

# What the LQP builder uses when given no function catalog.
FUNCTION_CATALOG = FunctionCatalog({**SCALAR_FUNCTIONS, **LIST_FUNCTIONS})
