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
    FlattenFunction,
    GroupFunction,
    HasValueFunction,
    ListFunction,
    ScalarAggregateFunction,
    ScalarFunction,
    SingleFunction,
)
from nql.functions.kernels import (
    Aggregate,
    AggregateApply,
    ScalarApply,
    ScalarOp,
)
from nql.functions.signatures import Parameter, PassedBy, Signature
from nql.types.default_catalog import FLOAT, INT, TEXT
from nql.types.element import BOOL, TYPE, PrimitiveType
from nql.values import ListKind, StructKind, TypeValue, Value, error_among


@overload
def _typed(value_class: type, operation: Callable[[Any], Value]) -> ScalarApply: ...
@overload
def _typed(value_class: type, operation: Callable[[Any, Any], Value]) -> ScalarApply: ...
@overload
def _typed(value_class: type, operation: Callable[..., Value]) -> ScalarApply: ...
def _typed(value_class: type, operation: Callable[..., Value]) -> ScalarApply:
    """`operation` of one element per operand, each a value of
    `value_class`, the Python class of its signature's parameter types:
    `int` for `int`, `bool` for `bool`. An operand passed by name is given
    to `operation` by keyword."""

    def checked(*operands: Value, **named: Value) -> Value:
        for operand in (*operands, *named.values()):
            assert type(operand) is value_class, (
                f"{operand!r} is not a value of {value_class.__name__}"
            )
        return operation(*operands, **named)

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


def _operands(left: PrimitiveType, right: PrimitiveType) -> tuple[Parameter[PrimitiveType], ...]:
    """The parameters of a binary operator."""
    return (
        Parameter("left", left, PassedBy.POSITION, None, variadic=False),
        Parameter("right", right, PassedBy.POSITION, None, variadic=False),
    )


def _operand(element: PrimitiveType) -> tuple[Parameter[PrimitiveType], ...]:
    """The parameter of a unary operator or of an aggregate."""
    return (Parameter("operand", element, PassedBy.POSITION, None, variadic=False),)


def _item(element: PrimitiveType) -> tuple[Parameter[PrimitiveType], ...]:
    """The parameter of `list`: the type of the list's items."""
    return (Parameter("item", element, PassedBy.POSITION, None, variadic=False),)


def _arithmetic_signatures(
    operation: Callable[[Any, Any], Value],
) -> tuple[Signature[ScalarOp, ScalarApply], ...]:
    """Two ints give an int, two floats a float."""
    return (
        Signature(_operands(INT, INT), INT, _typed(int, operation)),
        Signature(_operands(FLOAT, FLOAT), FLOAT, _typed(float, operation)),
    )


def _comparison_signatures(
    operation: Callable[[Any, Any], Value],
) -> tuple[Signature[ScalarOp, ScalarApply], ...]:
    """Two ints or two floats give a bool."""
    return (
        Signature(_operands(INT, INT), BOOL, _typed(int, operation)),
        Signature(_operands(FLOAT, FLOAT), BOOL, _typed(float, operation)),
    )


def _equality_signatures(
    operation: Callable[[Any, Any], Value],
) -> tuple[Signature[ScalarOp, ScalarApply], ...]:
    """Two ints, two floats, two texts or two bools give a bool."""
    return (
        *_comparison_signatures(operation),
        Signature(_operands(TEXT, TEXT), BOOL, _typed(str, operation)),
        Signature(_operands(BOOL, BOOL), BOOL, _typed(bool, operation)),
    )


def _list_of(item: TypeValue) -> Value:
    """The list type of items of type `item`: `list(int)` of `int`."""
    return TypeValue(ListKind(item), optional=False)


def _fields(element: PrimitiveType) -> tuple[Parameter[PrimitiveType], ...]:
    """The parameter of `struct`: the type of each field, by the field's name."""
    return (Parameter("fields", element, PassedBy.NAME, None, variadic=True),)


def _struct_of(**fields: TypeValue) -> Value:
    """The struct type with `fields`, in the order the call writes them."""
    return TypeValue(StructKind(tuple(fields.items())), optional=False)


def _optional(type_value: TypeValue) -> Value:
    """The optional type of a type that is not optional: `int?` of `int`. A
    type is optional at most once, so `?` of `int?` raises."""
    if type_value.optional:
        raise ExecutionError(f"type '{type_value}' is already optional")
    return TypeValue(type_value.kind, optional=True)


