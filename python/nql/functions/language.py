"""The operators the grammar spells as keywords, `and`, `or` and `not`, on
the language's `bool`. They are the only functions the language itself
needs; every other function and operator is a function catalog's
(`nql/functions/default_catalog.py`)."""

import operator
from collections.abc import Callable

from nql.functions.kernels import BinaryOp, UnaryOp, typed
from nql.functions.signatures import Signature
from nql.types.element import BOOL
from nql.values import Value, error_among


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


BINARY_OPS: dict[str, BinaryOp] = {
    "and": BinaryOp("and", (Signature((BOOL, BOOL), BOOL, _logical(deciding=False)),)),
    "or": BinaryOp("or", (Signature((BOOL, BOOL), BOOL, _logical(deciding=True)),)),
}

UNARY_OPS: dict[str, UnaryOp] = {
    "not": UnaryOp("not", (Signature((BOOL,), BOOL, typed(bool, operator.not_)),)),
}
