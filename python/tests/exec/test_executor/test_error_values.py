import pytest

from nql.catalog import SchemaCatalog
from nql.errors import ExecutionError
from nql.exec.executor import Executor
from nql.functions.kernels import UnaryOp
from nql.planner import lqp
from nql.types import IntType, NqlType
from nql.values import Value


def _raise(_value: Value) -> Value:
    raise ExecutionError("raised directly")


def test_kernel_that_raises_is_an_assertion_failure() -> None:
    """A kernel must give an error value; one that raises ExecutionError
    instead would raise even where the result does not need its value."""
    int_type = NqlType(IntType(), (), optional=False)
    operand = lqp.LiteralNode(int_type, 1)
    raising = UnaryOp("raise", lambda element: element, _raise)
    node = lqp.UnaryExprNode(int_type, raising, operand)
    with pytest.raises(AssertionError, match="raised instead of giving an error value"):
        Executor(SchemaCatalog()).execute(node)
