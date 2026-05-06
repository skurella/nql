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
    """Raised when runtime data fails an assertion the static type system
    couldn't make on its own — e.g. a dyn cast hits a Python value of the
    wrong shape."""

    pass
