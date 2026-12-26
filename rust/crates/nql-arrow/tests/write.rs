//! Writing, and reading back what was written.

mod common;

use std::sync::Arc;

use common::*;
use nql::package::prelude::*;
use nql::package::{field, list, optional, primitive};
use nql::types::decimal::Decimal;
use nql::types::syntax::type_syntax;
use nql::types::time::Timestamp;
use nql::types::value::Object;
use nql_arrow::{batch_to_rows, rows_to_batch, schema_of, type_of};

#[test]
fn what_was_read_is_written_back() {
    for (name, to) in [
        ("types.parquet", "again.parquet"),
        ("types.feather", "again.arrow"),
        ("types.feather", "again.parquet"),
        ("types.parquet", "again.feather"),
    ] {
        let dir = scratch(&format!("again-{name}-{to}"));
        let path = dir.join(to).to_str().unwrap().to_string();
        let (mut ty, mut rows) = rows(&fixture(name));
        // Neither Parquet nor a decimal past 38 digits takes these.
        let record = ty.kind.as_struct().unwrap().clone();
        let parquet = to.ends_with(".parquet");
        let keep: Vec<usize> = (0..record.fields.len())
            .filter(|&i| {
                let name = record.fields[i].name.as_str();
                name != "decimal256" && !(parquet && name == "interval")
            })
            .collect();
        ty = NqlType::structure(
            keep.iter().map(|&i| record.fields[i].clone()).collect(),
            false,
        );
        for row in &mut rows {
            let Value::Struct(values) = row else { panic!() };
            *values = keep.iter().map(|&i| values[i].clone()).collect();
        }
        let batches = rows.chunks(5).map(<[Value]>::to_vec).collect();
        write(&path, Options::at(&path), &ty, batches);
        let (read_ty, read_rows) = common::rows(&path);
        assert_eq!(read_rows.len(), rows.len());
        for (a, b) in rows.iter().zip(&read_rows) {
            alike(&canonical(&ty, a), &canonical(&read_ty, b), name);
        }
    }
}

fn decimal(text: &str) -> Value {
    Value::Decimal(text.parse::<Decimal>().unwrap())
}

fn text(t: &str) -> Value {
    Value::Text(t.into())
}

fn postgres(name: &str, domain: Domain, storage: Storage) -> NqlType {
    primitive(&PrimitiveType::of_package(
        "postgres", name, domain, storage,
    ))
}

