---
title: Query your own structs from Rust
summary: Bind slices, link them, add a JSON file, and get structs back.
order: 5
rust-crate: nql-rust
---

# Query your own structs from Rust

```rust
use nql_rust::{rows, session, Nql, SessionExt};

#[derive(Nql)]
struct Order {
    customer: String,
    cents: u64,
}

#[derive(Nql, Debug, PartialEq)]
struct Spent {
    customer: String,
    spent: u64,
}

fn main() -> Result<(), nql_rust::Error> {
    let orders = [
        Order { customer: "Ann".into(), cents: 7000 },
        Order { customer: "Bo".into(), cents: 500 },
        Order { customer: "Ann".into(), cents: 4000 },
    ];

    let mut nql = session();
    nql.bind("orders", rows(&orders));

    let spent: Vec<Spent> = nql.query(
        "group(orders, by: {customer}).{customer, spent: sum(value.cents)}",
    )?;

    assert_eq!(spent[0], Spent { customer: "Ann".into(), spent: 11000 });
    Ok(())
}
```

`#[derive(Nql)]` gives a struct its NQL type. `rows` copies a slice into a
source, `bind` names it, `query` gives a `Vec` of another struct.

The crates are `nql-rust` and, for files, packages such as `nql-json`. All are
paths into this repository; none is published.

## Links between structs

A link is a field that lists related rows. Declare it on the rows before you bind
them: the pairs are `(own field, other field)`.

```rust
# use nql_rust::{rows, session, Nql, SessionExt};
#[derive(Nql)]
struct Customer {
    id: u64,
    name: String,
    region: String,
}

#[derive(Nql)]
struct Order {
    id: u64,
    customer: u64,
    cents: u64,
}

# fn main() -> Result<(), nql_rust::Error> {
let customers = rows(&[
    Customer { id: 1, name: "Ann".into(), region: "north".into() },
    Customer { id: 2, name: "Bo".into(), region: "south".into() },
    Customer { id: 3, name: "Cy".into(), region: "west".into() },
]);
let orders = rows(&[
    Order { id: 10, customer: 1, cents: 7000 },
    Order { id: 11, customer: 2, cents: 500 },
    Order { id: 12, customer: 1, cents: 4000 },
]);
customers.relate_many("orders", &orders, &[("id", "customer")]);
orders.relate_one("buyer", &customers, &[("customer", "id")]);

let mut nql = session();
nql.bind("customers", customers);
nql.bind("orders", orders);

#[derive(Nql, Debug, PartialEq)]
struct Account {
    name: String,
    purchases: i64,
    spent: u64,
}

let accounts: Vec<Account> = nql.query(
    "customers.{name, purchases: count(orders), spent: sum(orders.cents)}",
)?;
assert_eq!(accounts[2], Account { name: "Cy".into(), purchases: 0, spent: 0 });
# Ok(()) }
```

`relate_one` gives at most one row, so its type is optional: `buyer` is
`Customer?`. `buyer.name!` says there is one.

`Rows::link_many` and `link_one` make a link from a function instead. It gets the
keys of all rows at once:

```rust
# use nql_rust::{rows, session, Nql, SessionExt};
# #[derive(Nql)]
# struct Customer { id: u64 }
# fn main() -> Result<(), nql_rust::Error> {
let customers = rows(&[Customer { id: 2 }, Customer { id: 3 }]);
customers.link_many("multiples", &["id"], |ids: &[u64]| {
    ids.iter().map(|id| vec![id * 10, id * 20]).collect()
})?;

let mut nql = session();
nql.bind("customers", customers);
assert_eq!(nql.query::<Vec<u64>>("customers.multiples")?, [[20, 40], [30, 60]]);
# Ok(()) }
```

## A file beside them

`Session::with` adds a package; `open_location` opens a file with it. A link to
the file is declared on the session, by name.

```json
[
  {"region": "north", "carrier": "rail", "days": 2},
  {"region": "south", "carrier": null, "days": 5}
]
```

