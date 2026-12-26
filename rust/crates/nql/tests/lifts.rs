//! The rewrite that does work before a lift (`optimize::lifted_out`), followed
//! as in a session by `optimize::push_down`, against the plan as built: on the
//! corpus and on generated queries, on catalogs whose lists are cut to none,
//! one or two elements, the two give the same.

#[allow(dead_code)]
mod common;

use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};

use nql::exec::describe_result_checked;
use nql::optimize::{lifted_out, push_down};
use nql::plan::builder::{Builder, Built};
use nql::plan::catalog::SchemaCatalog;
use nql::plan::format::{format_lqp, TypeFormatter};
use nql::plan::node::{NodeId, NodeKind, Plan};
use nql::plan::slots::post_order;
use nql::stdlib::corpus::load_catalogs;
use nql::stdlib::function_catalog;
use nql::stdlib::types::type_catalog;
use nql::syntax::parser::parse;
use nql::types::element::Kind;
use nql::types::ty::{list_depth, NqlType};
use nql::types::value::Value;
use serde_json::Value as Json;

/// `value` with each list at `level` lists in or deeper cut to `length`
/// elements. Lists of one alignment are cut alike.
fn cut(value: &Value, ty: &NqlType, level: usize, length: usize) -> Value {
    match (value, &ty.kind) {
        (Value::List(items), Kind::List(list)) => {
            let keep = if level == 0 { length } else { items.len() };
            let inner = level.saturating_sub(1);
            let items = items.iter().take(keep);
            Value::List(items.map(|v| cut(v, &list.item, inner, length)).collect())
        }
        (Value::Struct(values), Kind::Struct(s)) => Value::Struct(
            values
                .iter()
                .zip(&s.fields)
                .map(|(v, field)| cut(v, &field.ty, level, length))
                .collect(),
        ),
        _ => value.clone(),
    }
}

/// The catalog as it is, and with its lists cut: all, or those inside rows.
fn shapes(catalog: &SchemaCatalog) -> Vec<SchemaCatalog> {
    let mut shapes = vec![catalog.clone()];
    for (level, length) in [(0, 0), (0, 1), (0, 2), (1, 0), (1, 1)] {
        let mut shaped = catalog.clone();
        for name in catalog.names() {
            let ty = catalog.get_type(name).expect("a source").clone();
            let value = catalog.get_value(name).expect("a value").clone();
            shaped.register(name, ty.clone(), cut(&value, &ty, level, length));
        }
        shapes.push(shaped);
    }
    shapes
}

/// The lifts that copy a list into rows.
fn lifted_lists(plan: &Plan, root: NodeId) -> usize {
    let copies = |id: &NodeId| match plan.kind(*id) {
        NodeKind::Lift {
            producer,
            zip_depth,
            ..
        } => list_depth(plan.ty(*producer)) > *zip_depth,
        _ => false,
    };
    post_order(plan, root)
        .iter()
        .filter(|id| copies(id))
        .count()
}

fn lift_out(built: &mut Built) {
    built.rewrite(lifted_out(&built.plan, built.root));
}

#[derive(Default)]
struct Tally {
    ran: usize,
    moved: usize,
}

