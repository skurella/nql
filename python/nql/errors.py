from nql.span import Span


class NqlError(Exception):
    def __init__(self, message: str, span: Span) -> None:
        super().__init__(message)
        self.span = span


class ParseError(NqlError):
    pass


class AnnotationError(NqlError):
    pass
