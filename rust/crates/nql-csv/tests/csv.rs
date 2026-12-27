use std::path::PathBuf;
use std::process::Command;

use nql::package::prelude::*;
use nql::package::testing::read;
use nql::types::syntax::type_syntax;
use nql_csv::package;

fn dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nql-csv-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn file(name: &str, content: &str) -> String {
    let path = dir(&name.replace('.', "-")).join(name);
    std::fs::write(&path, content).unwrap();
    path.to_str().unwrap().to_string()
}

fn open(path: &str, options: Options) -> (NqlType, Vec<Value>) {
    let source = package()
        .open(options.with("location", path), &Context::none())
        .unwrap();
    let rows = read(&source).unwrap();
    (source.ty, rows)
}

fn t(text: &str) -> Value {
    Value::Text(text.into())
}

#[test]
fn types_are_inferred_over_the_whole_file() {
    let path = file(
        "a.csv",
        "\u{feff}id,score,ok,code,big,mixed,none,\r\n1,1,true,007,1,1,,x\r\n\r\n2,2.5,false,+1,99999999999999999999,a,,\"two\nlines, \"\"quoted\"\"\"\r\n3,,,nan,,true,,\r\n",
    );
    let (ty, rows) = open(&path, Options::new());
    assert_eq!(
        type_syntax(&ty),
        "list(struct{id: int, score: decimal?, ok: bool?, code: text, big: decimal?, mixed: text, \
         none: text?, column8: text?})"
    );
    assert_eq!(
        rows[0],
        Value::Struct(vec![
            Value::Int(1),
            Value::Decimal("1".parse().unwrap()),
            Value::Bool(true),
            t("007"),
            Value::Decimal("1".parse().unwrap()),
            t("1"),
            Value::Null,
            t("x"),
        ])
    );
    assert_eq!(rows.len(), 3);
    let (ty, rows) = open(&path, Options::new().with("types", "text"));
    assert!(type_syntax(&ty).starts_with("list(struct{id: text?, score: text?"));
    assert_eq!(rows.len(), 3);
}

#[test]
fn options() {
    let tsv = file("b.tsv", "a\tb\n1\tx,y\n");
    assert_eq!(
        open(&tsv, Options::new()).1[0],
        Value::Struct(vec![Value::Int(1), t("x,y")])
    );
    let bare = file("c.csv", "1;x\n2;y\n");
    let (ty, rows) = open(
        &bare,
        Options::new().with("header", false).with("delimiter", ";"),
    );
    assert_eq!(
        type_syntax(&ty),
        "list(struct{column1: int, column2: text})"
    );
    assert_eq!(rows.len(), 2);
    let empty = file("d.csv", "a,b\n");
    assert_eq!(open(&empty, Options::new()).1, []);
}

#[test]
fn broken_files_are_named() {
    let failure = |name: &str, content: &str| {
        let path = file(name, content);
        package()
            .open(Options::at(&path), &Context::none())
            .expect_err("an error")
            .0
    };
    assert!(failure("e.csv", "a,b\n1,2\n3\n").ends_with("e.csv:3: 1 fields where 2 are expected"));
    assert!(failure("f.csv", "").ends_with("f.csv: is empty"));
    assert!(failure("g.csv", "a,a\n").ends_with("g.csv:1: two columns named 'a'"));
    assert!(package()
        .open(Options::at("/no/such.csv"), &Context::none())
        .is_err());
}

#[test]
fn a_value_that_no_longer_fits_is_an_error_value() {
    let path = file("h.csv", "n\n1\n");
    let source = package()
        .open(Options::at(&path), &Context::none())
        .unwrap();
    std::fs::write(&path, "n\nx\n\"\"\n").unwrap();
    let rows = read(&source).unwrap();
    let error = |m: &str| Value::Struct(vec![Value::Error(format!("{path}:{m}").into())]);
    assert_eq!(
        rows,
        [
            error("2: n: cannot cast \"x\" to int"),
            error("3: n: empty, and int is not optional")
        ]
    );
}

