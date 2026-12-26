//! The reader against nql in memory: every query and request that it takes
//! must give what running it on the rows gives.

use std::path::{Path, PathBuf};

use nql::package::prelude::*;
use nql::package::{list, primitive, Aggregation, Run};
use nql::session::Session;
use nql::types::decimal::Decimal;

fn text(t: &str) -> Value {
    Value::Text(t.into())
}

/// Rows with everything that SQL and NQL could differ on.
fn row(i: i64) -> Value {
    let floats = [
        1.5,
        f64::NAN,
        -0.0,
        0.0,
        f64::INFINITY,
        -2.5,
        -f64::NAN,
        3.0,
    ];
    let maybe = |v: Value| if i % 7 == 3 { Value::Null } else { v };
    Value::Struct(vec![
        Value::Int(i),
        Value::Int(i % 5),
        maybe(Value::Int(i % 11 - 5)),
        Value::Int(if i % 50 == 0 { i64::MAX - 1 } else { i }),
        Value::Float(floats[i as usize % floats.len()]),
        maybe(Value::Float(floats[(i as usize / 3) % floats.len()])),
        Value::Decimal(Decimal::from_parts(i128::from(i % 13) - 6, 2).unwrap()),
        maybe(text(["b", "a", "é", "", "ab", "B"][i as usize % 6])),
        Value::Bool(i % 3 == 0),
        Value::Date((i % 9) as i32),
    ])
}

fn row_type() -> NqlType {
    let ty = |name: &str| primitive(&PrimitiveType::new(name));
    let decimal = primitive(&nql_arrow::package().type_named("decimal(10,2)").unwrap());
    let maybe = nql::package::optional;
    NqlType::structure(
        vec![
            FieldDef::new("id", ty("int")),
            FieldDef::new("g", ty("int")),
            FieldDef::new("n", maybe(ty("int"))),
            FieldDef::new("big", ty("int")),
            FieldDef::new("x", ty("float")),
            FieldDef::new("y", maybe(ty("float"))),
            FieldDef::new("d", decimal),
            FieldDef::new("s", maybe(ty("text"))),
            FieldDef::new("b", ty("bool")),
            FieldDef::new("day", ty("date")),
        ],
        false,
    )
}

fn write(path: &Path, rows: Vec<Value>) {
    let options = Options::at(path.to_str().unwrap()).with("row_group_rows", 40);
    let mut writer = nql_arrow::parquet().create(options).unwrap();
    writer.begin(&list(row_type())).unwrap();
    writer.write(rows).unwrap();
    writer.finish().unwrap();
}

/// `t` is three files, `g` the groups a link reads rows by.
fn data(test: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(test);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("t")).unwrap();
    write(&dir.join("t/0.parquet"), (0..100).map(row).collect());
    write(&dir.join("t/1.parquet"), (100..101).map(row).collect());
    write(&dir.join("t/2.parquet"), (101..400).map(row).collect());
    dir
}

fn session(package: &str, path: &Path) -> Session {
    let mut session = Session::new().with(nql_datafusion::package());
    let options = Options::at(path.to_str().unwrap());
    if package == "datafusion" {
        let source = nql_datafusion::open_table(path.to_str().unwrap()).unwrap();
        session.bind("t", source);
    } else {
        let mut files = nql_arrow::parquet()
            .open(options, &Context::none())
            .unwrap();
        files.ty = nql_datafusion::with_standard_types("t", &files).unwrap();
        session.bind("t", files);
    }
    session
}

fn run(session: &Session, query: &str) -> std::result::Result<String, String> {
    let prepared = session.prepare(query).map_err(|e| e.message)?;
    let value = prepared.run().map_err(|e| e.message)?;
    Ok(format!("{value:?}"))
}