SCALAR_FUNCTIONS: dict[str, ScalarFunction] = {
    "+": ScalarFunction(
        "+", _arithmetic_signatures(operator.add), takes_null_and_error_elements=False
    ),
    # Subtraction, and negation with one operand.
    "-": ScalarFunction(
        "-",
        (
            *_arithmetic_signatures(operator.sub),
            Signature(_operand(INT), INT, _typed(int, operator.neg)),
            Signature(_operand(FLOAT), FLOAT, _typed(float, operator.neg)),
        ),
        takes_null_and_error_elements=False,
    ),
    "*": ScalarFunction(
        "*", _arithmetic_signatures(operator.mul), takes_null_and_error_elements=False
    ),
    # Two ints divide into a float, exactly rounded: `7 / 2` is `3.5`.
    "/": ScalarFunction(
        "/",
        (
            Signature(_operands(INT, INT), FLOAT, _typed(int, _apply_div)),
            Signature(_operands(FLOAT, FLOAT), FLOAT, _typed(float, _apply_div)),
        ),
        takes_null_and_error_elements=False,
    ),
    "//": ScalarFunction(
        "//",
        (Signature(_operands(INT, INT), INT, _typed(int, _apply_floordiv)),),
        takes_null_and_error_elements=False,
    ),
    # Floored, like `//`, so `a = (a // b) * b + a % b` holds for ints.
    "%": ScalarFunction(
        "%", _arithmetic_signatures(_apply_mod), takes_null_and_error_elements=False
    ),
    "=": ScalarFunction(
        "=", _equality_signatures(operator.eq), takes_null_and_error_elements=False
    ),
    "!=": ScalarFunction(
        "!=", _equality_signatures(operator.ne), takes_null_and_error_elements=False
    ),
    "<": ScalarFunction(
        "<", _comparison_signatures(operator.lt), takes_null_and_error_elements=False
    ),
    "<=": ScalarFunction(
        "<=", _comparison_signatures(operator.le), takes_null_and_error_elements=False
    ),
    ">": ScalarFunction(
        ">", _comparison_signatures(operator.gt), takes_null_and_error_elements=False
    ),
    ">=": ScalarFunction(
        ">=", _comparison_signatures(operator.ge), takes_null_and_error_elements=False
    ),
    "and": ScalarFunction(
        "and",
        (Signature(_operands(BOOL, BOOL), BOOL, _logical(deciding=False)),),
        takes_null_and_error_elements=True,
    ),
    "or": ScalarFunction(
        "or",
        (Signature(_operands(BOOL, BOOL), BOOL, _logical(deciding=True)),),
        takes_null_and_error_elements=True,
    ),
    "not": ScalarFunction(
        "not",
        (Signature(_operand(BOOL), BOOL, _typed(bool, operator.not_)),),
        takes_null_and_error_elements=False,
    ),
    "?": ScalarFunction(
        "?",
        (Signature(_operand(TYPE), TYPE, _typed(TypeValue, _optional)),),
        takes_null_and_error_elements=False,
    ),
    "list": ScalarFunction(
        "list",
        (Signature(_item(TYPE), TYPE, _typed(TypeValue, _list_of)),),
        takes_null_and_error_elements=False,
    ),
    "struct": ScalarFunction(
        "struct",
        (Signature(_fields(TYPE), TYPE, _typed(TypeValue, _struct_of)),),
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
) -> tuple[Signature[Aggregate, AggregateApply], ...]:
    """A list of ints gives an int, a list of floats a float; `fold_for`
    gives the fold for the Python class of the elements."""
    signatures: list[Signature[Aggregate, AggregateApply]] = []
    value_classes: tuple[tuple[PrimitiveType, type[int] | type[float]], ...] = (
        (INT, int),
        (FLOAT, float),
    )
    for element, value_class in value_classes:
        fold = _typed_fold(value_class, fold_for(value_class))
        signatures.append(Signature(_operand(element), element, fold))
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
        signatures=(Signature(_operand(FLOAT), FLOAT, _typed_fold(float, _apply_avg)),),
        optional_result=True,
        takes_error_elements=False,
    ),
    "any": ScalarAggregateFunction(
        "any",
        signatures=(Signature(_operand(BOOL), BOOL, _apply_any),),
        optional_result=False,
        takes_error_elements=True,
    ),
    "all": ScalarAggregateFunction(
        "all",
        signatures=(Signature(_operand(BOOL), BOOL, _apply_all),),
        optional_result=False,
        takes_error_elements=True,
    ),
    "group": GroupFunction("group"),
    "flatten": FlattenFunction("flatten"),
    "has_value": HasValueFunction("has_value"),
}

# What the LQP builder uses when given no function catalog.
FUNCTION_CATALOG = FunctionCatalog({**SCALAR_FUNCTIONS, **LIST_FUNCTIONS})
