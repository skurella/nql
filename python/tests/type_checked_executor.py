"""An executor that checks every node's value against the node's type."""

from nql.exec.executor import Executor
from nql.planner import lqp
from nql.types.default_catalog import FLOAT, INT, TEXT, TIMESTAMP
from nql.types.element import BOOL, TYPE, PrimitiveType, StructType
from nql.types.type import NqlType, cardinality_of, element_kind, is_optional_at
from nql.values import ErrorValue, TypeValue, Value

__test__ = False

# The Python class of each primitive's values; a timestamp is ISO text.
_VALUE_CLASSES: dict[PrimitiveType, type] = {
    INT: int,
    FLOAT: float,
    BOOL: bool,
    TEXT: str,
    TIMESTAMP: str,
    TYPE: TypeValue,
}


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
    if level < len(cardinality_of(nql_type)):
        if not isinstance(value, list):
            return f"expected a list at level {level}, got {value!r}"
        for item in value:
            problem = _check(item, nql_type, level + 1)
            if problem is not None:
                return problem
        return None
    match element_kind(nql_type):
        case StructType(fields=fields):
            if not isinstance(value, dict) or list(value) != [f.name for f in fields]:
                return f"expected struct with {[f.name for f in fields]}, got {value!r}"
            for field_def in fields:
                problem = _check(value[field_def.name], field_def.field_type, 0)
                if problem is not None:
                    return f"{field_def.name}: {problem}"
            return None
        case PrimitiveType(name=name) as primitive:
            if type(value) is not _VALUE_CLASSES[primitive]:
                return f"{value!r} is not a {name}"
            return None


class TypeCheckedExecutor(Executor):
    """Checks the value of every node it evaluates against the node's type."""

    def _eval(self, node: lqp.LQPNode) -> Value:
        value = super()._eval(node)
        problem = conforms(value, node.output_type)
        assert problem is None, f"{type(node).__name__}: {problem}"
        return value
