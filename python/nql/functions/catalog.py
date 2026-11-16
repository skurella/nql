"""The catalog of functions and operators the annotator resolves names and
symbols in."""

from nql.functions.builtins import AGGREGATE_FUNCTIONS, BINARY_OPS, UNARY_OPS
from nql.functions.declarations import AggregateFunction, BinaryOp, UnaryOp


class FunctionCatalog:
    """The functions and operators a query may use. Calls are looked up by
    name, operators by symbol, separately for binary and unary operators
    (`-` is both), so a function name never collides with an operator."""

    def __init__(
        self,
        functions: dict[str, AggregateFunction],
        binary_operators: dict[str, BinaryOp],
        unary_operators: dict[str, UnaryOp],
    ) -> None:
        self._functions = dict(functions)
        self._binary_operators = dict(binary_operators)
        self._unary_operators = dict(unary_operators)

    def function(self, name: str) -> AggregateFunction | None:
        """The function called `name`, or None: a query may name any function."""
        return self._functions.get(name)

    def binary_operator(self, symbol: str) -> BinaryOp:
        """The operator for `symbol`, which the grammar guarantees exists."""
        return self._binary_operators[symbol]

    def unary_operator(self, symbol: str) -> UnaryOp:
        """The operator for `symbol`, which the grammar guarantees exists."""
        return self._unary_operators[symbol]


def builtin_functions() -> FunctionCatalog:
    """The catalog of the built-in functions and operators."""
    return FunctionCatalog(AGGREGATE_FUNCTIONS, BINARY_OPS, UNARY_OPS)