#[test]
fn queries_give_what_memory_gives() {
    let dir = data("queries").join("t");
    let memory = session("parquet", &dir).without_pushdown();
    let through = session("datafusion", &dir);
    let mut filters = Vec::new();
    for column in ["x", "y"] {
        for operator in ["=", "!=", "<", "<=", ">", ">="] {
            for literal in ["0.0", "-0.0", "1.5", "-2.5", "3.0", "100.0"] {
                filters.push(format!("{column} {operator} {literal}"));
            }
            filters.push(format!("not ({column} {operator} 1.5)"));
            filters.push(format!("x {operator} y"));
        }
    }
    for operator in ["=", "!=", "<", "<=", ">", ">="] {
        for side in [
            "g 2", "n 0", "big 200", "d 0.01", "s \"b\"", "s \"\"", "id 399",
        ] {
            let (column, literal) = side.split_once(' ').unwrap();
            filters.push(format!("{column} {operator} {literal}"));
            filters.push(format!("{literal} {operator} {column}"));
        }
    }
    filters.extend(
        [
            "b",
            "not b",
            "b or n > 0",
            "n > 0 and s = \"a\"",
            "not (n > 0 or x > 0.0)",
            "has_value(n)",
            "starts_with(s, \"a\")",
            "contains(s, \"b\")",
        ]
        .map(String::from),
    );
    let mut queries = Vec::new();
    for filter in &filters {
        queries.push(format!("t[{filter}].id"));
        queries.push(format!("count(t[{filter}])"));
        queries.push(format!("sum(t[{filter}].g)"));
    }
    for aggregate in ["sum", "min", "max", "avg"] {
        for column in ["g", "big", "x", "d", "s", "day"] {
            queries.push(format!("{aggregate}(t.{column})"));
            queries.push(format!("{aggregate}(t[id > 1000].{column})"));
        }
    }
    queries.extend(
        [
            "any(t.b)",
            "all(t.b)",
            "any(t[id > 1000].b)",
            "sum(t[has_value(n)].n)",
        ]
        .map(String::from),
    );
    let (mut ran, mut pushed, mut different) = (0, 0, Vec::new());
    for query in &queries {
        let expected = run(&memory, query);
        let got = run(&through, query);
        ran += usize::from(expected.is_ok());
        if let Ok(prepared) = through.prepare(query) {
            let plan = prepared.explain();
            pushed += usize::from(plan.contains("where") || plan.contains("aggregate"));
        }
        if expected != got {
            different.push(format!(
                "{query}\n  memory {expected:.200?}\n  datafusion {got:.200?}"
            ));
        }
    }
    println!(
        "{} queries, {ran} run, {pushed} with work pushed",
        queries.len()
    );
    assert!(
        different.is_empty(),
        "{} differ:\n{}",
        different.len(),
        different[..different.len().min(12)].join("\n")
    );
}

