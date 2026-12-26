"""The catalog of functions the LQP builder resolves calls and operators
in."""

from nql.functions.declarations import Function


class FunctionCatalog:
    """The functions a query may call: by name, or, for an operator, by its
    symbol or keyword (`+`, `and`). One table holds both: `-` is one scalar
    function, whose signatures have one parameter (negation) or two
    (subtraction)."""

    def __init__(self, functions: dict[str, Function]) -> None:
        self._functions = dict(functions)

    def function(self, name: str) -> Function | None:
        """The function called `name`, or None: a query may name any
        function, and a catalog need not declare every operator."""
        return self._functions.get(name)
