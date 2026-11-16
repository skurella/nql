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
    """A query that annotated fails at run time, e.g. division by zero. The
    executor walks the LQP, not the query text, so the error carries no span."""