/// A type of each kind that other packages declare, and rows of them.
fn foreign() -> (NqlType, Vec<Value>) {
    let int4 = postgres(
        "int4",
        Domain::Integer {
            min: i32::MIN.into(),
            max: i32::MAX.into(),
        },
        Storage::Int { bytes: 4 },
    );
    let u64_ = primitive(&PrimitiveType::of_package(
        "rust",
        "u64",
        Domain::Integer {
            min: 0,
            max: u64::MAX.into(),
        },
        Storage::UInt { bytes: 8 },
    ));
    let numeric = postgres(
        "numeric(10,2)",
        Domain::Decimal {
            precision: Some(10),
            scale: Some(2),
        },
        Storage::Decimal { bytes: 16 },
    );
    let mood: Arc<[Arc<str>]> = ["sad", "ok", "happy"].map(Arc::from).into();
    let mood = postgres("mood", Domain::OneOf(mood), Storage::Utf8);
    let uuid = postgres(
        "uuid",
        Domain::Opaque("postgres.uuid".into()),
        Storage::Utf8,
    );
    let unbounded = primitive(&PrimitiveType::new("decimal"));
    let dynamic = primitive(&PrimitiveType::new("dynamic"));
    let stamp = primitive(&PrimitiveType::new("timestamp"));
    let int = primitive(&PrimitiveType::new("int"));
    let line = NqlType::structure(
        vec![
            FieldDef::new("amount", unbounded.clone()),
            FieldDef::new("note", optional(primitive(&PrimitiveType::new("text")))),
        ],
        true,
    );
    let ty = NqlType::structure(
        vec![
            FieldDef::new("int4", int4),
            FieldDef::new("u64", u64_),
            FieldDef::new("numeric", optional(numeric)),
            FieldDef::new("mood", optional(mood)),
            FieldDef::new("uuid", uuid),
            FieldDef::new("total", optional(unbounded)),
            FieldDef::new("any", optional(dynamic)),
            FieldDef::new("at", stamp),
            FieldDef::new("lines", list(line)),
            FieldDef::new("ints", optional(list(optional(int)))),
        ],
        false,
    );
    let object = Value::Object(Arc::new(Object::from_pairs([
        ("z", Value::Int(1)),
        (
            "a",
            Value::List(vec![Value::Float(0.5), Value::Null, text("é\"\n")]),
        ),
    ])));
    let line = |amount: &str, note: Value| Value::Struct(vec![decimal(amount), note]);
    let rows = vec![
        Value::Struct(vec![
            Value::Int(-7),
            decimal("18446744073709551615"),
            decimal("12345678.90"),
            text("happy"),
            text("a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11"),
            decimal("1.250"),
            object,
            Value::Timestamp(Timestamp::from_micros(1_700_000_000_123_456)),
            Value::List(vec![line("2.5", Value::Null), Value::Null]),
            Value::List(vec![Value::Int(1), Value::Null]),
        ]),
        Value::Struct(vec![
            Value::Int(i32::MAX.into()),
            Value::Int(0),
            Value::Null,
            Value::Null,
            text(""),
            Value::Null,
            Value::Null,
            Value::Timestamp(Timestamp::from_date(-1)),
            Value::List(Vec::new()),
            Value::Null,
        ]),
        Value::Struct(vec![
            Value::Int(0),
            Value::Int(5),
            decimal("-0.01"),
            text("sad"),
            text("x"),
            decimal("-100"),
            text("plain"),
            Value::Timestamp(Timestamp::from_date(20_000)),
            Value::List(vec![line("100.01", text("n")); 3]),
            Value::List(Vec::new()),
        ]),
    ];
    (ty, rows)
}

#[test]
fn any_packages_types_are_written_by_domain_and_storage() {
    let (ty, rows) = foreign();
    for row in &rows {
        nql::package::testing::check(&ty, row);
    }
    let batch = rows_to_batch(&ty, &rows).unwrap();
    let schema = batch.schema();
    let written: Vec<String> = schema
        .fields()
        .iter()
        .map(|f| f.data_type().to_string())
        .collect();
    assert_eq!(written[0], "Int32");
    assert_eq!(written[1], "UInt64");
    assert_eq!(written[2], "Decimal128(10, 2)");
    assert_eq!(written[3], "Dictionary(Int32, Utf8)");
    assert_eq!(written[4], "Utf8");
    assert_eq!(written[5], "Decimal128(38, 2)");
    assert_eq!(written[7], "Timestamp(\u{b5}s, \"UTC\")");
    assert_eq!(
        schema.field(6).metadata()["ARROW:extension:name"],
        "arrow.json"
    );
    let back = batch_to_rows(&batch);
    let back_type = type_of(&schema);
    assert_eq!(
        back_type
            .kind
            .as_struct()
            .unwrap()
            .get_field("any")
            .ty
            .kind
            .as_primitive()
            .unwrap()
            .qualified_name(),
        "dynamic"
    );
    for (a, b) in rows.iter().zip(&back) {
        nql::package::testing::check(&back_type, b);
        alike(&canonical(&ty, a), &canonical(&back_type, b), "row");
    }
    for name in ["f.parquet", "f.arrow"] {
        let dir = scratch(&format!("foreign-{name}"));
        let path = dir.join(name).to_str().unwrap().to_string();
        // A batch without the second row's nulls first: its scales hold.
        let batches = vec![rows[..1].to_vec(), Vec::new(), rows[1..].to_vec()];
        let batches: Vec<Vec<Value>> = batches;
        // The amounts of the third row have the first row's scale or less.
        let mut batches = batches;
        batches[0].push(rows[2].clone());
        batches[2].pop();
        write(&path, Options::at(&path), &ty, batches);
        let (read_ty, read_rows) = common::rows(&path);
        let order = [0, 2, 1];
        for (&i, b) in order.iter().zip(&read_rows) {
            alike(&canonical(&ty, &rows[i]), &canonical(&read_ty, b), name);
        }
    }
}

