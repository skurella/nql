# Plan: PR "Types and values" of the Rust port

Into `rust-port`. Ports `python/nql/types/{element,cardinality,type,alignments}.py`,
`TypeFormatter` of `python/nql/planner/lqp/format.py`, and `python/nql/values.py`.
The owner decided to have two PRs for the row: this one, then "Catalog interfaces".

Decided by the owner (the plan page): types are compared as they are, without
interning; values are row-major; a struct value holds its fields' values in
the order of its type; ints are 64-bit; machine representations are a closed set.
Everything else here is this plan's choice.

## Files, in `rust/crates/nql/src/types/`

`mod.rs` declares the modules and says what each holds; nothing else.

### `alignment.rs`

- `enum Minted { Rows, Groups, Value, Literal, Picked }`.
- `enum Origin { CatalogEntry(String), Minted(Minted) }`: the entry is a dotted path.
- `struct Alignment(Arc<Origin>)`, `Clone`. `Alignment::new(origin)` gives a new
  alignment; `origin()` reads it. `PartialEq`, `Eq` and `Hash` are by the
  pointer (`Arc::ptr_eq`): the one place that decides what makes two
  alignments the same. A clone is the same alignment.

### `cardinality.rs`

- `struct Axis { alignment, optional: bool }`, `type Cardinality = Vec<Axis>`.
  Functions take `&[Axis]`. Python's `same_axis` and `same_cardinality` are
  `==`: every caller outside `type.py` compares exactly.
- `has_alignment(&[Axis], &Alignment) -> bool`.

### `nql_type.rs`

- `struct PrimitiveType` with a private `Arc<str>` name: `new(name)`, `name()`,
  and the language's two, `PrimitiveType::bool()` and `PrimitiveType::type_type()`.
  Equal when the names are.
- `struct FieldDef { name: String, field_type: NqlType }`,
  `struct StructType { fields: Vec<FieldDef> }` with
  `field_index(name) -> Option<usize>`: a field read is an index.
- `struct ListType { alignment: Alignment, item: Box<NqlType> }`.
- `enum Kind { Primitive(PrimitiveType), Struct(StructType), List(ListType) }`.
- `struct NqlType { kind: Kind, optional: bool }`.
- `enum ElementKind<'a> { Primitive(&'a PrimitiveType), Struct(&'a StructType) }`:
  what is under all of a type's outer list levels (Python's `ElementType`),
  so that a `match` on it has no list case.

All derive `Clone, Debug, PartialEq, Eq`. `==` compares alignments and `?`
at every level. Methods of `NqlType`, named as in Python:

- Axis view: `cardinality()`, `element()`, `element_kind()`, `struct_element()`,
  `strip(depth) -> &NqlType`, `wrap(self, &[Axis]) -> NqlType`.
- Comparing: `same_apart_from_alignments(&other)`. The comparison without
  alignments and `?` is private to `common_type`, its only user.
- `common_type(&[&NqlType], Minted) -> Option<NqlType>`, a function.
- `effective_field_type(field_type, struct_type)`,
  `relative_field_type(value_type, struct_cardinality)`, functions.
- `is_optional_at(depth)`, `outermost_optional_depth(depth) -> Option<usize>`,
  `present_at(depth)`, `optional_at(depth)`.
- `alignments()`, `first_lists()`, `with_fresh_first_lists(Minted)`
  (Python's `alignments.py`).

Python's `walk.py` is not ported: a traversal is a `match` that recurses, which
in Rust is shorter than the callbacks. Its `rewrite` has one user,
`with_fresh_first_lists`.

An internal error panics, as Python's asserts do: `strip` past the last list,
`struct_element` of a primitive, `relative_field_type` of a value that does
not start with the struct's cardinality.

### `type_text.rs`

`struct TypeFormatter`: names alignments A, B, … Z, AA in the order it first
sees them, and keeps the names for its life. `format(&mut self, &NqlType)`,
`alignment_names(&mut self, &[Axis]) -> Vec<String>`. A type's own axes are
named before its fields'. Same text as Python's. It holds the alignments it
named, so no pointer is reused while it lives.

### `value.rs`

- `enum Value { Null, Bool(bool), Int(i64), Float(f64), Text(Arc<str>), Type(TypeValue), Struct(Vec<Value>), List(Vec<Value>), Error(ErrorValue) }`.
  A struct value has no field names; its type has them. `PartialEq` compares
  floats as IEEE does (NaN is not itself, `0.0 == -0.0`), so it is not
  what `group` or the conformance comparison use.
- `struct TypeValue { kind: TypeValueKind, optional: bool }`,
  `enum TypeValueKind { Primitive(PrimitiveType), List(Box<TypeValue>) }`. `Display`
  gives the type as a query writes it, `list(int?)?`. It has no alignments.
- `struct ErrorValue { message: Arc<str> }`.
- `enum Representation { Bool, Int, Float, Text, Type }`: how the value of a
  primitive is held. The core fixes `bool`'s and `type`'s; a type catalog
  gives each of its own primitives one (next PR).
- `error_among(&[Value])`, `Value::first_error()`, both `Option<&ErrorValue>`.
- `conforms(&Value, &NqlType, representation: &dyn Fn(&PrimitiveType) -> Representation) -> Result<(), String>`,
  from `python/tests/type_checked_executor.py`: null only where the type is
  optional, an error value anywhere, as many struct values as fields, each
  primitive in its representation. `representation` is asked only for
  primitives other than `bool` and `type`. The Standard types row checks
  every corpus catalog with it, and the executor's tests every node.

Not here: a value as JSON needs its type for the field names and belongs to
the Executor row. A literal's text belongs to the LQP nodes row. `cast_to`,
`type_syntax` and `first_error`'s depth limit (#192) come with a catch-up.

## Docs

- `rust/crates/nql/src/lib.rs`: the core knows the types `bool` and `type`.
- `docs/directions/2026-12-09-rust-port.md`:
  - K3: a type is a primitive, a struct or a list, optional or not; list types
    nest; the cardinality is read from the type; field types exclude the
    struct's list levels.
  - K10: scalar functions, the operators among them, and aggregates are
    declared by signatures.
  - "The core knows no type but `bool`": `bool` and `type`.
  - Machine representations: add a type (as a value).
  - Kernels, "Python today": an implementation takes one untyped element per
    argument, each signature its own, and the executor walks the lists.
  - The function catalog bullet: scalar functions, called by symbol or name.
  - Delivery: the row becomes "Types and values" and "Catalog interfaces", with
    the "After" column and the diagram to match.

## Tests

In a `#[cfg(test)] mod tests` per module, without features, on primitives the
tests name themselves. Each Python test of these modules has its counterpart
(`test_type.py`, `test_alignments.py`, the comparisons of `test_cardinality.py`,
`test_values.py`), plus: type text (nested struct, optional at each level, a
repeated alignment, the 27th name), `conforms` with each kind of mismatch and
an empty list, `first_error` in field order.

Before the PR, a throwaway comparison: random types in Python and Rust, each
function's output compared as text.

## Conformance

Adds no stage: the type of a query needs the builder.
