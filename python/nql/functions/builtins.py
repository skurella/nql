"""The functions and operators of the default function catalog, in two kinds.

Declared per primitive type, for the default type catalog
(`nql/types/default_catalog.py`): the arithmetic and comparison operators,
`=` and `!=` (with their `bool` signature), unary `-`, and `sum`, `min`, `max`
and `avg`. Another type catalog would come with its own.

The language's own: `count`, `group`, `flatten` and `has_value`, whose typing
is about lists and presence, and `and`, `or`, `not`, `any` and `all`, declared
only on the language's `bool`."""

from collections.abc import Callable

from nql.errors import ExecutionError
from nql.functions.declarations import (
    CountFunction,
    DirectionFunction,
    FlattenFunction,
    GroupFunction,
    HasValueFunction,
    ListFunction,
    PrefixFunction,
    ScalarAggregateFunction,
    SingleFunction,
    SortFunction,
)
from nql.functions.kernels import (
    Aggregate,
    AggregateApply,
    BinaryApply,
    BinaryOp,
    UnaryOp,
    per_element,
)
from nql.functions.signatures import Signature
from nql.types import default_catalog
from nql.types.element import BOOL, PrimitiveType
from nql.values import Value, error_among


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
    """`and` (`deciding` false) or `or` (`deciding` true), pointwise, in
    SQL's three-valued logic: a side equal to `deciding` gives it whatever
    the other side is, even an error value; otherwise an error value on
    either side gives that error, and a null side gives null
    (docs/language/operators.md). A list that is an error value or null as a whole gives
    that, since its elements are unknown."""

    def wrapped(a: Value, b: Value) -> Value:
        if isinstance(a, list) and isinstance(b, list):
            return [wrapped(x, y) for x, y in zip(a, b, strict=True)]
        if a is deciding or b is deciding:
            return deciding
        if (error := error_among((a, b))) is not None:
            return error
        if a is None or b is None:
            return None
        assert type(a) is bool and type(b) is bool
        return not deciding

    return wrapped


def _int_float_mixes(
    result: PrimitiveType, apply: BinaryApply
) -> tuple[Signature[BinaryOp, BinaryApply], ...]:
    """(int, float) and (float, int), which implicit casts will replace
    (docs/directions/2026-12-05-type-catalog-and-casts.md): until then, `apply` gets
    the mixed pair and Python converts the int."""
    return (
        Signature((default_catalog.INT, default_catalog.FLOAT), result, apply),
        Signature((default_catalog.FLOAT, default_catalog.INT), result, apply),
    )


def _arithmetic_signatures(apply: BinaryApply) -> tuple[Signature[BinaryOp, BinaryApply], ...]:
    """Two ints give an int, two floats or an int/float mix a float."""
    return (
        Signature((default_catalog.INT, default_catalog.INT), default_catalog.INT, apply),
        Signature((default_catalog.FLOAT, default_catalog.FLOAT), default_catalog.FLOAT, apply),
        *_int_float_mixes(default_catalog.FLOAT, apply),
    )


def _comparison_signatures(apply: BinaryApply) -> tuple[Signature[BinaryOp, BinaryApply], ...]:
    """Two numbers, of the same type or mixed, give a bool."""
    return (
        Signature((default_catalog.INT, default_catalog.INT), BOOL, apply),
        Signature((default_catalog.FLOAT, default_catalog.FLOAT), BOOL, apply),
        *_int_float_mixes(BOOL, apply),
    )


def _equality_signatures(apply: BinaryApply) -> tuple[Signature[BinaryOp, BinaryApply], ...]:
    """Two numbers, of the same type or mixed, or two texts or two bools,
    give a bool."""
    return (
        Signature((default_catalog.INT, default_catalog.INT), BOOL, apply),
        Signature((default_catalog.FLOAT, default_catalog.FLOAT), BOOL, apply),
        Signature((default_catalog.TEXT, default_catalog.TEXT), BOOL, apply),
        Signature((BOOL, BOOL), BOOL, apply),
        *_int_float_mixes(BOOL, apply),
    )


_divide = per_element(_apply_div)

