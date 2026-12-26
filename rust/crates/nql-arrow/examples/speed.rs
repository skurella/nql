//! Times writing and reading a file of 1M rows and 10 columns:
//! `cargo run --release -p nql-arrow --example speed`.

use std::time::Instant;

use nql::package::prelude::*;
use nql::package::{list, primitive, Run, BATCH_ROWS};
use nql::types::decimal::Decimal;
use nql::types::time::Timestamp;

const ROWS: i64 = 1_000_000;

fn main() {
    let ty = |name: &str| primitive(&PrimitiveType::new(name));
    let arrow = |name: &str| {
        let package = nql_arrow::package();
        primitive(&package.type_named(name).expect("a type"))
    };
    let row = NqlType::structure(
        vec![
            FieldDef::new("id", ty("int")),
            FieldDef::new("quantity", arrow("int32")),
            FieldDef::new("price", arrow("decimal(12,2)")),
            FieldDef::new("score", ty("float")),
            FieldDef::new("flag", ty("bool")),
            FieldDef::new("name", ty("text")),
            FieldDef::new("region", ty("text")),
            FieldDef::new("note", ty("text")),
            FieldDef::new("day", ty("date")),
            FieldDef::new("at", arrow("timestamp(us,UTC)")),
        ],
        false,
    );
    let regions = ["north", "south", "east", "west"];
    let rows: Vec<Value> = (0..ROWS)
        .map(|i| {
            Value::Struct(vec![
                Value::Int(i),
                Value::Int(i % 100),
                Value::Decimal(Decimal::from_parts(i128::from(i % 100_000), 2).expect("a scale")),
                Value::Float(i as f64 / 7.0),
                Value::Bool(i % 3 == 0),
                Value::Text(format!("customer {i}").into()),
                Value::Text(regions[i as usize % 4].into()),
                Value::Text("a note of a moderate length".into()),
                Value::Date(19_000 + (i % 1000) as i32),
                Value::Timestamp(Timestamp::from_micros(
                    1_700_000_000_000_000 + i * 1_000_003,
                )),
            ])
        })
        .collect();

    let dir = std::env::temp_dir().join(format!("nql-arrow-speed-{}", std::process::id()));
    for (name, package) in [
        ("speed.parquet", &nql_arrow::parquet() as &dyn Package),
        ("speed.arrow", &nql_arrow::package()),
    ] {
        let path = dir.join(name);
        let options = Options::at(path.to_str().expect("a path"));
        let start = Instant::now();
        let mut writer = package.create(options.clone()).expect("a writer");
        writer.begin(&list(row.clone())).expect("begin");
        for batch in rows.chunks(BATCH_ROWS) {
            writer.write(batch.to_vec()).expect("write");
        }
        writer.finish().expect("finish");
        let wrote = start.elapsed();
        let size = std::fs::metadata(&path).expect("the file").len();
        println!("{name}: {} MB, written in {wrote:.2?}", size / 1_000_000);

        let source = package.open(options, &Context::none()).expect("a source");
        for (what, fields) in [
            ("all columns", None),
            ("2 columns", Some(vec!["id", "region"])),
        ] {
            let request = Request {
                fields: fields.map(|f| f.into_iter().map(String::from).collect()),
                ..Request::default()
            };
            let start = Instant::now();
            let batches = source.reader.read(&[Vec::new()], &request, &Run::new());
            let count: usize = batches
                .expect("a read")
                .map(|batch| batch.expect("a batch").len())
                .sum();
            println!("  read {what}: {count} rows in {:.2?}", start.elapsed());
        }
    }
    std::fs::remove_dir_all(dir).expect("removed");
}
