import functools
from typing import assert_never

from nql.catalog import SchemaCatalog
from nql.exec.values import Value
from nql.planner import lqp


def _field(row: Value, name: str) -> Value:
    assert isinstance(row, dict)
    return row[name]


class Executor:
    """Memoizes node values, so any LQP node shared between multiple
    parents (a sibling-ref direct edge, or a FieldAccessNode shared
    across uses within a projection) is evaluated once."""

    def __init__(self, catalog: SchemaCatalog) -> None:
        self._catalog = catalog

    @functools.cache  # noqa: B019  -- Executor is query-scoped; leak is bounded.
    def execute(self, node: lqp.LQPNode) -> Value:
        return self._eval(node)

    def _eval(self, node: lqp.LQPNode) -> Value:
        match node:
            case lqp.LiteralNode(value=value):
                return value
            case lqp.ScanNode(key=key):
                return self._catalog.get_value(key)
            case lqp.ProjectionNode(fields=fields, input=input_node):
                if input_node is None:
                    return {name: self.execute(child) for name, child in fields}
                input_value = self.execute(input_node)
                assert isinstance(input_value, list)
                columns: dict[str, list[Value]] = {}
                for name, child in fields:
                    column = self.execute(child)
                    assert isinstance(column, list)
                    columns[name] = column
                n = len(input_value)
                return [{name: col[i] for name, col in columns.items()} for i in range(n)]
            case lqp.FieldAccessNode(producer=producer, field_name=field_name):
                value = self.execute(producer)
                if isinstance(value, list):
                    return [_field(row, field_name) for row in value]
                assert isinstance(value, dict)
                return value[field_name]
            case lqp.BinaryExprNode(op=operator, left=left, right=right):
                return operator.apply(self.execute(left), self.execute(right))
            case lqp.UnaryExprNode(op=operator, operand=operand):
                return operator.apply(self.execute(operand))
            case _:
                assert_never(node)
