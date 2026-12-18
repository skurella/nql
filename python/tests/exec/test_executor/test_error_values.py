import pytest

from nql.catalog import SchemaCatalog
from nql.errors import ExecutionError
from nql.exec.executor import Executor
from nql.functions.kernels import ScalarApply, ScalarOp
from nql.functions.signatures import Signature
from nql.planner import lqp
from nql.planner.lqp.builder import Builder
from nql.planner.parser import Parser
from nql.types.default_catalog import INT
from nql.types.type import NqlType
from nql.values import ErrorValue, Value
from tests.catalogs import build_optional_catalog
from tests.exec.test_executor.raw_executor import RawExecutor
from tests.functions.signature_lookup import call_signature, positional


def _raise(_value: Value) -> Value:
    raise ExecutionError("raised directly")


@pytest.mark.parametrize("takes_null_and_error_elements", [False, True])
def test_an_operator_implementation_that_raises_gives_an_error_value(
    takes_null_and_error_elements: bool,
) -> None:
    int_type = NqlType(INT, optional=False)
    operand = lqp.LiteralNode(int_type, 1)
    raising_signature: Signature[ScalarOp, ScalarApply] = Signature(
        positional(operand=INT), INT, _raise
    )
    # Declaring the operator binds the signature to it.
    ScalarOp(
        "raise",
        (raising_signature,),
        takes_null_and_error_elements=takes_null_and_error_elements,
    )
    node = lqp.FunctionNode(int_type, call_signature((raising_signature,), int_type), (operand,))
    assert RawExecutor(SchemaCatalog()).raw_value(node) == ErrorValue("raised directly")


class _RaisingExecutor(Executor):
    """An executor with a bug: evaluating a node raises."""

    def _eval(self, node: lqp.LQPNode) -> Value:
        raise ExecutionError("raised directly")


def test_a_node_that_raises_is_an_assertion_failure() -> None:
    """A node must give an error value; one that raises ExecutionError
    instead would raise even where the result does not need its value."""
    node = lqp.LiteralNode(NqlType(INT, optional=False), 1)
    with pytest.raises(AssertionError, match="LiteralNode raised instead of giving an error value"):
        _RaisingExecutor(SchemaCatalog()).execute(node)


def test_coalesce_converting_a_huge_int_fails() -> None:
    catalog = build_optional_catalog()
    plan = Builder(catalog).build(Parser().parse(f"(mark + 0.5) ?? {10**400}"))
    with pytest.raises(ExecutionError, match="too large for a float"):
        Executor(catalog).execute(plan)
