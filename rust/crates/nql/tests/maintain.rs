//! A view follows random changes of its sources: after every step the result
//! is the executor's, and every node's change agrees with its lookups.
//!
//! `NQL_MAINTAIN_SEEDS` and `NQL_MAINTAIN_STEPS` make the run longer.

mod maintaining;

use std::sync::{Arc, Mutex};

use maintaining::{fed, generated, run, Entry, Shared, Tally, World, MODES};
use nql::maintain::{Moves, SourceChange, View, ViewOptions};
use nql::optimize::{lifted_out, matches};
use nql::package::prelude::*;
use nql::package::{Names, RowChange, TableChange};
use nql::plan::catalog::SchemaCatalog;
use nql::plan::node::NodeKind;
use nql::plan::slots::post_order;
use nql::stdlib::corpus::{load_catalog_text, load_catalogs};
use nql::types::element::PrimitiveType;
use nql::types::time::Timestamp;

const CORPUS: &str = include_str!("../../../corpus/corpus.json");

fn setting(name: &str, default: usize) -> usize {
    let value = std::env::var(name).ok();
    value.and_then(|v| v.parse().ok()).unwrap_or(default)
}

/// Runs each query over its world with several seeds, and reports the
/// failures.
fn check(worlds: &[(&World, String)]) {
    check_runs(worlds, 2, 8);
}

/// `check` with so many seeds and steps, unless the environment says.
fn check_runs(worlds: &[(&World, String)], seeds: usize, steps: usize) {
    let seeds = setting("NQL_MAINTAIN_SEEDS", seeds);
    let steps = setting("NQL_MAINTAIN_STEPS", steps);
    let mut tally = Tally::default();
    let mut failures = Vec::new();
    let only = std::env::var("NQL_MAINTAIN_QUERY").ok();
    for (world, query) in worlds {
        if only.as_ref().is_some_and(|only| only != query) {
            continue;
        }
        if world.build(query).is_none() {
            tally.not_built += 1;
            if std::env::var("NQL_MAINTAIN_SKIPPED").is_ok() {
                println!("not built: {query}");
            }
            continue;
        }
        tally.queries += 1;
        'modes: for mode in MODES {
            // A table's changes come as its feed says; the other modes change
            // values by hand.
            if world.fed() && mode.moves != Moves::Anything {
                continue;
            }
            for seed in 0..seeds as u64 {
                tally.runs += 1;
                if let Err(failure) = run(world, query, mode, seed, steps, &mut tally) {
                    failures.push(failure);
                    break 'modes;
                }
            }
        }
    }
    println!("{tally:?}");
    assert!(
        failures.is_empty(),
        "{} queries fail:\n\n{}",
        failures.len(),
        failures[..failures.len().min(setting("NQL_MAINTAIN_SHOW", 5))].join("\n\n")
    );
}

#[test]
fn corpus_queries() {
    let corpus: serde_json::Value = serde_json::from_str(CORPUS).unwrap();
    let worlds: Vec<(String, World)> = load_catalogs(CORPUS)
        .iter()
        .map(|(name, catalog)| (name.clone(), World::of(catalog)))
        .collect();
    let world = |name: &str| &worlds.iter().find(|(n, _)| n == name).unwrap().1;
    let mut queries = Vec::new();
    for family in corpus["families"].as_array().unwrap() {
        let catalog = family["catalog"].as_str().unwrap();
        for query in family["queries"].as_array().unwrap() {
            queries.push((world(catalog), query.as_str().unwrap().to_string()));
        }
    }
    for (name, pairs) in corpus["equivalences"].as_object().unwrap() {
        let catalog = corpus["equivalence_catalogs"][name].as_str().unwrap();
        for pair in pairs.as_array().unwrap() {
            for query in pair.as_array().unwrap() {
                queries.push((world(catalog), query.as_str().unwrap().to_string()));
            }
        }
    }
    check(&queries);
}

// --- Catalogs of this test ----------------------------------------------------

