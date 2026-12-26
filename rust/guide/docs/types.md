---
title: Types and values
summary: Domains, storage, the values a reader gives and the helpers a package uses.
order: 41
section: Packages
rust-crate: nql-fs
---

# Types and values

What a package author looks up. How the types convert to each other is in
[Conversions](conversions.md).

## Domain and storage

A type is two things:

- a **domain**: which values it holds. Integers from 0 to 2⁶⁴−1, decimals with 10
  digits and 2 after the point, texts of up to 10 characters, one of a list of
  texts.
- a **storage**: how they are held. Eight unsigned bytes, a 128-bit decimal,
  UTF-8.

The domain decides what converts to what and what a query may do. The storage is
for writers that store in columns: a `postgres.numeric(10,2)` written to Parquet
is a `Decimal128(10,2)`, with no code that knows both.

## Making a type

A source without types of its own uses the standard ones,
`PrimitiveType::new("int")`: `int`, `float`, `text`, `bool`, `bytes`, `decimal`,
`date`, `timestamp` or `dynamic`. A source with its own types declares them:

```rust
use nql::package::prelude::*;

fn int8() -> PrimitiveType {
    let domain = Domain::Integer { min: i64::MIN.into(), max: i64::MAX.into() };
    PrimitiveType::of_package("demo", "int8", domain, Storage::Int { bytes: 8 })
}

fn int4() -> PrimitiveType {
    let domain = Domain::Integer { min: i32::MIN.into(), max: i32::MAX.into() };
    let ty = PrimitiveType::of_package("demo", "int4", domain, Storage::Int { bytes: 4 });
    // Arithmetic and sums of `int4` are done in `int8`.
    ty.widening_to(&int8())
}

fn main() {
    let column = optional(primitive(&int4()));
    assert!(column.optional);
}
```

`Package::types` lists the types a query can name, as `x::(demo.int4)`. A type
with parameters, such as `numeric(10,2)`, is parsed by `Package::type_named`,
which a configuration uses to name it. Its default finds a listed type by name.

| `Domain` | Holds | `Value` a row gives |
| --- | --- | --- |
| `Bool` | true, false | `Bool` |
| `Integer {min, max}` | whole numbers in the range | `Int`; a `Decimal` of scale 0 where the range passes `i64` |
| `Decimal {precision, scale}` | decimals of up to 38 digits | `Decimal` |
| `Float {bits}` | 32 or 64 bits, NaN and infinities | `Float` |
| `Text {max_chars}` | text | `Text` |
| `OneOf(texts)` | one of the texts, as an enum | `Text` |
| `Opaque(name)` | values only your package understands | `Text` |
| `Bytes {max_len}` | bytes | `Bytes` |
| `Date` | a day | `Date`, days since 1970-01-01 |
| `Timestamp {zoned, digits}` | an instant, `digits` of a second | `Timestamp`, `secs` and `nanos` since 1970 |
| `Dynamic` | anything that describes itself | any value but `Struct`; an object is `Object` |
| `Type` | a type as a value | `Type` |

`Storage` is one of `Bool`, `Int`, `UInt`, `Float`, `Decimal` (each with a
number of `bytes`), `Utf8`, `Bytes`, `FixedBytes(n)`, `Days`, `Instant` and
`Dynamic`.

A struct is `Value::Struct` of its stored fields in the type's order, and a list
is `Value::List`. An optional value may be `Value::Null`. Any value may be
`Value::Error("…")`, for one that its type cannot hold.

## Rows

| | For |
| --- | --- |
| `Batches::of_rows(rows)` | rows you have |
| `Batches::keyed(rows)` | `(key index, row)` pairs of a link |
| `Batches::from_rows(iterator)` | rows one at a time, batched for you |
| `Batches::new(iterator)` | your own `Batch`es, one in memory at a time |

```rust
use nql::package::prelude::*;

fn main() -> Result<()> {
    let rows = (1..=10_000).map(|n| Ok(Value::Int(n)));
    let batches = Batches::from_rows(rows);
    assert_eq!(batches.collect_rows()?.len(), 10_000);
    Ok(())
}
```

A reader that matches keys to its rows uses `nql::types::value::ValueKey::matching`,
a hashable form in which numbers that are equal are equal.

An answer to `aggregate` is one row per key: a `Value::Struct` of one value for
each aggregate, in the request's order. A key with no rows may be left out.

## Opening and writing

`Options::parse` reads what the user gave into your struct. Add
`#[serde(deny_unknown_fields)]`, so that a misspelled option is an error.

```rust
use nql::package::prelude::*;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Read {
    location: String,
}

fn main() -> Result<()> {
    let Read { location } = Options::at("data.txt").parse()?;
    assert_eq!(location, "data.txt");
    assert!(Options::new().with("lcoation", "x").parse::<Read>().is_err());
    Ok(())
}
```

In `open`, `(context.parse_type)("list(struct(id: int))")` reads a type a user
wrote, with the session's names.

A writer of a file writes it through `AtomicFile`: a temporary file that replaces
the target on `commit` and is removed if the query fails.

```rust
use std::io::Write;
use nql::package::AtomicFile;

fn main() -> std::io::Result<()> {
    let target = std::env::temp_dir().join("nql-guide-atomic.txt");
    let (atomic, mut file) = AtomicFile::create(&target)?;
    file.write_all(b"done\n")?;
    drop(file);
    atomic.commit()?;
    std::fs::remove_file(target)
}
```