BINARY_OPS: dict[str, BinaryOp] = {
    "+": BinaryOp("+", _arithmetic_signatures(per_element(lambda a, b: a + b))),  # type: ignore[operator]
    "-": BinaryOp("-", _arithmetic_signatures(per_element(lambda a, b: a - b))),  # type: ignore[operator]
    "*": BinaryOp("*", _arithmetic_signatures(per_element(lambda a, b: a * b))),  # type: ignore[operator]
    # Two ints divide into a float: `7 / 2` is `3.5`.
    "/": BinaryOp(
        "/",
        (
            Signature((default_catalog.INT, default_catalog.INT), default_catalog.FLOAT, _divide),
            Signature(
                (default_catalog.FLOAT, default_catalog.FLOAT), default_catalog.FLOAT, _divide
            ),
            *_int_float_mixes(default_catalog.FLOAT, _divide),
        ),
    ),
    "//": BinaryOp(
        "//",
        (
            Signature(
                (default_catalog.INT, default_catalog.INT),
                default_catalog.INT,
                per_element(_apply_floordiv),
            ),
        ),
    ),
    # Floored, like `//`, so `a = (a // b) * b + a % b` holds for ints.
    "%": BinaryOp("%", _arithmetic_signatures(per_element(_apply_mod))),
    "=": BinaryOp("=", _equality_signatures(per_element(lambda a, b: a == b))),
    "!=": BinaryOp("!=", _equality_signatures(per_element(lambda a, b: a != b))),
    "<": BinaryOp("<", _comparison_signatures(per_element(lambda a, b: a < b))),  # type: ignore[operator]
    "<=": BinaryOp("<=", _comparison_signatures(per_element(lambda a, b: a <= b))),  # type: ignore[operator]
    ">": BinaryOp(">", _comparison_signatures(per_element(lambda a, b: a > b))),  # type: ignore[operator]
    ">=": BinaryOp(">=", _comparison_signatures(per_element(lambda a, b: a >= b))),  # type: ignore[operator]
    "and": BinaryOp("and", (Signature((BOOL, BOOL), BOOL, _logical(deciding=False)),)),
    "or": BinaryOp("or", (Signature((BOOL, BOOL), BOOL, _logical(deciding=True)),)),
}

_negate = per_element(lambda a: -a)  # type: ignore[operator]

UNARY_OPS: dict[str, UnaryOp] = {
    "-": UnaryOp(
        "-",
        (
            Signature((default_catalog.INT,), default_catalog.INT, _negate),
            Signature((default_catalog.FLOAT,), default_catalog.FLOAT, _negate),
        ),
    ),
    "not": UnaryOp("not", (Signature((BOOL,), BOOL, per_element(lambda a: not a)),)),
}


def _apply_count(values: list[Value]) -> Value:
    return len(values)


def _apply_single(values: list[Value]) -> Value:
    """The one element, whatever it is, an error value included."""
    if len(values) != 1:
        raise ExecutionError(f"single needs exactly one element, got {len(values)} elements")
    return values[0]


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
    apply: AggregateApply,
) -> tuple[Signature[Aggregate, AggregateApply], ...]:
    """A list of ints gives an int, a list of floats a float."""
    return (
        Signature((default_catalog.INT,), default_catalog.INT, apply),
        Signature((default_catalog.FLOAT,), default_catalog.FLOAT, apply),
    )


LIST_FUNCTIONS: dict[str, ListFunction] = {
    "count": CountFunction(
        "count",
        result=default_catalog.INT,
        apply=_apply_count,
        takes_error_elements=True,
    ),
    "single": SingleFunction("single", apply=_apply_single, takes_error_elements=True),
    "sum": ScalarAggregateFunction(
        "sum",
        signatures=_same_numeric_signatures(_apply_sum),
        optional_result=False,
        takes_error_elements=False,
    ),
    "min": ScalarAggregateFunction(
        "min",
        signatures=_same_numeric_signatures(_apply_min),
        optional_result=True,
        takes_error_elements=False,
    ),
    "max": ScalarAggregateFunction(
        "max",
        signatures=_same_numeric_signatures(_apply_max),
        optional_result=True,
        takes_error_elements=False,
    ),
    "avg": ScalarAggregateFunction(
        "avg",
        signatures=(
            Signature((default_catalog.FLOAT,), default_catalog.FLOAT, _apply_avg),
            # A list of ints, which implicit casts will replace: until then,
            # `_apply_avg` adds the ints into a float.
            Signature((default_catalog.INT,), default_catalog.FLOAT, _apply_avg),
        ),
        optional_result=True,
        takes_error_elements=False,
    ),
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
    "sort": SortFunction("sort"),
    "prefix": PrefixFunction("prefix"),
    "asc": DirectionFunction("asc", descending=False),
    "desc": DirectionFunction("desc", descending=True),
}
