from nql.span import Span


class NqlError(Exception):
    def __init__(self, message: str, span: Span) -> None:
        super().__init__(message)
        self.span = span


class ParseError(NqlError):
    pass


class AnnotationError(NqlError):
    pass


class ExecutionError(Exception):
    """A query whose LQP was built fails at run time, e.g. division by zero. It
    carries no span: the executor does not yet know which query text an LQP
    node came from."""
