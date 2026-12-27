from nql.span import Span
from nql.types.cardinality import Cardinality


class NqlError(Exception):
    def __init__(self, message: str, span: Span) -> None:
        super().__init__(message)
        self.span = span


class ParseError(NqlError):
    pass


class AnnotationError(NqlError):
    pass


class UnsupportedError(AnnotationError):
    """A query the language allows but this implementation does not support
    yet."""


class ExecutionError(Exception):
    """A query whose LQP was built fails at run time, e.g. division by zero. It
    carries no span: the executor does not yet know which query text an LQP
    node came from."""


class NotConstantError(Exception):
    """An expression whose value must be known while the plan is built depends
    on data. The planner reports it as an `AnnotationError`."""


class ReadsDataError(NotConstantError):
    """The expression reads a table."""


class ReadsRowError(NotConstantError):
    """The expression reads a row of the enclosing context `K`."""


def singleton_message(construct: str, context: Cardinality) -> str:
    """The error of a `group` whose input is not longer than the
    enclosing context `context`; inside a row, a value at exactly the context
    is one value per row."""
    message = f"{construct} requires a non-singleton input"
    if context:
        message += "; this is a single value per enclosing row"
    return message
