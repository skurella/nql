# Plan: PR "Types and values" of the Rust port

Into `rust-port`. Ports `python/nql/types/{element,cardinality,type,alignments}.py`,
`TypeFormatter` of `python/nql/planner/lqp/format.py`, and `python/nql/values.py`.
The owner decided to have two PRs for the row: this one, then "Catalog interfaces".

Decided by the owner (the plan page): types are compared as they are, without
interning; values are row-major; a struct value holds its fields' values in
the order of its type; ints are 64-bit; machine representations are a closed set.
Everything else here is this plan's choice.

## Review

Round 1 (Fable) wrote the types as throwaway code: they compiled and gave
Python's text. Its findings were about values, all taken: a `Scalar`, exact
`==`, shared lists, and the language's primitives as variants. Round 2 tried
the values, with typed kernels and a type catalog over them, and found nothing
substantive; its minor points are taken.

## Files, in `rust/crates/nql/src/types/`

`mod.rs` declares the modules and says what each holds; nothing else.

### `alignment.rs`

- `enum Minted { Rows, Groups, Value, Literal, Picked }`.
- `enum Origin { CatalogEntry(String), Minted(Minted) }`: the entry is a dotted path.
- `struct Alignment(Arc<Origin>)`, `Clone`. `Alignment::new(origin)` gives a new
  alignment; `origin()` reads it. `PartialEq`, `Eq` and `Hash` are by the
  pointer (`Arc::ptr_eq`): the one place that decides what makes two
  alignments the same. A clone is the same alignment. `Debug` prints the
  pointer with the origin, so two alignments of one entry read differently.
  Nothing iterates a map keyed by alignments: its order follows addresses.

### `cardinality.rs`

- `struct Axis { alignment, optional: bool }`, `type Cardinality = Vec<Axis>`.
  Functions take `&[Axis]`. Python's `same_axis` and `same_cardinality` are
  `==`: every caller outside `type.py` compares exactly. That a cardinality
  starts with another is the slice's `starts_with`.
- `has_alignment(&[Axis], &Alignment) -> bool`.

### `nql_type.rs`

- `enum PrimitiveType { Bool, Type, Catalog(CatalogPrimitive) }` with `name()`: the
  language's two, and one a type catalog declares. `from_name(name)` gives the
  one of that name, for a reader of written types.
- `struct CatalogPrimitive` with a private `Arc<str>` name: `new(name)`, `name()`.
  `new` panics on the language's own names, `bool`, `type`, `struct` and `list`
  (Python's `RESERVED_NAMES`), so no primitive has two forms. Both are also `Hash`.
- `struct FieldDef { name: String, field_type: NqlType }`,
  `struct StructType { fields: Vec<FieldDef> }` with
  `field_index(name) -> Option<usize>`, since a field read is an index, and
  `field(name) -> Option<&FieldDef>`.
- `struct ListType { alignment: Alignment, item: Box<NqlType> }`.
- `enum Kind { Primitive(PrimitiveType), Struct(StructType), List(ListType) }`.
- `struct NqlType { kind: Kind, optional: bool }`.
- `enum ElementKind<'a> { Primitive(&'a PrimitiveType), Struct(&'a StructType) }`:
  what is under all of a type's outer list levels (Python's `ElementType`),
  so that a `match` on it has no list case. `to_kind()` gives it as a `Kind`,
  to build a type from.

All derive `Clone, Debug, PartialEq, Eq`. `==` compares alignments and `?`
at every level. Methods of `NqlType`, named as in Python:

- Axis view: `cardinality()`, `element()`, `element_kind()`, `struct_element()`,
  `strip(depth) -> &NqlType`, `wrap(self, &[Axis]) -> NqlType`. `depth()` counts
  the outer list levels without building the cardinality; Python writes
  `len(cardinality_of(t))`.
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

- `enum Scalar { Bool(bool), Int(i64), Float(f64), Text(Arc<str>), Type(TypeValue) }`: a
  value of a primitive type, present. A literal node and a type catalog's
  `literal` hold one, so neither has to rule out a null, a list or an error.
  Python's `Scalar` lacks the type value, which its literal node adds.
- `enum Value { Null, Scalar(Scalar), Struct(Arc<[Value]>), List(Arc<[Value]>), Error(ErrorValue) }`,
  with `From<Scalar>`. A struct value has no field names; its type has them.
  Lists and structs are shared, as text is: reading a list field per row, or
  repeating a list over a donor's rows, copies a pointer.
- `==` on both is exact: floats are equal when their bits are, so a test sees
  NaN equal to itself and `-0.0` apart from `0.0`. Both are `Eq`; neither is
  `Hash`, which would invite using this comparison for `group`'s keys. It is not the language's `=`
  (a kernel on `f64`), nor `group`'s comparison of keys (the Executor row).
- `struct TypeValue { kind: TypeValueKind, optional: bool }`,
  `enum TypeValueKind { Primitive(PrimitiveType), List(Box<TypeValue>) }`. `Display`
  gives the type as a query writes it, `list(int?)?`. It has no alignments.
