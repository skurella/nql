import pytest

from nql.catalog import SchemaCatalog
from nql.errors import ExecutionError
from nql.exec.executor import Executor
from nql.functions.kernels import UnaryApply, UnaryOp
from nql.functions.signatures import Signature
from nql.planner import lqp
from nql.planner.lqp.builder import Builder
from nql.planner.parser import Parser
from nql.types.default_catalog import INT
from nql.types.type import NqlType
from nql.values import Value
from tests.catalogs import build_optional_catalog


def _raise(_value: Value) -> Value:
    raise ExecutionError("raised directly")


def test_kernel_that_raises_is_an_assertion_failure() -> None:
    """A kernel must give an error value; one that raises ExecutionError
    instead would raise even where the result does not need its value."""
    int_type = NqlType(INT, (), optional=False)
    operand = lqp.LiteralNode(int_type, 1)
    raising_signature: Signature[UnaryOp, UnaryApply] = Signature((INT,), INT, _raise)
    # Declaring the operator binds the signature to it.
    UnaryOp("raise", (raising_signature,))
    node = lqp.UnaryExprNode(int_type, raising_signature, operand)
    with pytest.raises(AssertionError, match="raised instead of giving an error value"):
        Executor(SchemaCatalog()).execute(node)


def test_coalesce_converting_a_huge_int_fails() -> None:
    catalog = build_optional_catalog()
    plan = Builder(catalog).build(Parser().parse(f"(mark + 0.5) ?? {10**400}"))
    with pytest.raises(ExecutionError, match="too large for a float"):
        Executor(catalog).execute(plan)