#[test]
fn a_list_of_scalars_is_one_column() {
    let ty = optional(list(primitive(&PrimitiveType::new("int"))));
    let rows = vec![Value::List(vec![Value::Int(1)]), Value::Null];
    let dir = scratch("scalars");
    let path = dir.join("out/s.parquet").to_str().unwrap().to_string();
    write(&path, Options::at(&path), &ty, vec![rows.clone()]);
    let (read_ty, read) = common::rows(&path);
    assert_eq!(type_syntax(&read_ty), "struct{value: list(arrow.int64)?}");
    let values: Vec<Value> = read
        .into_iter()
        .map(|r| match r {
            Value::Struct(mut v) => v.remove(0),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(values, rows);
    assert_eq!(schema_of(&ty).unwrap().field(0).name(), "value");
}

#[test]
fn no_rows_are_still_a_file_with_columns() {
    let (ty, _) = foreign();
    for name in ["e.parquet", "e.arrow"] {
        let dir = scratch(&format!("empty-{name}"));
        let path = dir.join(name).to_str().unwrap().to_string();
        write(&path, Options::at(&path), &ty, Vec::new());
        let (read_ty, read) = common::rows(&path);
        assert!(read.is_empty());
        assert_eq!(read_ty.kind.as_struct().unwrap().fields.len(), 10);
    }
}

#[test]
fn compression_and_row_groups_are_options() {
    let ty = NqlType::structure(
        vec![FieldDef::new("n", primitive(&PrimitiveType::new("int")))],
        false,
    );
    let rows: Vec<Value> = (0..100)
        .map(|n| Value::Struct(vec![Value::Int(n)]))
        .collect();
    let dir = scratch("options");
    for codec in ["zstd", "snappy", "lz4", "gzip", "none"] {
        let path = dir
            .join(format!("{codec}.parquet"))
            .to_str()
            .unwrap()
            .to_string();
        let options = Options::new()
            .with("path", path.as_str())
            .with("compression", codec)
            .with("row_group_rows", 30);
        write(&path, options, &ty, vec![rows.clone()]);
        assert_eq!(common::rows(&path).1, rows);
        let source = open(&path);
        let field = PrimitiveType::new("int");
        let filtered = Request {
            filter: vec![RowExpr::Call(
                "<".into(),
                vec![
                    RowExpr::Field("n".into(), field.clone()),
                    RowExpr::Literal(Value::Int(10), field),
                ],
                PrimitiveType::bool(),
            )],
            ..Request::default()
        };
        assert_eq!(request(&source, &filtered).len(), 30);
    }
    for codec in ["none", "lz4", "zstd"] {
        let path = dir
            .join(format!("{codec}.arrow"))
            .to_str()
            .unwrap()
            .to_string();
        let options = Options::at(&path).with("compression", codec);
        write(&path, options, &ty, vec![rows.clone()]);
        assert_eq!(common::rows(&path).1, rows);
    }
    let bad = Options::at("x.parquet").with("compression", "brotli");
    assert!(nql_arrow::parquet().create(bad).is_err());
}

fn files_in(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn a_file_appears_only_when_finished() {
    let ty = list(NqlType::structure(
        vec![FieldDef::new(
            "n",
            primitive(&PrimitiveType::new("decimal")),
        )],
        false,
    ));
    let row = |d: &str| vec![Value::Struct(vec![decimal(d)])];
    for name in ["a.parquet", "a.arrow"] {
        let dir = scratch(&format!("atomic-{name}"));
        let path = dir.join(name);
        std::fs::write(&path, "the old file").unwrap();
        let options = Options::at(path.to_str().unwrap());
        let package = package_of(name);

        let mut writer = package.create(options.clone()).unwrap();
        writer.begin(&ty).unwrap();
        writer.write(row("1.5")).unwrap();
        // A larger scale makes a second temporary file.
        writer.write(row("1.125")).unwrap();
        assert_eq!(files_in(&dir).len(), 3);
        // No scale holds this and the rows before it.
        let error = writer.write(row("1e37")).unwrap_err().0;
        assert!(error.contains("column 'n'"), "{error}");
        assert!(error.contains("`n::text`"), "{error}");
        writer.abort();
        assert_eq!(files_in(&dir), [name]);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "the old file");

        // Dropped without either leaves nothing either.
        let mut writer = package.create(options.clone()).unwrap();
        writer.begin(&ty).unwrap();
        writer.write(row("2")).unwrap();
        assert_eq!(files_in(&dir).len(), 2);
        drop(writer);
        assert_eq!(files_in(&dir), [name]);

        let mut writer = package.create(options).unwrap();
        writer.begin(&ty).unwrap();
        writer.write(row("2")).unwrap();
        let written = writer.finish().unwrap();
        assert_eq!(written.rows, 1);
        assert_eq!(written.to.as_deref(), path.to_str());
        assert_eq!(files_in(&dir), [name]);
    }
}

#[cfg(unix)]
#[test]
fn a_link_and_the_mode_of_the_file_it_leads_to_are_kept() {
    use std::os::unix::fs::{symlink, PermissionsExt};

    let ty = NqlType::structure(
        vec![FieldDef::new("n", primitive(&PrimitiveType::new("int")))],
        false,
    );
    for name in ["a.parquet", "a.arrow"] {
        let dir = scratch(&format!("linked-{name}"));
        let real = dir.join(format!("real-{name}"));
        std::fs::write(&real, "the old file").unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o600)).unwrap();
        let link = dir.join(name);
        symlink(&real, &link).unwrap();
        let path = link.to_str().unwrap();
        write(
            path,
            Options::at(path),
            &ty,
            vec![vec![Value::Struct(vec![Value::Int(1)])]],
        );
        let kind = std::fs::symlink_metadata(&link).unwrap().file_type();
        assert!(kind.is_symlink(), "{name}: the link was replaced");
        let mode = std::fs::metadata(&real).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "{name}");
        assert_eq!(rows(path).1.len(), 1);
        assert_eq!(files_in(&dir).len(), 2);
    }
}