/// Runs `query` as built and rewritten, and asserts they give the same.
fn compare(catalog: &SchemaCatalog, query: &str, tally: &mut Tally) {
    let functions = function_catalog();
    let types = type_catalog();
    let Ok(ast) = parse(query) else {
        return;
    };
    let build = || Builder::new(catalog, &functions, &types).build(&ast);
    let Ok(Ok(plain)) = catch_unwind(AssertUnwindSafe(build)) else {
        return;
    };
    let mut rewritten = build().expect("it built once");
    catch_unwind(AssertUnwindSafe(|| lift_out(&mut rewritten)))
        .unwrap_or_else(|_| panic!("rewriting {query}"));
    catch_unwind(AssertUnwindSafe(|| {
        push_down(&mut rewritten.plan, rewritten.root, catalog)
    }))
    .unwrap_or_else(|_| panic!("optimizing {query}"));
    let run = |built: &nql::plan::builder::Built| {
        catch_unwind(AssertUnwindSafe(|| {
            describe_result_checked(&built.plan, built.root, catalog)
        }))
    };
    let Ok(expected) = run(&plain) else {
        return;
    };
    let got = run(&rewritten).unwrap_or_else(|_| panic!("running {query}"));
    assert_eq!(got, expected, "{query}");
    // Two builds mint their own alignments, which are named as first seen.
    let written =
        |built: &nql::plan::builder::Built| TypeFormatter::new().format(built.plan.ty(built.root));
    assert_eq!(written(&rewritten), written(&plain), "{query}");
    tally.ran += 1;
    let text = |built: &nql::plan::builder::Built| {
        format_lqp(&built.plan, built.root, &mut TypeFormatter::new())
    };
    if text(&plain) != text(&rewritten) {
        tally.moved += 1;
    }
}

const CORPUS: &str = include_str!("../../../corpus/corpus.json");

#[test]
fn the_corpus_gives_the_same() {
    let corpus: Json = serde_json::from_str(CORPUS).expect("JSON");
    let catalogs: BTreeMap<String, Vec<SchemaCatalog>> = load_catalogs(CORPUS)
        .iter()
        .map(|(name, catalog)| (name.clone(), shapes(catalog)))
        .collect();
    let mut tally = Tally::default();
    for family in corpus["families"].as_array().expect("families") {
        let shaped = &catalogs[family["catalog"].as_str().expect("a catalog")];
        for query in family["queries"].as_array().expect("queries") {
            for catalog in shaped {
                compare(catalog, query.as_str().expect("a query"), &mut tally);
            }
        }
    }
    assert!(tally.ran > 5000, "{} ran", tally.ran);
    assert!(tally.moved > 100, "{} moved", tally.moved);
}

/// Each list of the library's catalog, as a name, with a number of each of its
/// elements `e`.
const LISTS: [(&str, &str); 7] = [
    ("xs", "e"),
    ("none", "e"),
    ("marks", "e"),
    ("floats", "e"),
    ("customers", "e.top"),
    ("customers.orders", "count(e)"),
    ("grid", "count(e)"),
];

