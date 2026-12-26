//! A program's own structs, linked to each other and to a JSON file, queried
//! into structs.
//!
//! `cargo run -p nql-rust --example orders`

use nql::package::Options;
use nql_rust::{rows, Error, Nql, Session, SessionExt};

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

#[derive(Nql, Debug, PartialEq)]
pub struct Account {
    pub name: String,
    pub purchases: i64,
    pub spent: u64,
    pub carrier: Option<String>,
}

#[derive(Nql, Debug, PartialEq)]
pub struct Shipment {
    pub order: u64,
    pub to: String,
    pub days: i64,
}

/// The customers, orders and regions, linked.
fn shop() -> Result<Session, Error> {
    let customer = |id, name: &str, region: &str| Customer {
        id,
        name: name.into(),
        region: region.into(),
    };
    let customers = rows(&[
        customer(1, "Ann", "north"),
        customer(2, "Bo", "south"),
        customer(3, "Cy", "west"),
    ]);
    let order = |id, customer, cents| Order {
        id,
        customer,
        cents,
    };
    let orders = rows(&[order(10, 1, 7_000), order(11, 2, 500), order(12, 1, 4_000)]);
    // Links among the program's own rows.
    customers.relate_many("orders", &orders, &[("id", "customer")]);
    orders.relate_one("buyer", &customers, &[("customer", "id")]);

    let mut nql = nql_rust::session().with(nql_json::package());
    nql.bind("customers", customers);
    nql.bind("orders", orders);
    // And to a file, whose types are inferred.
    let regions = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/data/regions.json");
    nql.open_location(Some("regions"), regions, Options::new().with("infer", true))?;
    nql.relate_one("customers", "shipping", "regions", &[("region", "region")])?;
    Ok(nql)
}

pub fn accounts() -> Result<Vec<Account>, Error> {
    shop()?.query(
        "customers.{name, purchases: count(orders), spent: sum(orders.cents), \
         carrier: shipping.carrier}",
    )
}

/// The orders that reach their buyer within `days`, through two links.
pub fn shipments(days: i64) -> Result<Vec<Shipment>, Error> {
    let mut nql = shop()?;
    nql.bind("within", nql_rust::value(&days));
    nql.query(
        "orders[(buyer.shipping.days ?? 99) <= within]\
         .{order: id, to: buyer.name!, days: buyer.shipping.days!}",
    )
}

fn main() -> Result<(), Error> {
    for account in accounts()? {
        println!("{account:?}");
    }
    for shipment in shipments(3)? {
        println!("{shipment:?}");
    }
    Ok(())
}