fn scalar_json(name: &str, optional: bool) -> String {
    format!(r#"{{"kind":{{"primitive":"{name}"}},"optional":{optional}}}"#)
}

fn struct_json(fields: &[(&str, String)], optional: bool) -> String {
    let fields: Vec<String> = fields
        .iter()
        .map(|(name, ty)| format!(r#"{{"name":"{name}","type":{ty}}}"#))
        .collect();
    let fields = fields.join(",");
    format!(r#"{{"kind":{{"struct":[{fields}]}},"optional":{optional}}}"#)
}

fn list_json(alignment: &str, item: String) -> String {
    format!(r#"{{"kind":{{"list":{{"alignment":"{alignment}","item":{item}}}}},"optional":false}}"#)
}

fn entry_json(name: &str, ty: String, value: &str) -> String {
    format!(r#"{{"name":"{name}","type":{ty},"value":{value}}}"#)
}

/// The data of the engine's review, and more kinds of field.
fn shop() -> SchemaCatalog {
    let int = || scalar_json("int", false);
    let text = || scalar_json("text", false);
    let order = struct_json(
        &[
            ("oid", int()),
            ("total", int()),
            ("lines", list_json("lines", int())),
            ("note", scalar_json("text", true)),
        ],
        false,
    );
    let address = struct_json(
        &[("city", text()), ("tags", list_json("tags", text()))],
        true,
    );
    let customer = struct_json(
        &[
            ("id", int()),
            ("name", text()),
            ("tier", scalar_json("int", true)),
            ("orders", list_json("orders", order)),
            ("addr", address),
        ],
        false,
    );
    let o = struct_json(
        &[
            ("id", int()),
            ("cid", int()),
            ("total", int()),
            ("status", text()),
            ("score", scalar_json("float", false)),
        ],
        false,
    );
    let entries = [
        entry_json(
            "c",
            list_json("c", customer),
            r#"[
              {"id":1,"name":"Ann","tier":2,"addr":{"city":"Oslo","tags":["a","b"]},"orders":[
                {"oid":10,"total":5,"lines":[1,2],"note":null},
                {"oid":11,"total":7,"lines":[],"note":"x"}]},
              {"id":2,"name":"Bob","tier":null,"addr":null,"orders":[]},
              {"id":3,"name":"12","tier":1,"addr":{"city":"Rome","tags":[]},"orders":[
                {"oid":12,"total":5,"lines":[3],"note":"1"}]}]"#,
        ),
        entry_json(
            "o",
            list_json("o", o),
            r#"[{"id":1,"cid":1,"total":5,"status":"open","score":{"float":0.5}},
                {"id":2,"cid":2,"total":7,"status":"done","score":{"float":1.5}},
                {"id":3,"cid":1,"total":5,"status":"done","score":{"float":-2.0}},
                {"id":4,"cid":3,"total":9,"status":"open","score":{"float":0.0}}]"#,
        ),
        entry_json("xs", list_json("xs", int()), "[3,1,2,1]"),
        entry_json("limit", int(), "5"),
    ];
    load_catalog_text(&format!("[{}]", entries.join(",")))
}

const REVIEW: &[&str] = &[
    // Comparisons with a value of the row, which the filter keeps in order.
    "o[total < limit].id",
    "o[limit <= total].{id, total}",
    "o[total >= limit + 1][cid > 0].id",
    "o[status > \"done\"].id",
    "xs[it <= limit]",
    "c.orders[total > limit].oid",
    "c.{me: id, big: o[total > me].id}",
    "c.{me: id, near: orders[oid < me * 5].{oid, total}}",
    "o[10 // (cid - 1) > limit].id",
    "o[total > 10 // (limit - 5)].id",
    "count(o[total > max(xs)])",
    "c.{id, m: group(sort(orders, by: {k: desc(total)})[0].lines.{v: it}, by: {v})}",
    "o.{me: id, k: cid, sib: o[cid = k].id}",
    "c.{me: id, all: o}",
    "c.{me: id, sib: o[status::int = me and total > 100]}",
    "c.{me: name::int}.{n: count(o[total > 100][cid = me])}",
    "sort(o, by: {k: desc(total), id})",
    "distinct(c.{me: id}.{t: o[cid = me].total}).{t, g: group(t.{v: it}, by: {v}).{v, n: count(value)}}",
    "distinct([-0.0, 0.0])",
    "group(c, by: {t: orders.total})",
    "c.{me: id, r: recurse(id, n => o[cid = n].id)}",
    "c.{y: orders, w: c.{o: orders.oid, i: orders.total}}",
    "o.{id, share: total / sum(o.total)}",
    "o[(total = max(o.total)) ?? false]",
    "c.{id, open: count(o[status = \"open\"])}",
    "group(o, by: {cid}).{cid, t: sum(value.total)}",
    "o[status::int = 1].id",
    "any([\"1\"::int = 1, \"x\"::int = 1])",
    "c.orders.total::?int",
    "count(union(o.{x: status::?int}, o.{x: 1}))",
    "{a: 1, n: count(o)}",
    "count(o[total > 0])",
    "max(o.total)",
    "sum(o.score)",
    "o[total > limit].{id, double: total * 2}",
    "xs[it > 1]",
    "xs.{v: it, w: it * 2}",
    "c[(tier = 2) ?? false].orders",
    "c.orders[total > 5].{oid, total}",
    "c.orders.lines[it > 1]",
    "c.{name, big: orders[total > limit].oid, l: orders.lines[it > 1]}",
    "c[count(orders) > 0].{name, n: sum(orders.total)}",
    "c.addr.tags",
    "c.addr.{city, n: count(tags)}",
    "c.{name, city: addr.city, t: tier ?? 0, h: has_value(tier)}",
    "c.orders.note",
    "c.orders.{n: note::?int}",
    "c.{me: id, mine: o[cid = me].{id, total, rel: total - me}}",
    "c.{me: id, k: tier, x: orders[total > (k ?? 0)].{oid, k, me}}",
    "c.orders.{oid, ls: lines.{a: it, b: oid, c: count(lines)}}",
    "flatten(c.orders)",
    "flatten(c.orders.lines)",
    "flatten(c.orders[total > 5]).{oid}",
    "c.{me: id, two: [id, id + 1, limit], both: [orders, orders[total > 5]]}",
    "o.{id, l: [total, 1], s: {a: total, b: {c: id}}}",
    "c.{me: id, sorted: sort(orders, by: {total}), top: sort(orders, by: {total: desc(total)})[:1].oid}",
    "c.{f: orders[0], g: orders[-1].total, h: orders[1:].oid}",
    "distinct(o.cid)",
    "union_all(o.cid, xs)",
    "union(o.cid, xs)",
    "join(c.name, \",\")",
    "c.{s: split(name, \"n\")}",
    "o[status = \"open\"].{t: total::float}",
    "o.{t: total::text}",
    "xs::list(float)",
    "{a: xs, b: xs::list(float)}.b",
    "xs.{a: it, b: xs::list(float)}",
    "c.{name, n: name::?int}",
    "c.{l: orders.lines::list(list(float))}",
    "o[total / (cid - 1) > 1].id",
    "o.{q: total / (cid - 1)}",
    "o[total > 5][cid > 1].id",
    "o[total > 5 and cid < limit].{id, cid}",
    "{big: o[total > 5], small: o[total <= 5], n: count(o)}",
    "o[:2].id",
    "{t: sum(o.total)}.(o.{id, s: total / t})",
    "group(flatten(c.orders).{oid, total}, by: {total}).{total, n: count(value), ids: value.oid}",
    "c.{me: id, g: group(orders, by: {total}).{total, o: value.oid}}",
    "group(o, by: {cid}).{cid, big: value[total > limit].id}",
    "group(o, by: {status}).value[total > 5].id",
    "distinct(o.{cid, total})",
    "c.{me: id, d: distinct(o[cid = me].total), f: flatten(orders.lines)}",
    "sort(c, by: {name: desc(name)}).{id, orders: sort(orders, by: {total: desc(total)}).oid}",
    "(sort(o, by: {total}).{id, total})[total > 5].id",
    "o[total > 5].{id, x: xs[it > 1]}",
    "c.{me: id, t: orders.total, a: count(orders), b: orders.total[it > limit]}",
    "c.orders[count(lines) > 0].lines[0]",
    "c[(addr.city = \"Oslo\") ?? false].{name, addr}",
    "c.{name, tags: addr.tags.{t: it, name}}",
    "entries({a: limit, b: xs}::dynamic)",
    "{d: c::dynamic}.d.orders.total",
    "c.{v: {id, orders}::dynamic}.v.orders::?list(list(struct(total: int)))",
    "c.{me: id, r: recurse(id, n => xs[it = n])}",
    "recurse(xs, n => [n + 1][it < 6])",
    "c.{x: {y: orders.{z: total + 1}}}.x.y",
    "c.{v: tier ?? limit, w: orders.{u: total, t: tier}}",
    "o[total > 3].{id, n: count(o)}",
    "c.name | {n: it, m: count(it)}",
];

#[test]
fn review_queries() {
    let world = World::of(&shop());
    let queries: Vec<(&World, String)> = REVIEW.iter().map(|q| (&world, q.to_string())).collect();
    check(&queries);
}

#[test]
fn generated_queries() {
    let world = World::of(&shop());
    let mut rng = maintaining::Rng::new(7);
    let wanted = setting("NQL_MAINTAIN_GENERATED", 300);
    let mut queries = Vec::new();
    let mut tried = 0;
    while queries.len() < wanted && tried < wanted * 20 {
        tried += 1;
        let query = generated::query(&mut rng);
        if world.build(&query).is_some() {
            queries.push((&world, query));
        }
    }
    println!("generated {tried}, built {}", queries.len());
    check(&queries);
}

/// Queries of the rules that keep tables: groups whose first member goes,
/// ties in sorts, windows, errors that come and go, repeated elements.
const ORDERED: &[&str] = &[
    "group(o, by: {cid})",
    "group(o, by: {cid}).{cid, n: count(value), t: sum(value.total), lo: min(value.total)}",
    "group(o, by: {status, cid})",
    "group(o, by: {}).{n: count(value)}",
    "group(o, by: {score}).{score, ids: value.id}",
    "group(o, by: {k: status::int}).{k, ids: value.id}",
    "group(c, by: {tier}).{tier, o: value.orders.lines}",
    "group(c, by: {addr}).{addr, n: count(value)}",
    "group(c, by: {t: orders.total}).{t, first: value[0].id}",
    "group(o, by: {cid}).{cid, g: group(value, by: {total}).{total, ids: value.id}}",
    "group(group(o, by: {cid, total}), by: {total}).{total, c: value.cid, n: count(value.value)}",
    "group(o, by: {cid}).value[0].total",
    "group(o, by: {q: total / (cid - 1)}).value.id",
    "c.{me: id, g: group(orders, by: {note})}",
    "group(sort(o, by: {k: desc(total)}), by: {status})[:1]",
    "group(o[total > 3], by: {status}).value[:2].id",
    "sort(o, by: {total})",
    "sort(o, by: {k: desc(total), status: desc(status)}).id",
    "sort(c, by: {tier: desc(tier), name}).name",
    "sort(c, by: {a: addr.city})",
    "sort(o, by: {score: desc(score)})[:2]",
    "sort(o, by: {total: desc(total)})[:3].{id, total}",
    "sort(o, by: {total: desc(total)})[1:].id",
    "sort(o, by: {total})[-2:].id",
    "sort(o, by: {total})[1:-1].id",
    "sort(o, by: {k: status::int})[:1]",
    "sort(sort(o, by: {total}), by: {status}).{id, total, status}",
    "sort(xs)",
    "sort(desc(xs))",
    "c.{me: id, top: sort(orders, by: {total: desc(total)})[:1], last: sort(orders, by: {total})[-1]}",
    "c.orders[1:]",
    "c.orders[-2]",
    "c.{s: orders[limit:], t: orders[:(tier ?? 0)], u: orders[tier ?? 0]}",
    "o[limit - 4 : limit]",
    "o[limit - 4]",
    "o[0].total",
    "xs[-1]",
    "xs[1:3]",
    "c[0].orders[0].lines[0]",
    "c.orders.lines[0]",
    "c.addr.tags[0]",
    "sort(group(o, by: {cid}).{cid, t: sum(value.total)}, by: {t: desc(t)})[:2]",
    "count(o)",
    "sum(o.total)",
    "avg(o.total)",
    "min(o.total)",
    "max(o.status)",
    "min(o.score)",
    "max(o.(total / (cid - 1)))",
    "min(o.{k: status::int}.k)",
    "sum(o.(total / (cid - 1)))",
    "sum(o.{k: status::int}.k)",
    "avg(flatten(c.orders).total)",
    "any(o.(total > 6))",
    "all(o.(total / (cid - 1) > 1))",
    "count(c.addr)",
    "c.{n: count(orders), s: sum(orders.total), lo: min(orders.total), hi: max(orders.note ?? \"\")}",
    "c.orders.{n: count(lines), m: max(lines), a: avg(lines)}",
    "distinct(o.status)",
    "distinct(o.total)[:2]",
    "distinct(c.addr)",
    "distinct(c.orders)",
    "distinct(c.{t: orders.total, tier})",
    "distinct(o.{k: status::?int}.k)",
    "distinct(o.{k: status::int}.k)",
    "distinct(o.{total, l: [cid, total]})",
    "count(distinct(o.cid))",
    "c.{d: distinct(orders.total)}",
    "c.{d: distinct(flatten(orders.lines))[0]}",
    "union(xs, xs)",
    "union(o.cid, o.total)",
    "union(c.{id, l: orders.oid}, c.{id, l: orders.total})",
    "union_all(xs, xs)",
    "union_all(c.{id, l: orders.oid}, c.{id, l: orders.total})[1:]",
    "union_all(o[total > 5], o[cid = 1]).id",
    "c.{u: union_all(orders.total, orders.lines[0]), v: union(orders.total, xs)}",
    "sort(union_all(xs, o.total))[:3]",
    "{d: entries({a: limit}::dynamic), n: distinct(c.{v: addr::dynamic}.v)}",
    "o.total::list(float)",
    "o.status::list(int)",
    "o.status::?list(int)",
    "o.status::?list(int)[:2]",
    "c.{n: orders.note::list(int), m: orders.total::list(float)}",
    "c.{n: orders.note::?list(int)}",
    "c.{t: addr.tags::?list(int)}",
    "sum(o.total::list(float)[1:])",
    "xs::list(float)",
    "o.status::list(int)[0]",
    "o.(total / (cid - 1))::?list(float)",
    "o.(total / (cid - 1))::list(float)",
];

#[test]
fn ordered_queries() {
    let world = World::of(&shop());
    let queries: Vec<(&World, String)> = ORDERED.iter().map(|q| (&world, q.to_string())).collect();
    check(&queries);
}

// --- Links --------------------------------------------------------------------

/// A computed link: the letters of each key, whatever else changes.
struct Initials;

impl Reader for Initials {
    fn read(&self, keys: &[nql::package::Key], _: &Request, _: &Run) -> Result<Batches> {
        let rows = keys.iter().enumerate().flat_map(|(at, key)| {
            let Value::Text(name) = &key[0] else {
                panic!("a name");
            };
            let letters = name.chars().take(2);
            letters.map(move |c| (at, Value::Text(c.to_string().into())))
        });
        Ok(Batches::keyed(rows.collect::<Vec<_>>()))
    }

    fn describe(&self, _: &Request) -> String {
        "initials".to_string()
    }
}

/// A database with two tables and a relation between them, and a catalog entry
/// with a link to each.
/// With `feeds`, the tables have logs, and the relation from an order to its
/// customer reads through a reader of its own.
fn linked(feeds: bool) -> World {
    let int = |n| Value::Int(n);
    let customer = |id, name: &str| Value::Struct(vec![int(id), Value::Text(name.into())]);
    let order = |id, cid, total| Value::Struct(vec![int(id), int(cid), int(total)]);
    let customers = vec![customer(1, "Ann"), customer(2, "Bob"), customer(3, "Cy")];
    let orders = vec![
        order(1, 1, 5),
        order(2, 2, 7),
        order(3, 1, 5),
        order(4, 9, 9),
    ];
    let int_type = || primitive(&PrimitiveType::new("int"));
    let text = || primitive(&PrimitiveType::new("text"));
    let customers_record = record(
        "customer",
        vec![field("id", int_type()), field("name", text())],
    );
    let orders_record = record(
        "order",
        vec![
            field("id", int_type()),
            field("cid", int_type()),
            field("total", int_type()),
        ],
    );
    let feed = fed::log();
    let shared = |name: &str, rows: &[Value]| {
        let feed = feeds.then(|| feed(name, Names::Fields(vec!["id".to_string()])));
        Shared(Arc::new(Mutex::new(Value::List(rows.to_vec()))), feed)
    };
    let (customer_rows, order_rows) = (shared("customers", &customers), shared("orders", &orders));
    let customer_source = Source::new(list(customers_record.ty()), customer_rows.clone());
    let order_source = Source::new(list(orders_record.ty()), order_rows.clone());
    customers_record.relate(
        "orders",
        order_source.ty.clone(),
        &order_source,
        &[("id", "cid")],
    );
    customers_record.link(
        "initials",
        list(primitive(&PrimitiveType::new("text"))),
        &["name"],
        Initials,
    );
    // The same table read by another reader, where a feed says it is.
    let second = match feeds {
        true => Source::new(customer_source.ty.clone(), customer_rows.clone()),
        false => customer_source.clone(),
    };
    orders_record.relate(
        "customer",
        optional(customers_record.ty()),
        &second,
        &[("cid", "id")],
    );

    // The database: one struct whose tables are links with no key.
    let root = record("db", Vec::new());
    root.relate(
        "customers",
        customer_source.ty.clone(),
        &customer_source,
        &[],
    );
    root.relate("orders", order_source.ty.clone(), &order_source, &[]);
    let mut catalog = SchemaCatalog::new();
    catalog.register("db", root.ty(), Value::Struct(Vec::new()));
    let entries = vec![
        Entry {
            name: "db".to_string(),
            ty: root.ty(),
            value: Value::Struct(Vec::new()),
            shared: None,
        },
        Entry {
            name: "customers".to_string(),
            ty: customer_source.ty.clone(),
            value: Value::List(customers),
            shared: Some(customer_rows),
        },
        Entry {
            name: "orders".to_string(),
            ty: order_source.ty.clone(),
            value: Value::List(orders),
            shared: Some(order_rows),
        },
    ];
    World { catalog, entries }
}

const LINKED: &[&str] = &[
    "db.customers",
    "db.customers.{id, name, n: count(orders)}",
    "db.customers.{name, spent: sum(orders.total)}",
    "db.customers[count(orders) > 1].name",
    "db.customers.{name, o: orders[total > 5].id}",
    "db.orders.{id, who: customer.name}",
    "db.orders[total > 5].customer.{name}",
    "db.customers.orders.{total, c: customer.name}",
    "db.{n: count(customers), m: count(orders)}",
    "db.orders.total",
    "db.customers.{name, initials}",
    "db.customers[count(initials) > 1].initials",
    "db.orders.{id, i: customer.initials}",
    "db.customers.{id, r: recurse({id, name}, n => db.customers[id = n.id + 1].{id, name}, distinct: {k: id}).name}",
    "db.customers.{id, r: recurse(id, n => db.orders[cid = n].id)}",
    "db.customers.{name, o: sort(orders, by: {total: desc(total)})[:2].{total, who: customer.name}}",
    "group(db.orders, by: {cid}).{cid, n: count(value), t: sum(value.total)}",
    "db.customers.{id, r: recurse(orders, o => o.customer.orders, distinct: {k: id}).total}",
];

#[test]
fn linked_queries() {
    for world in [linked(false), linked(true)] {
        let queries: Vec<(&World, String)> =
            LINKED.iter().map(|q| (&world, q.to_string())).collect();
        check(&queries);
    }
}

// --- Fed tables, matches and flatten ------------------------------------------

/// `world` with the sources named read from a log.
fn fed_world(mut world: World, names: &[(&str, Names)]) -> World {
    let feed = fed::log();
    for entry in &mut world.entries {
        let Some((_, names)) = names.iter().find(|(name, _)| *name == entry.name) else {
            continue;
        };
        let rows = Arc::new(Mutex::new(entry.value.clone()));
        let shared = Shared(rows, Some(feed(&entry.name, names.clone())));
        let source = Source::new(entry.ty.clone(), shared.clone());
        world.catalog.register_source(&entry.name, source);
        entry.shared = Some(shared);
    }
    world
}

fn by_id() -> Names {
    Names::Fields(vec!["id".to_string()])
}

/// Rows with keys that are null, NaN, floats and repeated.
fn keys() -> SchemaCatalog {
    let int = || scalar_json("int", false);
    let maybe = || scalar_json("int", true);
    let float = || scalar_json("float", false);
    let item = struct_json(&[("n", int()), ("k", maybe()), ("f", float())], false);
    let parent = struct_json(
        &[
            ("id", int()),
            ("k", maybe()),
            ("f", float()),
            ("items", list_json("items", item)),
        ],
        false,
    );
    let target = struct_json(
        &[
            ("id", int()),
            ("k", maybe()),
            ("f", float()),
            ("name", scalar_json("text", false)),
        ],
        false,
    );
    let entries = [
        entry_json(
            "p",
            list_json("p", parent),
            r#"[
              {"id":1,"k":1,"f":{"float":1.0},"items":[
                {"n":1,"k":1,"f":{"float":1.0}},{"n":2,"k":null,"f":{"float":"nan"}},
                {"n":3,"k":1,"f":{"float":2.5}}]},
              {"id":2,"k":null,"f":{"float":"nan"},"items":[]},
              {"id":3,"k":2,"f":{"float":2.0},"items":[{"n":1,"k":2,"f":{"float":2.0}}]}]"#,
        ),
        entry_json(
            "t",
            list_json("t", target),
            r#"[{"id":1,"k":1,"f":{"float":1.0},"name":"a"},
                {"id":2,"k":null,"f":{"float":"nan"},"name":"b"},
                {"id":3,"k":1,"f":{"float":2.0},"name":"a"},
                {"id":4,"k":2,"f":{"float":2.5},"name":"c"}]"#,
        ),
    ];
    load_catalog_text(&format!("[{}]", entries.join(",")))
}

const KEYS: &[&str] = &[
    "p.{me: id, a: k, m: t[(k = a) ?? false]}",
    "p.{me: k, m: t[(k = me) ?? false].{id, name}}",
    "p.{me: f, m: t[f = me].id}",
    "p.{me: id, a: k, m: t[(k = a) ?? false and id > me].name}",
    "p.{me: id, m: t[id = me and f > 0.0].id}",
    "p.{me: id, m: t[k::int = me].id}",
    "p.{me: id, m: t[10 // (id - 2) = me].id}",
    "p.{me: f, m: t[(id / (k ?? 0))::int = me].id}",
    "p.{me: id, n: count(t[(k = me) ?? false])}",
    "p.{me: id, c: k, first: t[(k = c) ?? false][0].name}",
    "p.{me: id, a: f, m: t[f = a and id = me]}",
    "p[id > 1].{me: id, m: t[id = me]}",
    "t.{me: k, same: t[(k = me) ?? false].id}",
    "p.{x: items.{v: n, peers: items[n = v].f}}",
    "p.{x: items.{v: f, peers: items[f = v].n}}",
    "p.{x: items.{v: k, peers: items[(k = v) ?? false]}}",
    "p.{x: items.{v: n, m: t[id = v].name}}",
    "p.{me: id, x: items.{v: n, peers: items[n = v and n < me].n}}",
    "flatten(p.items)",
    "flatten(p.items).{n, k}",
    "count(flatten(p.items))",
    "p.{id, all: flatten(items.{two: [n, k ?? 0]}.two)}",
    "flatten(p.{xs: items.{y: [n, n + 1]}.y}.xs)",
    "flatten(p.items.{x: [n][it / (n - 2) > 0]}.x)",
    "flatten(p.{x: items.n[it / (it - 3) > 0]}.x)",
    "flatten(p[id != 2].items).f",
    "p.{me: id, m: flatten(t[(k = me) ?? false].{l: [id, k]}.l)}",
    "{a: flatten(p.items), b: p.{me: id, m: t[id = me]}}",
];

#[test]
fn matched_keys() {
    let plain = World::of(&keys());
    let fed = fed_world(World::of(&keys()), &[("p", by_id()), ("t", by_id())]);
    let mut queries = Vec::new();
    for world in [&plain, &fed] {
        queries.extend(KEYS.iter().map(|q| (world, q.to_string())));
    }
    check(&queries);
}

/// The queries above do reach a match of each kind of depth.
#[test]
fn matched_keys_zip() {
    let world = World::of(&keys());
    let mut depths = std::collections::BTreeSet::new();
    for query in KEYS {
        let Some(built) = world.build(query) else {
            continue;
        };
        let out = lifted_out(&built.plan, built.root);
        let made = matches(&out.plan, out.root);
        for id in post_order(&made.plan, made.root) {
            if let NodeKind::Match {
                zip_depth, depth, ..
            } = made.plan.kind(id)
            {
                depths.insert((*zip_depth, *depth));
            }
        }
    }
    assert!(depths.contains(&(0, 1)), "{depths:?}");
    assert!(depths.iter().any(|&(zip, _)| zip > 0), "{depths:?}");
}

#[test]
fn fed_queries() {
    let keyed = fed_world(World::of(&shop()), &[("c", by_id()), ("o", by_id())]);
    let whole = fed_world(
        World::of(&shop()),
        &[("c", Names::Whole), ("o", Names::Whole)],
    );
    let grown = fed_world(
        World::of(&shop()),
        &[("c", Names::Given), ("o", Names::Given)],
    );
    let mut queries = Vec::new();
    for world in [&keyed, &whole, &grown] {
        queries.extend(REVIEW.iter().map(|q| (world, q.to_string())));
    }
    check(&queries);
}

/// A log that says a row is there twice ends the view, naming the table.
#[test]
fn a_second_row_of_a_key_is_an_error() {
    let world = fed_world(World::of(&shop()), &[("o", by_id())]);
    let built = world.build("o.id").unwrap();
    let options = ViewOptions {
        whole: true,
        moves: None,
        every_node: false,
    };
    let mut view = View::new(&built.plan, built.root, &world.catalog, options).unwrap();
    let source = view.sources().next().unwrap().id;
    let row = Value::Struct(vec![
        Value::Int(7),
        Value::Int(1),
        Value::Int(2),
        Value::Text("open".into()),
        Value::Float(0.0),
    ]);
    let twice = vec![RowChange::Insert(row.clone()), RowChange::Insert(row)];
    let change = SourceChange::Table(TableChange::Rows(twice));
    let error = view.step(vec![(source, change)]).unwrap_err();
    assert_eq!(
        error.0,
        "source 'o': table 'o': a row of the key 7 is there"
    );
}

// --- Why ----------------------------------------------------------------------

#[test]
fn why_names_what_a_value_depends_on() {
    let corpus: serde_json::Value = serde_json::from_str(CORPUS).unwrap();
    let catalogs: Vec<(String, World)> = load_catalogs(CORPUS)
        .iter()
        .map(|(name, catalog)| (name.clone(), World::of(catalog)))
        .collect();
    let world = |name: &str| &catalogs.iter().find(|(n, _)| n == name).unwrap().1;
    let mut queries = Vec::new();
    for family in corpus["families"].as_array().unwrap() {
        let catalog = family["catalog"].as_str().unwrap();
        for query in family["queries"].as_array().unwrap() {
            queries.push((world(catalog), query.as_str().unwrap().to_string()));
        }
    }
    let shop = World::of(&shop());
    let review = REVIEW.iter().chain(ORDERED);
    queries.extend(review.map(|q| (&shop, q.to_string())));
    let mut rng = maintaining::Rng::new(11);
    let wanted = setting("NQL_MAINTAIN_GENERATED", 150);
    let built = std::iter::repeat_with(|| generated::query(&mut rng))
        .take(wanted * 20)
        .filter(|query| shop.build(query).is_some())
        .take(wanted);
    queries.extend(built.map(|query| (&shop, query)));
    // A value is what it is with every unnamed row gone, too, unless the query
    // picks by position or compares a row with what other rows come to.
    maintaining::why::check(&queries, |query| {
        let others = [
            "count(", "max(", "min(", "single(", "[0", "[1", "[-", "[:", "[limit",
        ];
        !others.iter().any(|other| query.contains(other))
    });
}

// --- Sessions ------------------------------------------------------------------

/// Events whose times are often equal, exactly the gap of 10 s apart, a second
/// more, and far enough that one time between two of them joins their
/// sessions.
fn events() -> SchemaCatalog {
    let int = || primitive(&PrimitiveType::new("int"));
    let ts = primitive(&PrimitiveType::new("timestamp"));
    let row = NqlType::structure(
        vec![
            field("id", int()),
            field("user", int()),
            field("ts", ts),
            field("v", int()),
        ],
        false,
    );
    let times = [0, 0, 10, 21, 30, 40, 51, 61, 61, 80, 90, 100];
    let rows = times.iter().enumerate().map(|(i, &secs)| {
        let at = Timestamp { secs, nanos: 0 };
        let n = i as i64;
        Value::Struct(vec![
            Value::Int(n),
            Value::Int(n % 3),
            Value::Timestamp(at),
            Value::Int(n * 7 % 5),
        ])
    });
    let mut catalog = SchemaCatalog::new();
    catalog.register("events", list(row), Value::List(rows.collect()));
    catalog
}

const SESSIONS: &[&str] = &[
    r#"sessions(events, at: ts, gap: "10 seconds")"#,
    r#"sessions(events, at: ts, gap: "10 seconds").{start, end, n: count(value), s: sum(value.v)}"#,
    r#"sessions(events, at: ts, gap: "0 seconds").{start, ids: value.id}"#,
    r#"sessions(events[v > 1], at: ts, gap: "10 seconds").value.{id, twice: v * 2}"#,
    r#"sessions(events, at: add_seconds(ts, 100 // v), gap: "10 seconds").{start, ids: value.id}"#,
    r#"sessions(events, at: ts, gap: "10 seconds")[0].value"#,
    r#"sessions(events, at: ts, gap: "10 seconds")[-1].{end, n: count(value)}"#,
    r#"group(events, by: {user}).{user, s: sessions(value, at: ts, gap: "10 seconds")}"#,
    r#"flatten(group(events, by: {user}).(sessions(value, at: ts, gap: "10 seconds").{user, start, end, n: count(value)}))"#,
    r#"(sessions(events, at: ts, gap: "10 seconds").{start, n: count(value)})[n > 1]"#,
];

#[test]
fn sessions_queries() {
    let world = World::of(&events());
    let queries: Vec<(&World, String)> = SESSIONS.iter().map(|q| (&world, q.to_string())).collect();
    for (world, query) in &queries {
        assert!(world.build(query).is_some(), "{query} does not build");
    }
    check_runs(&queries, 8, 30);
}
