from typing import Final


class Skipped:
    """The value, inside the body of a projection or filter, in a row where
    it skipped a null input: the body is not evaluated there (docs/types.md).
    Every node passes it through without computing; the RestoreNullNode
    over the body turns it back into null, so it never leaves the plan."""

    _instance: "Skipped | None" = None

    def __new__(cls) -> "Skipped":
        if cls._instance is None:
            cls._instance = super().__new__(cls)
        return cls._instance

    def __repr__(self) -> str:
        return "SKIPPED"


SKIPPED: Final = Skipped()

type Scalar = int | float | str | bool
type Struct = dict[str, Value]
# `None` is null, the value an optional type adds.
type Value = Scalar | Struct | list[Value] | None | Skipped


def is_missing(*values: Value) -> bool:
    """Whether one of `values` is null or skipped."""
    return any(value is None or value is SKIPPED for value in values)


def missing_of(*values: Value) -> Value:
    """What a computation over `values`, one of which is missing, gives:
    SKIPPED if one is skipped, otherwise null."""
    assert is_missing(*values)
    return SKIPPED if any(value is SKIPPED for value in values) else None
