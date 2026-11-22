"""An executor that checks every node's value against the node's type."""

from nql.catalog import SchemaCatalog
from nql.exec.executor import Executor
from nql.planner import lqp
from nql.types import BoolType, FloatType, IntType, NqlType, StructType, TextType
from nql.values import SKIPPED, Value

__test__ = False


def conforms(value: Value, nql_type: NqlType, *, internal: bool = False) -> str | None:
    """Why `value` does not have type `nql_type`, or None if it does. Null
    may appear only where the type is optional. Inside a plan (`internal`),
    a value may also be SKIPPED anywhere: in a row a step skipped."""
    return _check(value, nql_type, 0, internal)


def _check(value: Value, nql_type: NqlType, level: int, internal: bool) -> str | None:
    if value is SKIPPED:
        return None if internal else "SKIPPED outside a plan"
    if value is None:
        return None if nql_type.optional[level] else f"null at level {level} of a non-optional"
    if level < len(nql_type.cardinality):
        if not isinstance(value, list):
            return f"expected a list at level {level}, got {value!r}"
        for item in value:
            problem = _check(item, nql_type, level + 1, internal)
            if problem is not None:
                return problem
        return None
    match nql_type.element:
        case StructType(fields=fields):
            if not isinstance(value, dict) or list(value) != [f.name for f in fields]:
                return f"expected struct with {[f.name for f in fields]}, got {value!r}"
            for field_def in fields:
                problem = _check(value[field_def.name], field_def.field_type, 0, internal)
                if problem is not None:
                    return f"{field_def.name}: {problem}"
            return None
        case IntType():
            ok = type(value) is int
        case FloatType():
            ok = type(value) is float
        case BoolType():
            ok = type(value) is bool
        case TextType():
            ok = type(value) is str
        case _:
            ok = True
    return None if ok else f"{value!r} is not a {type(nql_type.element).__name__}"


class CheckedExecutor(Executor):
    def __init__(self, catalog: SchemaCatalog) -> None:
        super().__init__(catalog)

    def _eval(self, node: lqp.LQPNode) -> Value:
        value = super()._eval(node)
        problem = conforms(value, node.output_type, internal=True)
        assert problem is None, f"{type(node).__name__}: {problem}"
        return value