#[test]
fn round_trip_checked_by_python() {
    let texts = [
        "",
        "a",
        "a,b",
        "say \"x\"",
        "two\nlines",
        " spaced ",
        "é☃",
        "\t",
    ];
    let ty = list(NqlType::structure(
        vec![
            field("n", primitive(&PrimitiveType::new("int"))),
            field("s", optional(primitive(&PrimitiveType::new("text")))),
        ],
        false,
    ));
    let rows: Vec<Value> = (0..10_000)
        .map(|i| {
            let text = texts[i % texts.len()];
            let text = if text.is_empty() {
                Value::Null
            } else {
                t(text)
            };
            Value::Struct(vec![Value::Int(i as i64), text])
        })
        .collect();
    for name in ["r.csv", "r.tsv"] {
        let path = dir(name).join(name);
        let mut writer = package()
            .create(Options::at(path.to_str().unwrap()))
            .unwrap();
        writer.begin(&ty).unwrap();
        writer.write(rows.clone()).unwrap();
        assert!(!path.exists());
        assert_eq!(writer.finish().unwrap().rows, 10_000);
        assert_eq!(open(path.to_str().unwrap(), Options::new()).1, rows);
        let script = "import csv, sys\nd = '\\t' if sys.argv[1].endswith('tsv') else ','\nrows = list(csv.reader(open(sys.argv[1], newline='', encoding='utf-8'), delimiter=d))\nassert rows[0] == ['n', 's'] and len(rows) == 10001 and rows[5] == ['4', 'two\\nlines'], rows[:6]";
        let status = Command::new("python3")
            .args(["-I", "-c", script])
            .arg(&path)
            .status();
        assert!(status.unwrap().success());
    }
}

#[test]
fn a_nested_value_is_json_and_an_error_value_is_refused() {
    let int = primitive(&PrimitiveType::new("int"));
    let dir = dir("refused");
    let path = dir.join("x.csv");
    let create = || {
        package()
            .create(Options::at(path.to_str().unwrap()))
            .unwrap()
    };
    let inner = NqlType::structure(vec![field("n", int.clone())], false);
    let row = NqlType::structure(
        vec![field("a", list(int.clone())), field("s", inner)],
        false,
    );
    let mut writer = create();
    writer.begin(&list(row)).unwrap();
    let one = Value::List(vec![Value::Int(1), Value::Int(2)]);
    let two = Value::Struct(vec![Value::Int(3)]);
    writer
        .write(vec![
            Value::Struct(vec![one, two]),
            Value::Struct(vec![Value::List(Vec::new()), Value::Null]),
        ])
        .unwrap();
    writer.finish().unwrap();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "a,s\n\"[1,2]\",\"{\"\"n\"\":3}\"\n[],\n"
    );
    std::fs::remove_file(&path).unwrap();
    let mut writer = create();
    writer.begin(&list(int)).unwrap();
    let message = writer
        .write(vec![Value::Error("boom".into())])
        .unwrap_err()
        .0
        .to_string();
    assert_eq!(
        message,
        "cannot write an error value (boom) in column 'value' to CSV"
    );
    drop(writer);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
}

#[test]
fn a_point_is_a_decimal_and_an_exponent_a_float() {
    let digits = "1234567890123456789012345678.0123456789";
    let long = "0.1234567890123456789012345678901234567890123";
    let path = file(
        "p.csv",
        &format!("d,i,e,m,z,long\n0.10,1,1e3,1.5,-0.0,{long}\n{digits},2.5,2.5E-1,2e0,2.5,1\n"),
    );
    let (ty, rows) = open(&path, Options::new());
    assert_eq!(
        type_syntax(&ty),
        "list(struct{d: decimal, i: decimal, e: float, m: float, z: float, long: text})"
    );
    let Value::Struct(first) = &rows[1] else {
        panic!()
    };
    assert_eq!(first[0], Value::Decimal(digits.parse().unwrap()));
}

/// What a column of floats was written as reads back as the same numbers, and
/// decimals as the same digits.
#[test]
fn numbers_round_trip() {
    let float = primitive(&PrimitiveType::new("float"));
    let decimal = primitive(&PrimitiveType::new("decimal"));
    let ty = list(NqlType::structure(
        vec![field("f", float), field("d", decimal)],
        false,
    ));
    let floats = [
        -0.0,
        1.0,
        0.1,
        -2.5,
        1e-4,
        1e-5,
        1e15,
        1e16,
        1e300,
        5e-324,
        f64::MAX,
        123456789.12345679,
    ];
    let rows: Vec<Value> = floats
        .iter()
        .map(|&x| {
            Value::Struct(vec![
                Value::Float(x),
                Value::Decimal("-12.3400".parse().unwrap()),
            ])
        })
        .collect();
    let written = |name: &str, ty: &NqlType, rows: &[Value]| {
        let path = dir(name).join(name);
        let mut writer = package()
            .create(Options::at(path.to_str().unwrap()))
            .unwrap();
        writer.begin(ty).unwrap();
        writer.write(rows.to_vec()).unwrap();
        writer.finish().unwrap();
        path
    };
    let first = written("n.csv", &ty, &rows);
    let (read_ty, read_rows) = open(first.to_str().unwrap(), Options::new());
    let again = written("again.csv", &read_ty, &read_rows);
    let text = |path: &PathBuf| std::fs::read_to_string(path).unwrap();
    assert_eq!(text(&first), text(&again));
}