#[test]
fn what_cannot_be_written_is_refused() {
    let dir = scratch("refused");
    let path = dir.join("r.parquet").to_str().unwrap().to_string();
    let begin = |ty: &NqlType| {
        let mut writer = nql_arrow::parquet().create(Options::at(&path)).unwrap();
        writer.begin(ty).unwrap_err().0
    };
    let int = primitive(&PrimitiveType::new("int"));
    assert!(begin(&int).contains("only a list"));
    let empty = NqlType::structure(Vec::new(), false);
    assert!(begin(&list(empty.clone())).contains("without fields"));
    let nested = NqlType::structure(vec![FieldDef::new("a", list(empty))], false);
    assert!(begin(&list(nested)).contains("'value.a[]'"));
    assert!(files_in(&dir).is_empty());

    let ty = NqlType::structure(vec![FieldDef::new("n", int)], false);
    let error = |value: Value| {
        rows_to_batch(&ty, &[Value::Struct(vec![value])])
            .unwrap_err()
            .0
    };
    assert!(error(Value::Error("division by zero".into())).contains("division by zero"));
    assert!(error(text("a")).contains("column 'n': \"a\" is not"));
    assert!(error(Value::Null).contains("not of its column's type"));
    let unbounded = primitive(&PrimitiveType::new("decimal"));
    assert!(schema_of(&unbounded).unwrap_err().0.contains("scale"));
}

fn structure(fields: Vec<(&str, NqlType)>) -> NqlType {
    let fields = fields.into_iter().map(|(n, t)| FieldDef::new(n, t));
    NqlType::structure(fields.collect(), false)
}

