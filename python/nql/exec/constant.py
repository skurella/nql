"""The value of a constant expression, for the planner: found by executing its
LQP while the plan around it is still being built."""

from nql.catalog import SchemaCatalog
from nql.errors import ReadsDataError, ReadsRowError
from nql.exec.executor import Executor
from nql.planner import lqp
from nql.values import ErrorValue, Value


def constant_value(
    node: lqp.LQPNode, *, context_inputs: frozenset[lqp.LQPNode], depth: int
) -> Value:
    """The one value that `node` has in every row of its enclosing context
    `K`, which has `depth` axes and whose rows are read from `context_inputs`.
    Raises `NotConstantError` when `node` reads data or a row of `K`, and
    `ExecutionError` when its value holds an error value."""
    value = _ConstantExecutor(context_inputs).execute(node)

    # `K` was executed as one row: unwrap its levels.
    for _ in range(depth):
        assert isinstance(value, list)
        (value,) = value
    return value


class _ConstantExecutor(Executor):
    """Executes a node without the query's data: reading a table or one of
    `context_inputs` raises. A lift reads only its donor's lengths, so a donor
    that reads a row of `K` is taken to have one element at each level. Any
    other node that reads such a donor raises."""

    def __init__(self, context_inputs: frozenset[lqp.LQPNode]) -> None:
        super().__init__(SchemaCatalog())
        self._context_inputs = context_inputs

    def _eval(self, node: lqp.LQPNode) -> Value:
        if node in self._context_inputs:
            raise ReadsRowError
        match node:
            case lqp.ScanNode():
                raise ReadsDataError
            case _:
                return super()._eval(node)

    def _donor_value(self, node: lqp.LiftNode) -> Value:
        try:
            return super()._donor_value(node)
        except ReadsRowError:
            one_row: Value = ErrorValue("a lift read its donor's element")
            for _ in range(node.depth):
                one_row = [one_row]
            return one_row
