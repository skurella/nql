"""An executor that checks every node's value against the node's type."""

from typing import assert_never

from nql.exec.executor import Executor
from nql.planner import lqp
from nql.types import (
    BoolType,
    FloatType,
    IntType,
    NqlType,
    StructType,
    TextType,
    TimestampType,
    is_optional_at,
)
from nql.values import ErrorValue, Value

__test__ = False


def conforms(value: Value, nql_type: NqlType) -> str | None:
    """Why `value` does not have type `nql_type`, or None if it does. Null
    may appear only where the type is optional; an error value may appear
    anywhere."""
    return _check(value, nql_type, 0)


def _check(value: Value, nql_type: NqlType, level: int) -> str | None:
    if isinstance(value, ErrorValue):
        return None
    if value is None:
        if is_optional_at(nql_type, level):
            return None
        return f"null at level {level} of a non-optional"
    if level < len(nql_type.cardinality):
        if not isinstance(value, list):
            return f"expected a list at level {level}, got {value!r}"
        for item in value:
            problem = _check(item, nql_type, level + 1)
            if problem is not None:
                return problem
        return None
    match nql_type.element:
        case StructType(fields=fields):
            if not isinstance(value, dict) or list(value) != [f.name for f in fields]:
                return f"expected struct with {[f.name for f in fields]}, got {value!r}"
            for field_def in fields:
                problem = _check(value[field_def.name], field_def.field_type, 0)
                if problem is not None:
                    return f"{field_def.name}: {problem}"
            return None
        case IntType():
            ok = type(value) is int
        case FloatType():
            ok = type(value) is float
        case BoolType():
            ok = type(value) is bool
        case TextType() | TimestampType():
            ok = type(value) is str
        case _:
            assert_never(nql_type.element)
    return None if ok else f"{value!r} is not a {type(nql_type.element).__name__}"


class TypeCheckedExecutor(Executor):
    """Checks the value of every node it evaluates against the node's type."""

    def _eval(self, node: lqp.LQPNode) -> Value:
        value = super()._eval(node)
        problem = conforms(value, node.output_type)
        assert problem is None, f"{type(node).__name__}: {problem}"
        return value