fn std(name: &str) -> NqlType {
    primitive(&PrimitiveType::new(name))
}

fn stamp(text: &str) -> Value {
    Value::Timestamp(Timestamp::parse(text).unwrap().0)
}

fn date(text: &str) -> Value {
    Value::Date(nql::types::time::parse_date(text).unwrap())
}

/// Rows whose later values need more than the first: a larger scale and
/// nanoseconds, in a column, in a list and in a struct.
fn widening() -> (NqlType, Vec<Value>) {
    let ty = structure(vec![
        ("n", std("int")),
        ("d", optional(std("decimal"))),
        ("at", std("timestamp")),
        (
            "items",
            list(structure(vec![
                ("d", std("decimal")),
                ("at", std("timestamp")),
            ])),
        ),
    ]);
    let row = |n: i64, d: &str, at: &str| {
        Value::Struct(vec![
            Value::Int(n),
            decimal(d),
            stamp(at),
            Value::List(vec![
                Value::Struct(vec![decimal(d), stamp(at)]);
                n as usize % 3
            ]),
        ])
    };
    let mut rows: Vec<Value> = (0..9000)
        .map(|n| row(n, "1.5", "2024-01-01T00:00:00.5Z"))
        .collect();
    rows.push(row(9000, "1.123", "2024-01-01T00:00:00Z"));
    rows.push(row(9001, "-7", "2024-01-01T00:00:00.000000001Z"));
    rows.push(row(9002, "0.0000000001", "1700-06-01T12:00:00Z"));
    (ty, rows)
}

#[test]
fn later_rows_may_need_a_wider_column() {
    let (ty, rows) = widening();
    for name in ["w.parquet", "w.arrow"] {
        let dir = scratch(&format!("widening-{name}"));
        let path = dir.join(name).to_str().unwrap().to_string();
        let batches = rows.chunks(1000).map(<[Value]>::to_vec).collect();
        write(&path, Options::at(&path), &ty, batches);
        assert_eq!(files_in(&dir), [name]);
        let (read_ty, read) = common::rows(&path);
        assert_eq!(
            type_syntax(&read_ty),
            "struct{n: arrow.int64, d: arrow.`decimal(38,10)`?, at: arrow.`timestamp(ns,UTC)`, \
             items: list(struct{d: arrow.`decimal(38,10)`, at: arrow.`timestamp(ns,UTC)`})}"
        );
        assert_eq!(read.len(), rows.len());
        for (a, b) in rows.iter().zip(&read) {
            alike(&canonical(&ty, a), &canonical(&read_ty, b), name);
        }
    }
}

#[test]
fn timestamps_of_up_to_nine_digits_are_microseconds_where_that_holds_them() {
    let ty = structure(vec![("at", std("timestamp"))]);
    let row = |at: &str| Value::Struct(vec![stamp(at)]);
    let far = [
        row("9999-12-31T23:59:59.999999Z"),
        row("0001-01-01T00:00:00Z"),
    ];
    let batch = rows_to_batch(&ty, &far).unwrap();
    assert_eq!(
        batch.column(0).data_type().to_string(),
        "Timestamp(\u{b5}s, \"UTC\")"
    );
    assert_eq!(batch_to_rows(&batch), far);
    let fine = row("2024-01-01T00:00:00.000000001Z");
    let error = rows_to_batch(&ty, &[far[0].clone(), fine]).unwrap_err().0;
    assert!(error.contains("column 'at'"), "{error}");
    assert!(error.contains("9999-12-31T23:59:59.999999"), "{error}");
    assert!(error.contains("`at::text`"), "{error}");
    // A type that says nanoseconds stays so, and names the cast.
    let nanos = nql_arrow::package()
        .type_named("timestamp(ns,UTC)")
        .unwrap();
    let ty = structure(vec![("at", primitive(&nanos))]);
    let error = rows_to_batch(&ty, &far).unwrap_err().0;
    assert!(
        error.contains("9999-12-31T23:59:59.999999Z does not fit Timestamp(ns, \"UTC\")"),
        "{error}"
    );
    assert!(error.contains("`at::timestamp`"), "{error}");
}