/// Queries of a list `L` in whose rows work is done on the whole list: `{of}`
/// is the number of an element, `it`.
const BODIES: [&str; 52] = [
    "L.(sum(L.(e => {of})))",
    "L.(e => {of} + sum(L.(e => {of})))",
    "L.(e => {of} / sum(L.(e => {of})))",
    "L.(e => {of} // sum(L.(e => {of})))",
    "L.(count(L))",
    "L.(max(L.(e => {of})))",
    "L.(avg(L.(e => {of})))",
    "L.(e => {of} > (max(L.(e => {of})) ?? 0))",
    "L.(e => {of} > max(L.(e => {of}))!)",
    "L.(L.(e => {of})[0])",
    "L.(L.(e => {of})[5])",
    "L.(e => L.(e => {of})[{of}])",
    "L.(sort(L.(e => {of}))[0])",
    "L.(sort(L, by: (e => {of}))[1:])",
    "L.(distinct(L.(e => {of})))",
    "L.(count(distinct(L)))",
    "L.(sum(L.(e => {of} * 2)))",
    "L.(sum(L.(e => 10 // ({of} - 1))))",
    "count(L.(sum(L.(e => 10 // ({of} - 1)))))",
    "L.(count(L.(e => {of} / 0)))",
    "L.{n: count(L), s: sum(L.(e => {of}))}",
    "L.{*, share: 1}.(share)",
    "L.(L.(e => {value: {of}}).value)",
    "L.(count(L[0:2]))",
    "L.(e => L.(o => ({of}) + 0))",
    "L.(count(L.(e => {of}::float)))",
    "L.(sum(L.(e => ({of}) ?? 0)))",
    "L.(count(L.(e => has_value({of}))))",
    "L.(any(L.(e => {of} > 1)))",
    "L.(group(L.(e => {n: {of}}), by: {n}))",
    "L.(count(flatten([L.(e => {of}), [1]])))",
    "L.(count([sum(L.(e => {of})), 1]))",
    "L.(e => {of} - min(L.(e => {of})) ?? 0)",
    "{all: L}.(count(all.(sum(all.(e => {of})))))",
    "{all: L}.all.(e => {of})",
    "L.(L.(sum(L.(e => {of}))))",
    "L.(e => L.(o => sum(L.(e => {of})) + 1))",
    "L.(count(L[count(L) - 1:]))",
    "L.(sum(xs.(it * 2)) + count(customers.orders))",
    "L.{t: xs[0], u: (xs[9] ?? sum(xs)), v: sum(customers.orders.total)}",
    // Two levels of rows, and what is inside each.
    "L.(e => grid.(g => sum(L.(e => {of})) + count(g)))",
    "grid.(g => L.(e => sum(g) + max(L.(e => {of}))!))",
    "grid.(g => g.(it / sum(g)))",
    "customers.(c => L.(e => count(c.orders) + sum(L.(e => {of}))))",
    "customers.(count(orders.(id + sum(orders.id) + sum(xs))))",
    "L.(union(L.(e => {of}), xs))",
    "L.(union_all(xs, [1])[count(xs) - 1])",
    "L.(marks.(it ?? sum(marks)))",
    "L.(count(has_value(marks[9])))",
    "L.(concat(\"a\", join(customers.name, \"-\")))",
    "L.(xs.(it * 2)::list(float))",
    "L.({a: xs}::dynamic.a[0])",
];

#[test]
fn generated_queries_give_the_same() {
    let shaped = shapes(&common::catalog());
    let mut tally = Tally::default();
    for (list, number) in LISTS {
        for body in BODIES {
            // `e` in a body is the element; a lambda names it.
            let of = number.to_string();
            let query = body.replace("{of}", &of).replace('L', list);
            for catalog in &shaped {
                compare(catalog, &query, &mut tally);
            }
        }
    }
    assert!(tally.ran > 800, "{} ran", tally.ran);
    assert!(tally.moved > 500, "{} moved", tally.moved);
}

/// A list, and the fields of its elements a condition may cast.
const JOINED: [(&str, [&str; 2]); 2] = [
    ("flatten(customers.orders)", ["total", "id"]),
    ("customers", ["top", "name"]),
];

/// What rows may be looked up for: a number of each row, `x`, which is null in
/// some rows of `marks`.
const ROWS: [(&str, &str); 4] = [
    ("xs", "x"),
    ("marks", "x"),
    ("none", "x"),
    ("customers.orders", "x.total"),
];

/// A condition of a field `f` and a value `v` with casts.
const CONDITIONS: [&str; 10] = [
    "f::text = v::text",
    "v::text = f::text",
    "f::text = v::text?",
    "f::text? = v::text",
    "(f::text? = v::text?) ?? false",
    "f::float = v::float",
    "f::int::text = v::text",
    "f::text = v::int::text",
    "f::text = v::text and f::float = v::float",
    "(f::text = v::text) ?? false",
];

