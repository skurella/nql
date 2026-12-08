from dataclasses import dataclass

type Scalar = int | float | str | bool
type Struct = dict[str, Value]
# `None` is null, the value an optional type adds.
type Value = Scalar | Struct | list[Value] | ErrorValue | None


@dataclass(frozen=True)
class ErrorValue:
    """What a kernel gives where its computation fails, e.g. a division by
    zero. Nodes pass it along like any value; it becomes the query's
    ExecutionError only if the query's result holds it, so an error the
    result does not need is never raised (docs/language/error-propagation.md)."""

    message: str


def error_among(values: tuple[Value, ...] | list[Value]) -> ErrorValue | None:
    """The first of `values` that is itself an error value, not looking
    inside structs or lists."""
    for value in values:
        if isinstance(value, ErrorValue):
            return value
    return None


def first_error(value: Value) -> ErrorValue | None:
    """The first ErrorValue in `value`, walking struct fields and list
    elements in order, or None if it holds none."""
    match value:
        case ErrorValue():
            return value
        case dict():
            items: list[Value] = list(value.values())
        case list():
            items = value
        case _:
            return None
    for item in items:
        if (error := first_error(item)) is not None:
            return error
    return None