#[cfg(unix)]
#[test]
fn a_pipe_cannot_be_widened() {
    let dir = scratch("pipe");
    let pipe = dir.join("p.parquet");
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());
    let drain = std::thread::spawn({
        let pipe = pipe.clone();
        move || std::fs::read(pipe).unwrap().len()
    });
    let ty = structure(vec![("d", std("decimal"))]);
    let mut writer = nql_arrow::parquet()
        .create(Options::at(pipe.to_str().unwrap()))
        .unwrap();
    writer.begin(&list(ty)).unwrap();
    writer
        .write(vec![Value::Struct(vec![decimal("1.5")])])
        .unwrap();
    let error = writer
        .write(vec![Value::Struct(vec![decimal("1.25")])])
        .unwrap_err()
        .0;
    assert!(
        error.contains("column 'd' was written as Decimal128(38, 1)"),
        "{error}"
    );
    drop(writer);
    drain.join().unwrap();
}

#[test]
fn records_with_links_are_their_stored_fields() {
    use nql::package::record;
    let customer = record(
        "customer",
        vec![field("id", std("int")), field("name", std("text"))],
    );
    let order = record("order", vec![field("customer_id", std("int"))]);
    let customers = Source::value(list(customer.ty()), Value::List(Vec::new()));
    order.relate(
        "customer",
        customer.ty(),
        &customers,
        &[("customer_id", "id")],
    );
    let orders = Source::value(list(order.ty()), Value::List(Vec::new()));
    customer.relate(
        "orders",
        list(order.ty()),
        &orders,
        &[("id", "customer_id")],
    );
    // Linked records as rows, and as a column of one.
    let ty = structure(vec![
        ("customer", customer.ty()),
        ("orders", list(order.ty())),
    ]);
    let ada = Value::Struct(vec![Value::Int(1), text("Ada")]);
    let nested = Value::Struct(vec![
        ada.clone(),
        Value::List(vec![Value::Struct(vec![Value::Int(1)])]),
    ]);
    for (name, ty, rows) in [
        ("c.parquet", customer.ty(), vec![ada]),
        ("n.parquet", ty, vec![nested]),
    ] {
        let dir = scratch(&format!("linked-{name}"));
        let path = dir.join(name).to_str().unwrap().to_string();
        write(&path, Options::at(&path), &ty, vec![rows.clone()]);
        assert_eq!(common::rows(&path).1, rows);
    }
}

#[test]
fn dynamic_decimals_and_dates_are_json() {
    use arrow_array::cast::AsArray;
    let ty = structure(vec![("any", std("dynamic"))]);
    let object = Value::Object(Arc::new(Object::from_pairs([
        ("d", decimal("12345678901234567890.123456789")),
        ("on", date("9999-12-31")),
        ("at", stamp("2024-01-02T03:04:05.000000006")),
    ])));
    let values = [object, decimal("1.50"), date("2024-02-29")];
    let rows: Vec<Value> = values.into_iter().map(|v| Value::Struct(vec![v])).collect();
    let batch = rows_to_batch(&ty, &rows).unwrap();
    let written: Vec<&str> = batch
        .column(0)
        .as_string::<i32>()
        .iter()
        .flatten()
        .collect();
    assert_eq!(
        written,
        [
            r#"{"d":12345678901234567890.123456789,"on":"9999-12-31","at":"2024-01-02T03:04:05.000000006"}"#,
            "1.50",
            r#""2024-02-29""#,
        ]
    );
}

