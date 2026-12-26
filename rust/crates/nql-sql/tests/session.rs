//! Whole queries through a session, on the shop in SQLite and in Postgres,
//! with and without pushing work to them. These are the tutorial's queries.

use std::path::PathBuf;

use nql::package::Options;
use nql::session::Session;
use nql::types::value::Value;
use postgres::{Client, NoTls};

const SHOP: &str = include_str!("../../../examples/shop.sql");

/// Each query with its result on SQLite, as JSON. Postgres gives the same
/// values; its decimals keep the two places their columns declare.
const QUERIES: &[(&str, &str)] = &[
    (
        r##"customers.{name, country}"##,
        r##"[{"name":"Ada Byron","country":"GB"},{"name":"Bruno Keller","country":"DE"},{"name":"Chiara Rossi","country":"IT"},{"name":"Dmitri Volkov","country":"DE"},{"name":"Élise Martin","country":"FR"},{"name":"Farid Haddad","country":"FR"}]"##,
    ),
    (
        r##"customers[0]"##,
        r##"{"id":1,"name":"Ada Byron","country":"GB","email":"ada@example.com","phone":"+44 20 7946 0001","joined":"2024-01-15"}"##,
    ),
    (
        r##"customers[country = "DE"].name"##,
        r##"["Bruno Keller","Dmitri Volkov"]"##,
    ),
    (
        r##"customers[has_value(email) = false].name"##,
        r##"["Dmitri Volkov"]"##,
    ),
    (
        r##"customers[email ?? "" = "ada@example.com"].name"##,
        r##"["Ada Byron"]"##,
    ),
    (
        r##"customers.{name, email: email ?? "(none)"}"##,
        r##"[{"name":"Ada Byron","email":"ada@example.com"},{"name":"Bruno Keller","email":"bruno@example.com"},{"name":"Chiara Rossi","email":"chiara@example.com"},{"name":"Dmitri Volkov","email":"(none)"},{"name":"Élise Martin","email":"elise@example.com"},{"name":"Farid Haddad","email":"farid@example.com"}]"##,
    ),
    (
        r##"customers[starts_with(name, "É")].{name, shout: upper(name)}"##,
        r##"[{"name":"Élise Martin","shout":"ÉLISE MARTIN"}]"##,
    ),
    (
        r##"customers[joined < "2024-04-01"].{name, joined}"##,
        r##"[{"name":"Ada Byron","joined":"2024-01-15"},{"name":"Bruno Keller","joined":"2024-02-03"},{"name":"Chiara Rossi","joined":"2024-03-21"}]"##,
    ),
    (
        r##"products[price > 10].{name, price}"##,
        r##"[{"name":"Espresso beans 1kg","price":18.5},{"name":"Filter beans 1kg","price":16},{"name":"Moka pot","price":32},{"name":"Hand grinder","price":79}]"##,
    ),
    (
        r##"products[contains(name, "beans")].{name, price}"##,
        r##"[{"name":"Espresso beans 1kg","price":18.5},{"name":"Filter beans 1kg","price":16},{"name":"Decaf beans 500g","price":9.75}]"##,
    ),
    (
        r##"products.{name, gross: round(price * 1.2, 2)}"##,
        r##"[{"name":"Espresso beans 1kg","gross":22.20},{"name":"Filter beans 1kg","gross":19.2},{"name":"Decaf beans 500g","gross":11.70},{"name":"Green tea 100g","gross":7.68},{"name":"Earl Grey 100g","gross":7.08},{"name":"Moka pot","gross":38.4},{"name":"Hand grinder","gross":94.8},{"name":"Paper filters","gross":5.10}]"##,
    ),
    (
        r##"{dearest: max(products.price), average: avg(products.price)}"##,
        r##"{"dearest":79,"average":21.475}"##,
    ),
    (
        r##"orders[status = "paid" or status = "new"].{id, status}"##,
        r##"[{"id":106,"status":"paid"},{"id":107,"status":"paid"},{"id":108,"status":"new"},{"id":110,"status":"new"}]"##,
    ),
    (
        r##"orders[placed_at >= "2025-03-01"].{id, placed_at}"##,
        r##"[{"id":106,"placed_at":"2025-03-01T13:37:00"},{"id":107,"placed_at":"2025-03-03T10:05:00"},{"id":108,"placed_at":"2025-03-04T19:22:00"},{"id":109,"placed_at":"2025-03-05T07:48:00"},{"id":110,"placed_at":"2025-03-08T15:10:00"}]"##,
    ),
    (
        r##"orders[year(placed_at) = 2025 and month(placed_at) = 2].id"##,
        r##"[103,104,105]"##,
    ),
    (
        r##"orders[has_value(shipped_at) = false].{id, status}"##,
        r##"[{"id":104,"status":"cancelled"},{"id":106,"status":"paid"},{"id":107,"status":"paid"},{"id":108,"status":"new"},{"id":110,"status":"new"}]"##,
    ),
    (
        r##"orders[has_value(shipped_at)].{id, shipped: date(shipped_at), seconds: seconds_between(placed_at, shipped_at)}"##,
        r##"[{"id":101,"shipped":"2025-01-06","seconds":103680},{"id":102,"shipped":"2025-01-10","seconds":53100},{"id":103,"shipped":"2025-02-04","seconds":169920},{"id":105,"shipped":"2025-02-20","seconds":30000},{"id":109,"shipped":"2025-03-07","seconds":187920}]"##,
    ),
    (
        r##"customers.{name, orders: count(orders)}"##,
        r##"[{"name":"Ada Byron","orders":3},{"name":"Bruno Keller","orders":2},{"name":"Chiara Rossi","orders":2},{"name":"Dmitri Volkov","orders":1},{"name":"Élise Martin","orders":2},{"name":"Farid Haddad","orders":0}]"##,
    ),
    (r##"count(customers[count(orders) = 0])"##, r##"1"##),
    (
        r##"customers.{name, orders: orders[status = "shipped"].{id, items: sort(order_items.product.name)}}"##,
        r##"[{"name":"Ada Byron","orders":[{"id":101,"items":["Espresso beans 1kg","Paper filters"]},{"id":103,"items":["Green tea 100g"]}]},{"name":"Bruno Keller","orders":[{"id":102,"items":["Filter beans 1kg","Moka pot"]}]},{"name":"Chiara Rossi","orders":[]},{"name":"Dmitri Volkov","orders":[]},{"name":"Élise Martin","orders":[{"id":105,"items":["Earl Grey 100g","Espresso beans 1kg","Paper filters"]},{"id":109,"items":["Green tea 100g","Moka pot"]}]},{"name":"Farid Haddad","orders":[]}]"##,
    ),
    (
        r##"orders[id <= 103].{id, customer: customer.name, status}"##,
        r##"[{"id":101,"customer":"Ada Byron","status":"shipped"},{"id":102,"customer":"Bruno Keller","status":"shipped"},{"id":103,"customer":"Ada Byron","status":"shipped"}]"##,
    ),
    (
        r##"orders[customer.country = "DE"].{id, who: customer.name}"##,
        r##"[{"id":102,"who":"Bruno Keller"},{"id":106,"who":"Bruno Keller"},{"id":107,"who":"Dmitri Volkov"}]"##,
    ),
    (
        r##"orders[:3].{id, items: order_items.{product: product.name, quantity}}"##,
        r##"[{"id":101,"items":[{"product":"Espresso beans 1kg","quantity":2},{"product":"Paper filters","quantity":3}]},{"id":102,"items":[{"product":"Filter beans 1kg","quantity":1},{"product":"Moka pot","quantity":1}]},{"id":103,"items":[{"product":"Green tea 100g","quantity":4}]}]"##,
    ),
    (
        r##"customers.{name, orders: orders.{id, lines: count(order_items), units: sum(order_items.quantity)}}"##,
        r##"[{"name":"Ada Byron","orders":[{"id":101,"lines":2,"units":5},{"id":103,"lines":1,"units":4},{"id":108,"lines":1,"units":3}]},{"name":"Bruno Keller","orders":[{"id":102,"lines":2,"units":2},{"id":106,"lines":1,"units":2}]},{"name":"Chiara Rossi","orders":[{"id":104,"lines":1,"units":1},{"id":110,"lines":2,"units":4}]},{"name":"Dmitri Volkov","orders":[{"id":107,"lines":2,"units":6}]},{"name":"Élise Martin","orders":[{"id":105,"lines":3,"units":4},{"id":109,"lines":2,"units":3}]},{"name":"Farid Haddad","orders":[]}]"##,
    ),
    (
        r##"customers.{name, spent: sum(flatten(orders.order_items.(quantity * product.price)))}"##,
        r##"[{"name":"Ada Byron","spent":130.85},{"name":"Bruno Keller","spent":67.50},{"name":"Chiara Rossi","spent":106.45},{"name":"Dmitri Volkov","spent":159},{"name":"Élise Martin","spent":104.95},{"name":"Farid Haddad","spent":0}]"##,
    ),
    (
        r##"customers.{name, first: min(orders.placed_at)}"##,
        r##"[{"name":"Ada Byron","first":"2025-01-05T09:12:00"},{"name":"Bruno Keller","first":"2025-01-09T17:45:00"},{"name":"Chiara Rossi","first":"2025-02-11T20:30:00"},{"name":"Dmitri Volkov","first":"2025-03-03T10:05:00"},{"name":"Élise Martin","first":"2025-02-20T08:00:00"},{"name":"Farid Haddad","first":null}]"##,
    ),
    (
        r##"customers[any(orders.status = "paid")].name"##,
        r##"["Bruno Keller","Dmitri Volkov"]"##,
    ),
    (
        r##"products.{name, sold: sum(order_items.quantity)}"##,
        r##"[{"name":"Espresso beans 1kg","sold":6},{"name":"Filter beans 1kg","sold":6},{"name":"Decaf beans 500g","sold":3},{"name":"Green tea 100g","sold":5},{"name":"Earl Grey 100g","sold":5},{"name":"Moka pot","sold":3},{"name":"Hand grinder","sold":2},{"name":"Paper filters","sold":4}]"##,
    ),
    (
        r##"{customers: count(customers), orders: count(orders), units: sum(order_items.quantity), per_line: avg(order_items.quantity)}"##,
        r##"{"customers":6,"orders":10,"units":34,"per_line":2.0}"##,
    ),
    (
        r##"sort(products, by: {p: desc(price)})[:3].{name, price}"##,
        r##"[{"name":"Hand grinder","price":79},{"name":"Moka pot","price":32},{"name":"Espresso beans 1kg","price":18.5}]"##,
    ),
    (
        r##"sort(customers, by: {n: desc(count(orders)), name}).name"##,
        r##"["Ada Byron","Bruno Keller","Chiara Rossi","Élise Martin","Dmitri Volkov","Farid Haddad"]"##,
    ),
    (
        r##"sort(orders, by: {t: desc(placed_at)})[:3].{id, placed_at}"##,
        r##"[{"id":110,"placed_at":"2025-03-08T15:10:00"},{"id":109,"placed_at":"2025-03-05T07:48:00"},{"id":108,"placed_at":"2025-03-04T19:22:00"}]"##,
    ),
    (
        r##"customers.{name, latest: sort(orders, by: {t: desc(placed_at)})[:1].{id, status}}"##,
        r##"[{"name":"Ada Byron","latest":[{"id":108,"status":"new"}]},{"name":"Bruno Keller","latest":[{"id":106,"status":"paid"}]},{"name":"Chiara Rossi","latest":[{"id":110,"status":"new"}]},{"name":"Dmitri Volkov","latest":[{"id":107,"status":"paid"}]},{"name":"Élise Martin","latest":[{"id":109,"status":"shipped"}]},{"name":"Farid Haddad","latest":[]}]"##,
    ),
    (
        r##"customers[1:4].name"##,
        r##"["Bruno Keller","Chiara Rossi","Dmitri Volkov"]"##,
    ),
    (r##"customers[-1].name"##, r##""Farid Haddad""##),
    (
        r##"group(orders, by: {status}, into: {n: count(it)})"##,
        r##"[{"status":"shipped","n":5},{"status":"cancelled","n":1},{"status":"paid","n":2},{"status":"new","n":2}]"##,
    ),
    (
        r##"group(customers, by: {country}).{country, names: value.name}"##,
        r##"[{"country":"GB","names":["Ada Byron"]},{"country":"DE","names":["Bruno Keller","Dmitri Volkov"]},{"country":"IT","names":["Chiara Rossi"]},{"country":"FR","names":["Élise Martin","Farid Haddad"]}]"##,
    ),
    (
        r##"group(products, by: {category}, into: {n: count(it), cheapest: min(price), total: sum(price)})"##,
        r##"[{"category":"coffee","n":3,"cheapest":9.75,"total":44.25},{"category":"tea","n":2,"cheapest":5.9,"total":12.3},{"category":"equipment","n":3,"cheapest":4.25,"total":115.25}]"##,
    ),
    (
        r##"group(order_items, by: {product: product.name}, into: {units: sum(quantity)})"##,
        r##"[{"product":"Espresso beans 1kg","units":6},{"product":"Paper filters","units":4},{"product":"Filter beans 1kg","units":6},{"product":"Moka pot","units":3},{"product":"Green tea 100g","units":5},{"product":"Hand grinder","units":2},{"product":"Earl Grey 100g","units":5},{"product":"Decaf beans 500g","units":3}]"##,
    ),
    (
        r##"group(orders, by: {month: truncate(placed_at, "month")}, into: {n: count(it)})"##,
        r##"[{"month":"2025-01-01T00:00:00","n":2},{"month":"2025-02-01T00:00:00","n":3},{"month":"2025-03-01T00:00:00","n":5}]"##,
    ),
    (
        r##"employees.{name, manager: manager.name, reports: employees_by_manager.name}"##,
        r##"[{"name":"Grace Lee","manager":null,"reports":["Hugo Brandt","Ines Duarte"]},{"name":"Hugo Brandt","manager":"Grace Lee","reports":["Jonas Berg","Kemi Adebayo"]},{"name":"Ines Duarte","manager":"Grace Lee","reports":["Luca Ferri"]},{"name":"Jonas Berg","manager":"Hugo Brandt","reports":[]},{"name":"Kemi Adebayo","manager":"Hugo Brandt","reports":[]},{"name":"Luca Ferri","manager":"Ines Duarte","reports":[]}]"##,
    ),
    (
        r##"employees[name = "Luca Ferri"].{name, boss: manager.manager.name}"##,
        r##"[{"name":"Luca Ferri","boss":"Grace Lee"}]"##,
    ),
    (
        r##"recurse(employees[has_value(manager_id) = false], e => e.employees_by_manager).name"##,
        r##"["Grace Lee","Hugo Brandt","Ines Duarte","Jonas Berg","Kemi Adebayo","Luca Ferri"]"##,
    ),
    (
        r##"join(recurse(employees[name = "Hugo Brandt"], e => e.employees_by_manager).name, ", ")"##,
        r##""Hugo Brandt, Jonas Berg, Kemi Adebayo""##,
    ),
    (
        r##"orders.(o => {id: o.id, buyer: customers[id = o.customer_id][0].name})"##,
        r##"[{"id":101,"buyer":"Ada Byron"},{"id":102,"buyer":"Bruno Keller"},{"id":103,"buyer":"Ada Byron"},{"id":104,"buyer":"Chiara Rossi"},{"id":105,"buyer":"Élise Martin"},{"id":106,"buyer":"Bruno Keller"},{"id":107,"buyer":"Dmitri Volkov"},{"id":108,"buyer":"Ada Byron"},{"id":109,"buyer":"Élise Martin"},{"id":110,"buyer":"Chiara Rossi"}]"##,
    ),
];

/// The shop in a Postgres database of this test's own.
struct Server {
    url: String,
    name: String,
    database: String,
}

impl Server {
    fn new() -> Option<Server> {
        let Ok(url) = std::env::var("NQL_TEST_POSTGRES") else {
            println!("skipped Postgres: NQL_TEST_POSTGRES is not set");
            return None;
        };
        let name = format!("nql_test_session_{}", std::process::id());
        let mut client = Client::connect(&url, NoTls).unwrap();
        client
            .batch_execute(&format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)"))
            .unwrap();
        client
            .batch_execute(&format!("CREATE DATABASE {name} TEMPLATE template0"))
            .unwrap();
        let (base, _) = url.rsplit_once('/').expect("a url with a database");
        let database = format!("{base}/{name}");
        let server = Server {
            url,
            name,
            database,
        };
        let mut client = Client::connect(&server.database, NoTls).unwrap();
        client.batch_execute(SHOP).unwrap();
        Some(server)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Ok(mut client) = Client::connect(&self.url, NoTls) {
            let drop = format!("DROP DATABASE IF EXISTS {} WITH (FORCE)", self.name);
            let _ = client.batch_execute(&drop);
        }
    }
}

fn sqlite_file() -> PathBuf {
    let path = std::env::temp_dir().join(format!("nql-{}-session.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let connection = rusqlite::Connection::open(&path).unwrap();
    connection.execute_batch(SHOP).unwrap();
    path
}

fn session(location: &str, pushes_down: bool) -> Session {
    let mut session = Session::new()
        .with(nql_sqlite::package())
        .with(nql_postgres::package());
    if !pushes_down {
        session = session.without_pushdown();
    }
    session
        .open_location(None, location, Options::new())
        .unwrap();
    session
}

/// The value of `query`, and as JSON.
fn run(session: &Session, query: &str) -> (Value, String) {
    let prepared = session.prepare(query);
    let prepared = prepared.unwrap_or_else(|e| panic!("{query}\n{}", e.message));
    let value = prepared.run();
    let value = value.unwrap_or_else(|e| panic!("{query}\n{}", e.message));
    let json = nql_sql::json_text(&value, prepared.ty())
        .unwrap_or_else(|e| panic!("{query}\nan error value: {e}"));
    (value, json)
}

#[test]
#[ignore = "needs operators on package types (branch core-functions); run with --ignored once merged"]
fn both_databases_give_the_same_results() {
    let path = sqlite_file();
    let mut locations = vec![path.to_str().unwrap().to_string()];
    let server = Server::new();
    locations.extend(server.iter().map(|s| s.database.clone()));
    let sessions: Vec<(String, Session)> = locations
        .iter()
        .flat_map(|location| {
            [true, false].map(|pushes_down| {
                let name = format!("{location}, pushdown: {pushes_down}");
                (name, session(location, pushes_down))
            })
        })
        .collect();
    let mut differences = Vec::new();
    for (query, expected) in QUERIES {
        let (first, json) = run(&sessions[0].1, query);
        if json != *expected {
            differences.push(format!("{query}\n  expected {expected}\n  found    {json}"));
        }
        for (name, session) in &sessions[1..] {
            let (value, json) = run(session, query);
            if value != first {
                differences.push(format!("{query}\n  {name}: {json}"));
            }
        }
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
    let _ = std::fs::remove_file(&path);
}