#[test]
fn joins_on_cast_fields_give_the_same() {
    let shaped = shapes(&common::catalog());
    let mut tally = Tally::default();
    let mut looked_up = 0;
    for (list, fields) in JOINED {
        for field in fields {
            for (rows, value) in ROWS {
                for condition in CONDITIONS {
                    // Marks first, as a field's name may hold either letter.
                    let condition = condition.replace('f', "{f}").replace('v', "{v}");
                    let condition = condition.replace("{f}", field).replace("{v}", value);
                    let join = format!("{rows}.(x => count({list}[{condition}]))");
                    // With `recurse` the plan is not rewritten.
                    let queries = [
                        join.clone(),
                        format!("{{r: count(recurse(xs[:1], e => xs[it > e])), b: {join}}}"),
                    ];
                    for query in &queries {
                        for catalog in &shaped {
                            compare(catalog, query, &mut tally);
                        }
                        looked_up += usize::from(is_looked_up(&shaped[0], query));
                    }
                }
            }
        }
    }
    assert!(tally.ran > 1000, "{} ran", tally.ran);
    assert!(looked_up > 60, "{looked_up} looked up");
}

/// Whether the session's plan of `query` has a lookup.
fn is_looked_up(catalog: &SchemaCatalog, query: &str) -> bool {
    let functions = function_catalog();
    let types = type_catalog();
    let ast = parse(query).expect("parses");
    let Ok(mut built) = Builder::new(catalog, &functions, &types).build(&ast) else {
        return false;
    };
    lift_out(&mut built);
    push_down(&mut built.plan, built.root, catalog);
    post_order(&built.plan, built.root)
        .iter()
        .any(|id| matches!(built.plan.kind(*id), NodeKind::Lookup(_)))
}

#[test]
fn a_list_is_not_copied_into_its_own_rows() {
    let catalog = common::catalog();
    let functions = function_catalog();
    let types = type_catalog();
    for query in [
        "xs.(it / sum(xs))",
        "xs.(sum(xs.(it * 2)))",
        "xs.(it > max(xs)!)",
        "xs.(it > xs[0]!)",
        "xs[it > max(xs)!]",
        "xs[it = sum(xs.(it - 1))]",
        "xs.(sort(xs)[0])",
        "xs.(it + (sort(distinct(xs))[0] ?? 0))",
        "xs.(count(xs::list(int)))",
        "{ms: xs}.(count(ms.(it / sum(ms))))",
        "customers.(count(orders.(id / sum(orders.id))))",
    ] {
        let ast = parse(query).expect("parses");
        let mut built = Builder::new(&catalog, &functions, &types)
            .build(&ast)
            .unwrap_or_else(|error| panic!("{query}: {}", error.message));
        lift_out(&mut built);
        assert_eq!(lifted_lists(&built.plan, built.root), 0, "{query}");
    }
}

#[test]
fn a_join_on_a_cast_field_is_looked_up() {
    let catalog = common::catalog();
    for query in [
        "xs.(x => count(flatten(customers.orders)[id::text = x::text]))",
        "xs.(x => count(customers[top::float::text = x::text]))",
    ] {
        assert!(is_looked_up(&catalog, query), "{query}");
    }
}

/// A null that a cast's target has no `?` for is an error under a lookup too,
/// with the rows' `recurse` or without.
#[test]
fn a_lookup_does_not_pass_a_null_through_a_cast() {
    let catalog = common::catalog();
    // The null of the list's element, and of the row's key.
    let of_field = "{all: flatten(customers.orders)}.(xs.(x => count(all[total::text = x::text])))";
    let of_key = "customers.orders.(o => count(customers[top::text = o.total::text]))";
    let queries = [of_field, of_key].into_iter().flat_map(|join| {
        let with_recurse = format!("{{r: count(recurse(xs[:1], e => xs[it > e])), b: {join}}}");
        [join.to_string(), with_recurse]
    });
    for query in queries {
        assert!(is_looked_up(&catalog, &query), "{query}");
        let mut built = Builder::new(&catalog, &function_catalog(), &type_catalog())
            .build(&parse(&query).expect("parses"))
            .expect("builds");
        lift_out(&mut built);
        push_down(&mut built.plan, built.root, &catalog);
        let (_, text) = describe_result_checked(&built.plan, built.root, &catalog);
        assert!(text.contains("not optional, but found null"), "{text}");
    }
}
