type Scalar = int | float | str | bool
type Struct = dict[str, Value]
type Value = Scalar | Struct | list[Value]
