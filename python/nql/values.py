from dataclasses import dataclass, field

from nql.types.element import PrimitiveType

type Scalar = int | float | str | bool
type Struct = dict[str, Value]
# `None` is null, the value an optional type adds.
type Value = Scalar | TypeValue | Struct | list[Value] | ErrorValue | None


@dataclass(frozen=True)
class ListKind:
    """The kind of a list type as a value: the type of its items."""

    item: "TypeValue"


@dataclass(frozen=True)
class StructKind:
    """The kind of a struct type as a value: its fields in order, each name
    once."""

    fields: tuple[tuple[str, "TypeValue"], ...]

    def __post_init__(self) -> None:
        names = [name for name, _ in self.fields]
        assert len(set(names)) == len(names), f"StructKind repeats a field name in {names}"


@dataclass(frozen=True)
class TypeValue:
    """A type as a value, the value of the name `int`, of `int?`, of
    `list(int)` or of `struct(a: int)`: its kind and whether a value of it
    may be null, as in `NqlType`, but without alignments, since a type
    written in a query belongs to no list. Its text is the type as a query writes it: `int`,
    `int?`, `list(int?)?`, `struct(a: int)`."""

    kind: PrimitiveType | ListKind | StructKind
    optional: bool = field(kw_only=True)

    def __str__(self) -> str:
        match self.kind:
            case PrimitiveType():
                text = self.kind.name
            case ListKind(item=item):
                text = f"list({item})"
            case StructKind(fields=fields):
                text = (
                    f"struct({', '.join(f'{name}: {field_type}' for name, field_type in fields)})"
                )
        return f"{text}?" if self.optional else text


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


type JsonValue = int | float | str | bool | dict[str, JsonValue] | list[JsonValue] | None


def to_json_value(value: Value) -> JsonValue:
    """`value` as a JSON value: a type as its text, `"int?"`. An error value has no
    JSON form; a query whose result holds one raises instead."""
    match value:
        case TypeValue():
            return str(value)
        case dict():
            return {name: to_json_value(item) for name, item in value.items()}
        case list():
            return [to_json_value(item) for item in value]
        case ErrorValue():
            raise AssertionError(f"an error value has no JSON form: {value.message}")
        case _:
            return value