```rust
# use nql_rust::{rows, Nql, SessionExt};
use nql::package::Options;

# #[derive(Nql)]
# struct Customer { name: String, region: String }
# fn main() -> Result<(), nql_rust::Error> {
# let customers = rows(&[
#     Customer { name: "Ann".into(), region: "north".into() },
#     Customer { name: "Bo".into(), region: "south".into() },
#     Customer { name: "Cy".into(), region: "west".into() },
# ]);
let mut nql = nql_rust::session().with(nql_json::package());
nql.bind("customers", customers);
let infer = Options::new().with("infer", true);
nql.open_location(Some("regions"), "examples/data/regions.json", infer)?;
nql.relate_one("customers", "shipping", "regions", &[("region", "region")])?;

#[derive(Nql, Debug, PartialEq)]
struct Route {
    name: String,
    carrier: Option<String>,
}

let routes: Vec<Route> = nql.query("customers.{name, carrier: shipping.carrier}")?;
assert_eq!(routes[0].carrier.as_deref(), Some("rail"));
assert_eq!(routes[1].carrier, None);
# assert_eq!(routes[2].carrier, None);
# Ok(()) }
```

`infer` reads the file first and gives it a type. Without it a JSON file is
[`dynamic`](../docs/json.md), and a query casts what it uses.

`Cy` has no row in the file, so `shipping.carrier` is null. In the result struct
that is `Option`.

## Results into structs

The result's type is checked against your struct when the query is prepared,
before any row is read. A struct field may be another struct, a `Vec` or an
`Option`. Fields are matched by name.

```rust
# use nql_rust::{rows, session, Nql, SessionExt};
# #[derive(Nql)]
# struct Order { customer: String, cents: u64 }
#[derive(Nql, Debug)]
struct Basket {
    customer: String,
    orders: Vec<Line>,
}

#[derive(Nql, Debug)]
struct Line {
    cents: u64,
}

# fn main() -> Result<(), nql_rust::Error> {
# let mut nql = session();
# nql.bind("orders", rows(&[Order { customer: "Ann".into(), cents: 7 }]));
let by_customer = nql.prepare_as::<Vec<Basket>>(
    "group(orders, by: {customer}).{customer, orders: value.{cents}}",
)?;
let baskets = by_customer.run()?; // prepare once, run many times
assert_eq!(baskets[0].orders[0].cents, 7);
# Ok(()) }
```

`#[nql(rename = "…")]` names a field differently in NQL, `#[nql(skip)]` leaves
it out. A struct that contains itself has no NQL type: link it instead.

For a value that changes between runs, bind a `Param`:

```rust
use nql_rust::{session, Param, SessionExt};

# fn main() -> Result<(), nql_rust::Error> {
let mut nql = session();
let limit = Param::new(&10u64);
nql.bind("limit", &limit);
let double = nql.prepare_as::<u64>("limit * 2")?;
assert_eq!(double.run()?, 20);
limit.set(&50);
assert_eq!(double.run()?, 100);
# Ok(()) }
```

## Narrowing is refused

A sum of `u64`s is `u64`, but `count` is `int`, a signed 64-bit integer. Reading it
into a `u64` could lose a value, so it is not done for you:

```rust
# use nql_rust::{rows, session, Nql, SessionExt};
# #[derive(Nql)]
# struct Order { customer: String }
#[derive(Nql, Debug)]
struct Count {
    customer: String,
    orders: u64,
}

# fn main() -> Result<(), nql_rust::Error> {
# let mut nql = session();
# nql.bind("orders", rows(&[Order { customer: "Ann".into() }]));
let query = "group(orders, by: {customer}).{customer, orders: count(value)}";
let refused = nql.query::<Count>(query).unwrap_err();
assert_eq!(
    refused.to_string(),
    "field 'orders': int does not fit u64; write count(value)::(rust.u64)\n\n\
     1 | group(orders, by: {customer}).{customer, orders: count(value)}\n  \
       |                                                  ^^^^^^^^^^^^"
);

let fixed = "group(orders, by: {customer}).{customer, orders: count(value)::(rust.u64)}";
assert_eq!(nql.query::<Count>(fixed)?[0].orders, 1);
# Ok(()) }
```

The error names the field, the cast to write and the place in the query. The cast
is checked for each value.

## Writing instead

`Prepared::write_to` sends a result to any package that writes, row batches as
they come. A JSON log to a CSV report is in
[`examples/etl.rs`](../../crates/nql-rust/examples/etl.rs), and the program of
this page, with more links, in
[`examples/orders.rs`](../../crates/nql-rust/examples/orders.rs).
