type Scalar = int | float | str | bool
type Struct = dict[str, Value]
# `None` is null, the value an optional type adds.
type Value = Scalar | Struct | list[Value] | None
