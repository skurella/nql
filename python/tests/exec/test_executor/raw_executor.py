"""An executor that gives a node's value with its error values, for tests of
what a node gives in each row."""

from nql.exec.executor import Executor
from nql.planner import lqp
from nql.values import Value

__test__ = False


class RawExecutor(Executor):
    """Gives a node's value with its error values, without raising."""

    def raw_value(self, node: lqp.LQPNode) -> Value:
        return self._value(node)
