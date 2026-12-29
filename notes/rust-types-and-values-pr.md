# PR description: Types and values in Rust (base `rust-port`)

NQL's types and values in the Rust core, in `rust/crates/nql/src/types/`. Nothing uses them yet: the catalog interfaces and the plan's nodes come next.

| Module | Holds |
| --- | --- |
| `alignment.rs` | An alignment and its origin. Two alignments are equal when they are one object. |
| `cardinality.rs` | An axis, and a cardinality as a list of axes. |
| `nql_type.rs` | A type: a primitive, a struct or a list, optional or not. Reading its cardinality and element, comparing and composing types. |
| `type_text.rs` | A type as text, `int? @ (A?,)`. |
| `value.rs` | Values, types as values and error values, and `conforms`, which checks a value against a type. |

## How it differs from Python

- A present value of a primitive type is a `Scalar`, one case of `Value`, so what holds a literal cannot hold a null or a list.
- A struct value holds its fields' values in the order of its type, without their names.
- A clone of a type or a value shares what is nested in it. NQL repeats nested values, so a type can double at each step of a query (`x | {a: it, b: it} | {a: it, b: it}`), and copying it would take exponential time.
- `bool` and `type` are cases of `PrimitiveType`, beside the primitives a type catalog declares, whose names cannot be the language's.
- Rust's `==` on values is exact: floats are equal when their bits are. It is not the language's `=`.
- `types/walk.py` has no counterpart: each traversal is a short recursive `match`.

The plan page is corrected where `main` has changed types since it was written, and its row "Types and catalog interfaces" becomes two: "Types and values" and "Catalog interfaces".

## Testing

Beside the unit tests, every function was compared with Python's on 60,000 random types and values, with no difference; after nested types became shared, 20,000 were compared again. Among the inputs were shared and repeated alignments, empty structs and lists, and depths out of range. The comparison is not committed.

Cost was measured on types that double at each step, wide structs and long lists, for each function and for whole queries on a spike of the full pipeline. Cloning, reading and wrapping a type stay under 1 µs at 64 doubling steps. Functions that walk or rebuild a whole type, such as `common_type`, are still exponential in such steps, as in Python.