/// The requests the planner does not make yet: order, limit, keys.
#[test]
fn order_limit_and_keys_give_what_memory_gives() {
    let dir = data("requests").join("t");
    let source = nql_datafusion::open_table(dir.to_str().unwrap()).unwrap();
    let memory = session("parquet", &dir).without_pushdown();
    let ty = row_type();
    let record = ty.kind.as_struct().unwrap();
    let field = |name: &str| {
        let primitive = record.get_field(name).ty.kind.as_primitive().unwrap();
        RowExpr::Field(name.to_string(), primitive.clone())
    };
    let read = |keys: &[Vec<Value>], request: &Request| {
        assert_eq!(
            source.reader.accept(request),
            Accept::Exactly,
            "{request:?}"
        );
        let batches = source.reader.read(keys, request, &Run::new()).unwrap();
        let mut rows = vec![Vec::new(); keys.len()];
        for batch in batches {
            for (key, row) in batch.unwrap().into_keyed() {
                let Value::Struct(mut values) = row else {
                    panic!()
                };
                rows[key].push(values.remove(0));
            }
        }
        rows
    };
    let expected = |query: &str| {
        let Value::List(ids) = memory.prepare(query).unwrap().run().unwrap() else {
            panic!("a list");
        };
        ids
    };
    let ids = Some(vec!["id".to_string()]);
    for column in ["g", "n", "big", "x", "y", "d", "s", "b", "day"] {
        for direction in [Direction::Ascending, Direction::Descending] {
            for (skip, take) in [(0, None), (0, Some(10)), (7, Some(100))] {
                let limit = take.map(|take| Limit {
                    skip,
                    take: Some(take),
                });
                let request = Request {
                    order: vec![(field(column), direction)],
                    limit,
                    fields: ids.clone(),
                    ..Request::default()
                };
                let desc = match direction {
                    Direction::Ascending => format!("asc({column})"),
                    Direction::Descending => format!("desc({column})"),
                };
                let slice = take.map_or(String::new(), |take| format!("[{skip}:{}]", skip + take));
                let query = format!("sort(t, by: {{k: {desc}}}){slice}.id");
                assert_eq!(
                    read(&[Vec::new()], &request)[0],
                    expected(&query),
                    "{query}"
                );
            }
        }
    }
    // A limit alone gives the first rows.
    let request = Request {
        limit: Some(Limit {
            skip: 95,
            take: Some(10),
        }),
        fields: ids.clone(),
        ..Request::default()
    };
    assert_eq!(read(&[Vec::new()], &request)[0], expected("t[95:105].id"));
    // Keys: each group's rows, in order, and its aggregates.
    let keys: Vec<Vec<Value>> = [3, 0, 99].map(|g| vec![Value::Int(g)]).into();
    for limit in [
        None,
        Some(Limit {
            skip: 1,
            take: Some(3),
        }),
    ] {
        for order in [vec![], vec![(field("s"), Direction::Descending)]] {
            let request = Request {
                by: vec!["g".into()],
                order: order.clone(),
                limit,
                filter: vec![RowExpr::Call(
                    ">".into(),
                    vec![
                        field("id"),
                        RowExpr::Literal(Value::Int(20), PrimitiveType::new("int")),
                    ],
                    PrimitiveType::bool(),
                )],
                fields: ids.clone(),
                aggregate: None,
            };
            let rows = read(&keys, &request);
            for (key, rows) in keys.iter().zip(rows) {
                let Value::Int(g) = key[0] else { panic!() };
                let mut query = format!("t[g = {g} and id > 20]");
                if !order.is_empty() {
                    query = format!("sort({query}, by: {{k: desc(s)}})");
                }
                if limit.is_some() {
                    query = format!("{query}[1:4]");
                }
                assert_eq!(rows, expected(&format!("{query}.id")), "{query}");
            }
        }
    }
    let count = Aggregation {
        name: "count".into(),
        function: "count".into(),
        operand: None,
        ty: PrimitiveType::new("int"),
    };
    let sum = Aggregation {
        name: "sum".into(),
        function: "sum".into(),
        operand: Some(field("big")),
        ty: PrimitiveType::new("int"),
    };
    for aggregate in [count, sum] {
        let query = match &*aggregate.function {
            "count" => "count(t[g = {g}])",
            _ => "sum(t[g = {g}].big)",
        };
        let request = Request {
            by: vec!["g".into()],
            aggregate: Some(vec![aggregate]),
            ..Request::default()
        };
        let mut found = read(&keys, &request);
        for (key, rows) in keys.iter().zip(&mut found) {
            let Value::Int(g) = key[0] else { panic!() };
            let prepared = memory
                .prepare(&query.replace("{g}", &g.to_string()))
                .unwrap();
            match (rows.pop(), prepared.run()) {
                // A key with no rows is left out; the session fills it in.
                (None, Ok(value)) => assert_eq!(value, Value::Int(0)),
                (Some(Value::Error(_)), Err(_)) => {}
                (got, expected) => assert_eq!(got, expected.ok(), "{query} {g}"),
            }
        }
    }
}
