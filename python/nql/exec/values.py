from nql.type_syntax import TypeValue

type Scalar = int | float | str | bool
type Struct = dict[str, Value]
# A type used as a value stays structured at runtime (a `TypeValue`) so type
# operations can be structural; it renders to its canonical NQL string only at
# the JSON boundary (see `nql/exec/serialize.py`).
type Value = Scalar | Struct | list[Value] | TypeValue
