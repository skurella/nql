---
title: NQL in Rust
summary: Embed NQL in a program, bind your values, read results into structs.
order: 42
section: Packages
rust-crate: nql-rust
---

# NQL in Rust

```rust
use nql_rust::{rows, session, SessionExt};

fn main() -> Result<(), nql_rust::Error> {
    let mut nql = session();
    nql.bind("totals", rows(&[70u64, 5, 40]));
    nql.bind("min", nql_rust::value(&40u64));

    let big: Vec<u64> = nql.query("totals[it >= min]")?;
    assert_eq!(big, [70, 40]);
    assert_eq!(nql.query_one::<i64>("count(totals)")?, 3);
    Ok(())
}
```

Add `nql-rust` by path, as `nql-rust = { path = ".../rust/crates/nql-rust" }`.
It is not published.

A **session** holds packages and named sources. `rows` copies a slice into a list
source, `value` is one value, `rows_owned` keeps your vector and converts rows as
they are read.

The tutorial [Query your own structs](../tutorials/embed.md) goes through links,
files and results.

## Types

| Rust | NQL |
| --- | --- |
| `bool`, `f64`, `String` | `bool`, `float`, `text` |
| `i8` … `i64`, `u8` … `u64`, `f32` | `rust.i8` … `rust.u64`, `rust.f32` |
| `nql_rust::Decimal` | `decimal` |
| `nql_rust::Bytes` | `bytes` |
| `SystemTime` | `timestamp` |
| `Option<T>` | `T?` |
| `Vec<T>` | `list(T)` |
| `HashMap<String, V>`, `BTreeMap<String, V>` | `list(struct(key: text, value: V))` |
| `Box<T>` | `T` |
| a `#[derive(Nql)]` struct | a struct |
| a `#[derive(Nql)]` enum with no data | one of its variant names |

`i128`, `u128` and tuples have no NQL type. A struct that contains itself has
none either: use a [link](packages.md#keys-and-links).

An integer keeps its own type, so arithmetic is done in `rust.i64` or
`rust.u64`, and a `count` is an `int`. See [Conversions](conversions.md) for what
converts to what.

## Enums

An enum is a set of texts, so NQL catches a variant that does not exist:

```rust
use nql_rust::{rows, Nql, Session, SessionExt};

#[derive(Nql, Debug, PartialEq)]
enum Status {
    Open,
    Closed,
}

#[derive(Nql)]
struct Ticket {
    status: Status,
}

fn main() -> Result<(), nql_rust::Error> {
    // `with_enum` lets a query name the type, as `x::(rust.Status)`.
    let mut nql = Session::new().with(nql_rust::package().with_enum::<Status>());
    nql.bind(
        "tickets",
        rows(&[Ticket { status: Status::Open }, Ticket { status: Status::Closed }]),
    );

    let open: Vec<Status> = nql.query(r#"tickets[status = "Open"].status"#)?;
    assert_eq!(open, [Status::Open]);

    let typo = nql.query::<Status>(r#"tickets[status = "Opne"].status"#);
    let message = typo.unwrap_err().to_string();
    assert!(message.starts_with(r#""Opne" is not a value of rust.Status"#));
    Ok(())
}
```

## Results

`query` gives a `Vec`, `query_one` one value, `prepare_as` a `Query` that is
typed once and run many times. The result's type is checked against the Rust type
when the query is prepared. A conversion that always fits is made. One that
could lose something is an error that says the cast to write.

`Error` prints with the query and a mark under the place. `kind()` says whether
the query was wrong (`Parse`, `Annotation`) or failed while running
(`Execution`, `Package`).

## Conversions into Rust

Reading a result follows the [conversion rules](conversions.md). A decimal does not fit a `u64`,
so you write the cast, and it is checked for each value:

```rust
use nql_rust::{rows, session, Decimal, Nql, SessionExt};

#[derive(Nql)]
struct Order {
    total: Decimal,
}

fn main() -> Result<(), nql_rust::Error> {
    let mut nql = session();
    let total = |t: &str| Order { total: t.parse().unwrap() };
    nql.bind("orders", rows(&[total("12"), total("2.5")]));

    assert!(nql.query::<u64>("orders.total").is_err());
    let whole = "orders[total > 10].total::list(rust.u64)";
    assert_eq!(nql.query::<u64>(whole)?, [12]);

    // `2.5` is not a `u64`: the query fails when it gets there.
    assert!(nql.query::<u64>("orders.total::list(rust.u64)").is_err());
    Ok(())
}
```

## Without structs

`Session` itself is in the `nql` crate, and a result there is an `nql` `Value`:

```rust
use nql::package::Options;
use nql::session::Session;

fn main() -> Result<(), nql::session::Error> {
    let mut session = Session::new().with(nql_csv::package());
    let file = "../../examples/sales.csv";
    session.open_location(Some("sales"), file, Options::new())?;
    let prepared = session.prepare("sum(sales.units)")?;
    println!("{:?}", prepared.ty());
    println!("{:?}", prepared.run()?); // Int(559)
    Ok(())
}
```

`prepared.explain()` gives the plan, and `prepared.write_to(writer)` writes the
result through any [package's writer](packages.md#writers), batch by batch.

## Not yet

- No async API. A run blocks. `Run::cancel` stops one from another thread.
- No macro that checks a query when your program is compiled.
- Parameters are names bound to values, not `?` placeholders.
