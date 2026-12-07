"""The language's own functions and operators: `count`, `single`, `group`,
`flatten` and `has_value`, whose typing is about lists and presence, and
`and`, `or`, `not`, `any` and `all`, declared only on the language's
`bool`. `count`'s result is the default type catalog's `int`."""

import operator
from collections.abc import Callable

from nql.errors import ExecutionError
from nql.functions.declarations import (
    CountFunction,
    FlattenFunction,
    GroupFunction,
    HasValueFunction,
    ListFunction,
    ScalarAggregateFunction,
    SingleFunction,
)
from nql.functions.kernels import BinaryOp, UnaryOp, typed
from nql.functions.signatures import Signature
from nql.types.default_catalog import INT
from nql.types.element import BOOL
from nql.values import Value, error_among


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


BINARY_OPS: dict[str, BinaryOp] = {
    "and": BinaryOp(
        "and",
        (Signature((BOOL, BOOL), BOOL, _logical(deciding=False)),),
        takes_null_and_error_elements=True,
    ),
    "or": BinaryOp(
        "or",
        (Signature((BOOL, BOOL), BOOL, _logical(deciding=True)),),
        takes_null_and_error_elements=True,
    ),
}

UNARY_OPS: dict[str, UnaryOp] = {
    "not": UnaryOp(
        "not",
        (Signature((BOOL,), BOOL, typed(bool, operator.not_)),),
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
    "count": CountFunction(
        "count",
        result=INT,
        apply=_apply_count,
        takes_error_elements=True,
    ),
    "single": SingleFunction("single", apply=_apply_single, takes_error_elements=True),
    "any": ScalarAggregateFunction(
        "any",
        signatures=(Signature((BOOL,), BOOL, _apply_any),),
        optional_result=False,
        takes_error_elements=True,
    ),
    "all": ScalarAggregateFunction(
        "all",
        signatures=(Signature((BOOL,), BOOL, _apply_all),),
        optional_result=False,
        takes_error_elements=True,
    ),
    "group": GroupFunction("group"),
    "flatten": FlattenFunction("flatten"),
    "has_value": HasValueFunction("has_value"),
}