/// The session's operators on Arrow's types, and the casts the errors name.
#[test]
fn a_session_runs_queries_on_arrow_types() {
    use nql::session::Session;
    let arrow = |name: &str| primitive(&nql_arrow::package().type_named(name).unwrap());
    let ty = structure(vec![
        ("n", arrow("int32")),
        ("price", arrow("decimal(10,2)")),
        ("at", arrow("timestamp(ns,UTC)")),
    ]);
    let row = Value::Struct(vec![
        Value::Int(7),
        decimal("1.50"),
        stamp("2024-01-01T00:00:00.000000001Z"),
    ]);
    let dir = scratch("session");
    let path = dir.join("t.parquet").to_str().unwrap().to_string();
    write(&path, Options::at(&path), &ty, vec![vec![row]]);
    let mut session = Session::new()
        .with(nql_arrow::package())
        .with(nql_arrow::parquet());
    session
        .open_location(Some("t"), &path, Options::new())
        .unwrap();
    for query in [
        "sum(t.n)",
        "count(t[n > 0 and price > 1])",
        "max(t.price)",
        "t.{x: price::decimal}",
        "t.{x: price::text}",
        "t.{x: at::timestamp}",
        "t.{x: at::text}",
    ] {
        let run = session.prepare(query).and_then(|p| p.run());
        assert!(run.is_ok(), "{query}: {}", run.unwrap_err().report());
    }
}

/// Run with `cargo test -p nql-arrow -- --ignored`, where `$NQL_PYTHON` has
/// pyarrow and duckdb.
#[test]
#[ignore = "needs Python with pyarrow and duckdb"]
fn other_tools_read_what_we_write() {
    let dir = scratch("cross-tools");
    let save = |name: &str, ty: &NqlType, rows: &[Value], options: Options| {
        let path = dir.join(name).to_str().unwrap().to_string();
        let batches = rows.chunks(rows.len().div_ceil(2)).map(<[Value]>::to_vec);
        let options = options.with("path", path.as_str());
        write(&path, options, ty, batches.collect());
        let json: Vec<_> = rows.iter().map(|r| canonical(ty, r)).collect();
        let expected = serde_json::to_string(&json).unwrap();
        std::fs::write(format!("{path}.json"), expected).unwrap();
    };
    // Every Arrow type, as read from pyarrow's files.
    for (from, to) in [
        ("types.parquet", "types.parquet"),
        ("types.feather", "types.arrow"),
    ] {
        let (ty, rows) = common::rows(&fixture(from));
        let record = ty.kind.as_struct().unwrap().clone();
        let keep: Vec<usize> = (0..record.fields.len())
            .filter(|&i| record.fields[i].name != "decimal256")
            .collect();
        let fields = keep.iter().map(|&i| record.fields[i].clone()).collect();
        let kept: Vec<Value> = rows
            .iter()
            .map(|row| match row {
                Value::Struct(v) => Value::Struct(keep.iter().map(|&i| v[i].clone()).collect()),
                other => panic!("{other:?}"),
            })
            .collect();
        save(
            to,
            &NqlType::structure(fields, false),
            &kept,
            Options::new(),
        );
    }
    // Other packages' types, and each codec.
    let (ty, mut rows) = foreign();
    rows.swap(1, 2);
    for codec in ["zstd", "snappy", "lz4", "gzip", "none"] {
        let options = Options::new()
            .with("compression", codec)
            .with("row_group_rows", 2);
        save(&format!("foreign-{codec}.parquet"), &ty, &rows, options);
    }
    for codec in ["none", "lz4", "zstd"] {
        let options = Options::new().with("compression", codec);
        save(&format!("foreign-{codec}.arrow"), &ty, &rows, options);
    }
    // Files written again because later rows needed more.
    let (ty, rows) = widening();
    save(
        "widened.parquet",
        &ty,
        &rows,
        Options::new().with("row_group_rows", 4000),
    );
    save(
        "widened.arrow",
        &ty,
        &rows,
        Options::new().with("compression", "zstd"),
    );
    let python = std::env::var("NQL_PYTHON").unwrap_or_else(|_| "python3".to_string());
    let script = format!("{}/tests/cross_tools.py", env!("CARGO_MANIFEST_DIR"));
    let status = std::process::Command::new(python)
        .arg(script)
        .arg(&dir)
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .status()
        .expect("python runs");
    assert!(status.success());
}