- `struct ErrorValue { message: Arc<str> }`.
- `enum Representation { Bool, Int, Float, Text, Type }`: how the values of a
  primitive are held, one per variant of `Scalar`; `Scalar::representation()`.
  The core fixes `bool`'s and `type`'s; a type catalog gives each of its own
  primitives one (next PR).
- `error_among(&[Value])`, `Value::first_error()`, both `Option<&ErrorValue>`.
- `conforms(&Value, &NqlType, representation: &dyn Fn(&CatalogPrimitive) -> Representation) -> Result<(), String>`,
  from `python/tests/type_checked_executor.py`: null only where the type is
  optional, an error value anywhere, as many struct values as fields, each
  scalar in its primitive's representation. The Standard types row checks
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
  - "The core knows no type but `bool`": `bool` and `type`.
  - Machine representations: add a type (as a value).
  - Delivery: the row becomes "Types and values" (after nothing) and "Catalog
    interfaces" (after Types and values). "LQP nodes and plan text" and
    "Standard types, operators and aggregates" come after Catalog interfaces,
    since nodes hold signatures and conversions. The diagram and the sentence
    on the two tracks to match.
- K10, the "Kernels" row and the function catalog bullet are about functions:
  the Catalog interfaces PR corrects them.

## Tests

In a `#[cfg(test)] mod tests` per module, without features, on primitives the
tests name themselves. The tests of `test_type.py`, `test_alignments.py`, the
comparisons of `test_cardinality.py` and the type value's text in
`test_values.py` have counterparts. Those of `walk` and `to_json_value` do not:
neither is ported here. Plus: `==` on floats, each variant of
`Scalar` equal to itself and to no other, a reserved name, type text (nested struct, optional at each level, a
repeated alignment, the 27th name), `conforms` with each kind of mismatch and
an empty list, `first_error` in field order.

Before the PR, a throwaway comparison: random types, written in the encoding
of `rust/corpus/corpus.json` (alignments by index), read by Python and Rust, and
each function's output compared as text.

## Conformance

Adds no stage: the type of a query needs the builder.

The diff was reviewed in two rounds (Fable), clean at fef06615. For the Catalog
interfaces PR: may a catalog primitive be held as a `Representation::Type` or
`Bool`? The plan page now reads as if it may.

## Sharing nested types (waiting for the owner; not in #208)

The orchestrator reported from the spike that cloning a type is deep.
Measured at fef06615 (release build), a struct type whose fields all have the
previous step's type, one clone kept per step:

| Steps, fields | `Vec` and `Box`: build | `Arc`: build |
| --- | --- | --- |
| 16, 2 | 63 ms | 0.006 ms |
| 20, 2 | 1,295 ms | 0.005 ms |
| 22, 2 | 6,794 ms | 0.025 ms |
| 12, 3 | 4,287 ms | 0.007 ms |

The change was 7 lines, all 47 tests pass. `Arc`'s
own `==` returns early on the same pointer. `same_apart_from_alignments`, the
type text and `alignments` still walk a shared type once per use, as Python does.

The finished spike's smaller findings (`rust/SPIKE.md` on `rust-spike`, 043f4174), as judged:

- With the change above, if the owner agrees: `TypeValueKind::List` holds an
  `Arc` too; `conforms` says it checks the number of a struct's values, which
  have no names; `ElementKind` says its `==` includes alignments.
- To the row that needs it: `Hash` on type values (Executor, `group`), readers of
  a scalar and `error_among` over references (Catalog interfaces), the test
  helpers and `cardinality()` allocating (LQP nodes).
- Not taken: `Value` at 32 bytes rather than 24, since speed is not a goal.

The owner agreed (2026-12-29): share nested types and the item of a list type value, in #208.

### Why the plan and the reviews missed it

- The author noticed that a clone is deep when choosing `Vec` and `Box`, and
  accepted it, reading "without interning" as a reason to own. Interning makes
  equal types one object; sharing only makes a clone cheap.
- Plan review round 1 found the same problem in values. It was fixed there and
  not looked for in types.
- The briefs asked for correctness and readability, not cost, and listed
  "without interning" as settled.
- The random comparison nested types at most 4 levels deep, and nothing was timed.

### Cost review (Fable, at 5ff476b7): nothing to change in #208

For later PRs, with n the number of `{a: it, b: it}` steps:

- **LQP nodes:** the list literal's check compares each alignment with all the
  others and recomputes an element's `alignments()` in the loop, so
  `{a: [1]} | {a: it, b: it}×n | [it, it] | 1` is 4^n: 187 ms at n=10, 2.9 s at
  n=12. Collect each `alignments()` once into a `HashSet`. The aggregate's check
  has the same shape.
- **Syntax:** dropping a value overflows an 8 MB stack at depth 100,000, so the
  nesting limit has to stay.
- **Catalog interfaces:** a test that `==` on a deeply shared value is cheap, as
  the one for types.
- **Optional:** `common_type` and `with_fresh_first_lists` rebuild a shared type as
  a full tree (218 ms at n=18, Python 14 s); `share-in-merge-and-freshen.diff` is
  a tested remedy that buys about four steps. `Scalar::Type(Arc<TypeValue>)` makes a
  `Value` 24 bytes instead of 32.
