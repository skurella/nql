use std::io::{Cursor, Write};
use std::path::PathBuf;
use std::process::Command;

use nql::package::prelude::*;
use nql::package::testing::{check, read};
use nql::types::syntax::type_syntax;
use nql::types::value::Object;
use nql_json::{package, to_json, Json, Style};

fn dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nql-json-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn file(name: &str, content: &[u8]) -> String {
    let dir = dir(&name.replace('.', "-"));
    let path = dir.join(name);
    std::fs::write(&path, content).unwrap();
    path.to_str().unwrap().to_string()
}

fn ty(text: &str) -> nql::package::Result<NqlType> {
    let int = primitive(&PrimitiveType::new("int"));
    let text_ = primitive(&PrimitiveType::new("text"));
    Ok(match text {
        "int" => int,
        "dynamic?" => optional(primitive(&PrimitiveType::new("dynamic"))),
        "user" => record(
            "user",
            vec![
                field("id", int.clone()),
                field("name", optional(text_.clone())),
                field(
                    "address",
                    optional(NqlType::structure(
                        vec![field("city", text_.clone())],
                        false,
                    )),
                ),
                field("tags", list(text_)),
            ],
        )
        .ty(),
        "values" => NqlType::structure(
            vec![
                field("d", primitive(&PrimitiveType::new("decimal"))),
                field("t", primitive(&PrimitiveType::new("timestamp"))),
                field("day", primitive(&PrimitiveType::new("date"))),
                field("f", primitive(&PrimitiveType::new("float"))),
                field("any", optional(primitive(&PrimitiveType::new("dynamic")))),
            ],
            false,
        ),
        other => return Err(PackageError::new(format!("unknown type {other}"))),
    })
}

fn context() -> Context<'static> {
    Context::new(&ty)
}

fn json() -> Json {
    nql_json::package()
}

fn open(path: &str, options: Options) -> (String, Vec<Value>) {
    let source = json()
        .open(options.with("location", path), &context())
        .unwrap_or_else(|e| panic!("{e}"));
    let rows = read(&source).unwrap_or_else(|e| panic!("{e}"));
    (type_syntax(&source.ty), rows)
}

fn failure(path: &str, options: Options) -> String {
    match json().open(options.with("location", path), &context()) {
        Err(error) => error.0.to_string(),
        Ok(source) => read(&source).expect_err("an error").0.to_string(),
    }
}

fn t(text: &str) -> Value {
    Value::Text(text.into())
}

fn object(pairs: &[(&str, Value)]) -> Value {
    Value::Object(std::sync::Arc::new(Object::from_pairs(
        pairs.iter().map(|(k, v)| (*k, v.clone())),
    )))
}

fn error(message: &str) -> Value {
    Value::Error(message.into())
}

#[test]
fn documents_without_a_type() {
    let array = file("a.json", br#"[{"a": 1}, 2.5, "x", [true, null]]"#);
    let (ty, rows) = open(&array, Options::new());
    assert_eq!(ty, "list(dynamic)");
    assert_eq!(rows[0], object(&[("a", Value::Int(1))]));
    assert_eq!(rows[3], Value::List(vec![Value::Bool(true), Value::Null]));

    let holes = file("b.json", b"[1, null]");
    assert_eq!(open(&holes, Options::new()).0, "list(dynamic?)");
    let one = file("c.json", b"{\"a\": [1, 2]}\n");
    assert_eq!(open(&one, Options::new()).0, "dynamic");
    let null = file("d.json", b"null");
    assert_eq!(
        open(&null, Options::new()),
        ("dynamic?".into(), vec![Value::Null])
    );
    let empty = file("e.json", b"[]");
    assert_eq!(
        open(&empty, Options::new()),
        ("list(dynamic)".into(), vec![])
    );
}

#[test]
fn numbers_keep_their_kind() {
    let path = file(
        "n.json",
        br#"[0, -0, 9223372036854775807, 9223372036854775808, 1.0, 1e2, -2.5E-1]"#,
    );
    let (_, rows) = open(&path, Options::new());
    assert_eq!(
        rows[..3],
        [Value::Int(0), Value::Int(0), Value::Int(i64::MAX)]
    );
    assert_eq!(
        rows[3],
        Value::Decimal("9223372036854775808".parse().unwrap())
    );
    assert_eq!(
        rows[4..],
        [Value::Float(1.0), Value::Float(100.0), Value::Float(-0.25)]
    );
}

#[test]
fn several_values_are_a_stream() {
    let pretty = file("s.json", b"{\n \"a\": 1\n}\n{\n \"a\": 2\n}\n");
    let (ty, rows) = open(&pretty, Options::new());
    assert_eq!((ty.as_str(), rows.len()), ("list(dynamic)", 2));
    let touching = file("s2", b"[1][2]{}\"a\"3 true");
    assert_eq!(open(&touching, Options::new()).1.len(), 6);
    let lines = file("l.ndjson", b"[1]\n");
    assert_eq!(
        open(&lines, Options::new()).1,
        [Value::List(vec![Value::Int(1)])]
    );
    // An extension that says nothing, and an empty input.
    let nothing = file("z.log", b"  \n");
    assert_eq!(open(&nothing, Options::new()).1, []);
    assert!(failure(&file("z.json", b""), Options::new()).ends_with("is empty"));
    // Said to be one document.
    let message = failure(&pretty, Options::new().with("lines", false));
    assert!(
        message.ends_with(":4:1: expected the end, found '{'"),
        "{message}"
    );
}

#[test]
fn a_null_line_is_an_error_value() {
    let path = file("null.ndjson", b"1\nnull\n");
    let (ty, rows) = open(&path, Options::new());
    assert_eq!(ty, "list(dynamic)");
    let message = format!("{path}:2: null, and dynamic is not optional");
    assert_eq!(rows, [Value::Int(1), error(&message)]);
}

#[test]
fn crlf_bom_blank_lines_and_duplicate_keys() {
    let path = file(
        "w.jsonl",
        b"\xef\xbb\xbf{\"a\":1,\"b\":2,\"a\":3}\r\n\r\n   \n{\"a\":\"\\ud83d\\ude00 \\u00e9 \\ud800\"}",
    );
    let (_, rows) = open(&path, Options::new());
    assert_eq!(
        rows[0],
        object(&[("a", Value::Int(3)), ("b", Value::Int(2))])
    );
    assert_eq!(rows[1], object(&[("a", t("😀 é \u{fffd}"))]));
    let document = file("w.json", b"\xef\xbb\xbf[\r\n1,\r\n2]\r\n");
    assert_eq!(open(&document, Options::new()).1.len(), 2);
}

#[test]
fn broken_input_names_the_line() {
    for (content, expected) in [
        (
            &b"{\"a\":1}\n{\"a\":}\n"[..],
            ":2:6: expected a value, found '}'",
        ),
        (
            b"{\"a\":1}\n\n{\"a\":1,\n",
            ":3:8: expected a key, found the end",
        ),
        (b"1\n01\n", ":2:3: not a number"),
        (b"1\n2 3\n", ":2:3: expected the end, found '3'"),
        (b"\"a\tb\"\n", ":1:3: a control character in a string"),
        (b"1\n\"\xff\"\n", ":2: is not UTF-8"),
        (b"NaN\n", ":1:1: expected a value, found 'N'"),
        (b"\"abc\n", ":1:5: a string with no end"),
    ] {
        let message = failure(&file("bad.ndjson", content), Options::new());
        assert!(message.ends_with(expected), "{message} != {expected}");
    }
    let array = file("bad.json", b"[1,\n2,\n]");
    let message = failure(&array, Options::new());
    assert!(
        message.ends_with(":3:1: expected a value, found ']'"),
        "{message}"
    );
    assert!(failure("/no/such.ndjson", Options::new()).contains("No such file"));
}

#[test]
fn a_column_is_of_the_line_not_of_the_value() {
    for (content, expected) in [
        // Several values on a line.
        (
            &b"{\"a\":1},{\"a\":2}"[..],
            ":1:8: expected a value, found ','",
        ),
        (b"1 2 [3,]\n", ":1:8: expected a value, found ']'"),
        (b"1\n  [1] {\"a\" 2}", ":2:12: expected ':', found '2'"),
        // After a value that ends on a later line.
        (b"[\n1] x", ":2:4: expected a value, found 'x'"),
        (b"[\n1] [2,\n}", ":3:1: expected a value, found '}'"),
        // Characters are counted, not bytes, and not a byte order mark.
        (
            b"\"\xc3\xa9\xc3\xa9\" ]",
            ":1:6: expected a value, found ']'",
        ),
        (b"\xef\xbb\xbf1 }", ":1:3: expected a value, found '}'"),
    ] {
        let message = failure(&file("col.json", content), Options::new());
        assert!(message.ends_with(expected), "{message} != {expected}");
    }
}

#[test]
fn deep_nesting_is_an_error() {
    let deep = |open: &str, close: &str| {
        format!("{}{}", open.repeat(10_000), close.repeat(10_000)).into_bytes()
    };
    for (name, content) in [
        ("deep.json", deep("[", "]")),
        ("deep.ndjson", deep("{\"a\":", "}")),
        (
            "deep2.ndjson",
            [b"{\"x\":".to_vec(), deep("[", "]"), b"}".to_vec()].concat(),
        ),
    ] {
        let path = file(name, &content);
        for options in [
            Options::new(),
            Options::new().with("type", "user"),
            Options::new().with("infer", true),
        ] {
            let message = failure(&path, options);
            // `{"x": …}` under a type skips the unknown field.
            assert!(
                message.contains("nested deeper") || message.contains("found"),
                "{name}: {message}"
            );
        }
    }
    let fine = format!("{}{}", "[".repeat(500), "]".repeat(500));
    assert_eq!(
        open(&file("fine.json", fine.as_bytes()), Options::new())
            .1
            .len(),
        1
    );
}

#[test]
fn a_type_converts_by_field_name() {
    let path = file(
        "u.ndjson",
        br#"{"name": "Ann", "extra": {"x": [1]}, "id": 1, "tags": ["a"], "address": {"city": "Oslo"}}
{"id": "2", "name": null, "tags": [], "address": null}
{"id": "x", "name": 7, "tags": ["a", 1, null, {}], "address": "Oslo"}
{"address": {"city": null}, "tags": "a"}
[1]
null
"#,
    );
    let source = json()
        .open(Options::at(&path).with("type", "user"), &context())
        .unwrap();
    let rows = read(&source).unwrap();
    let at = |line: u32, rest: &str| error(&format!("{path}:{line}: {rest}"));
    let city = |city: Value| Value::Struct(vec![city]);
    let strings = |items: &[&str]| Value::List(items.iter().map(|s| t(s)).collect());
    assert_eq!(
        rows,
        [
            Value::Struct(vec![Value::Int(1), t("Ann"), city(t("Oslo")), strings(&["a"])]),
            Value::Struct(vec![Value::Int(2), Value::Null, Value::Null, strings(&[])]),
            Value::Struct(vec![
                at(3, "id: cannot cast \"x\" to int"),
                t("7"),
                at(3, "address: expected a struct, found \"Oslo\""),
                Value::List(vec![
                    t("a"),
                    t("1"),
                    at(3, "tags[2]: null, and text is not optional"),
                    at(3, "tags[3]: expected text, found an object"),
                ]),
            ]),
            Value::Struct(vec![
                at(4, "id: missing, and int is not optional"),
                Value::Null,
                city(at(4, "address.city: null, and text is not optional")),
                at(4, "tags: expected a list, found \"a\""),
            ]),
            at(5, "expected a struct, found a list"),
            at(6, "null, and struct{id: int, name: text?, address: struct{city: text}?, tags: list(text)} is not optional"),
        ]
    );
}

#[test]
fn a_type_reads_digits_and_dates() {
    let path = file(
        "v.json",
        br#"[
 {"d": 12345678901234567890.123456789, "t": "2026-01-02T03:04:05+01:00", "day": "2026-01-02", "f": 3, "any": {"k": 1}},
 {"d": "1.50", "t": "later", "day": 4, "f": "2.5"}
]"#,
    );
    let (_, rows) = open(&path, Options::new().with("type", "values"));
    let Value::Struct(first) = &rows[0] else {
        panic!()
    };
    assert_eq!(
        first[0],
        Value::Decimal("12345678901234567890.123456789".parse().unwrap())
    );
    assert_eq!(first[3], Value::Float(3.0));
    let Value::Struct(second) = &rows[1] else {
        panic!()
    };
    assert_eq!(second[0], Value::Decimal("1.50".parse().unwrap()));
    assert_eq!(
        second[1],
        error(&format!("{path}:3: t: cannot cast \"later\" to timestamp"))
    );
    assert_eq!(
        second[2],
        error(&format!("{path}:3: day: cannot cast 4 to date"))
    );
    assert_eq!((&second[3], &second[4]), (&Value::Float(2.5), &Value::Null));
}

#[test]
fn inferred_types() {
    let path = file(
        "i.ndjson",
        br#"{"n": 1, "m": 1, "s": "2026-01-01", "k": 1, "o": {"a": true}, "l": [], "e": {}, "u": null}
{"n": 2.5, "s": "x", "k": "1", "o": null, "l": [{"z": 1}, {"z": null}], "e": {}, "u": null, "late": 99999999999999999999}
"#,
    );
    let (ty, rows) = open(&path, Options::new().with("infer", true));
    assert_eq!(
        ty,
        "list(struct{n: float, m: int?, s: text, k: dynamic, o: struct{a: bool}?, \
         l: list(struct{z: int?}), e: dynamic, u: dynamic?, late: decimal?})"
    );
    let Value::Struct(first) = &rows[0] else {
        panic!()
    };
    assert_eq!(first[0], Value::Float(1.0));

    // A map: too many keys over the rows.
    let map: String = (0..100)
        .map(|i| format!("{{\"m\":{{\"k{i}\":1}}}}\n"))
        .collect();
    let map = file("m.ndjson", map.as_bytes());
    assert_eq!(
        open(&map, Options::new().with("infer", true)).0,
        "list(struct{m: dynamic})"
    );

    let doc = file("d.json", br#"{"a": [1, 2], "b": "x"}"#);
    assert_eq!(
        open(&doc, Options::new().with("infer", true)).0,
        "struct{a: list(int), b: text}"
    );
}

#[test]
fn rows_after_the_inferred_ones_may_not_fit() {
    let path = file(
        "f.ndjson",
        b"{\"a\": 1, \"b\": \"x\"}\n{\"a\": \"2\", \"b\": 3, \"c\": 1}\n{\"a\": 2.0}\n",
    );
    let (ty, rows) = open(&path, Options::new().with("infer", 1));
    assert_eq!(ty, "list(struct{a: int, b: text})");
    let at = |line: u32, rest: &str| error(&format!("{path}:{line}: {rest}"));
    assert_eq!(
        rows[1..],
        [
            Value::Struct(vec![
                at(2, "a: cannot cast \"2\" to int"),
                at(2, "b: cannot cast 3 to text")
            ]),
            Value::Struct(vec![
                at(3, "a: cannot cast 2.0 to int"),
                at(3, "b: missing, and text is not optional")
            ]),
        ]
    );
}

#[test]
fn streams_are_read_once_and_documents_again() {
    let stream = |text: &str, options: Options| {
        json().open_stream(
            "standard input",
            Cursor::new(text.as_bytes().to_vec()),
            options,
            &context(),
        )
    };
    let source = stream("{\"a\":1}\n{\"a\":2}\n", Options::new()).unwrap();
    assert_eq!(read(&source).unwrap().len(), 2);
    assert_eq!(
        &*read(&source).unwrap_err().0,
        "standard input: can be read only once"
    );
    for options in [
        Options::new().with("infer", true),
        Options::new().with("infer", 1),
        Options::new().with("lines", true),
        Options::new().with("follow", true),
        Options::new().with("type", "user"),
    ] {
        let source = stream("{\"id\":1}\n{\"id\":2}\n{\"id\":3}\n", options).unwrap();
        assert_eq!(read(&source).unwrap().len(), 3);
    }
    let source = stream("[1, 2]", Options::new().with("type", "int")).unwrap();
    assert_eq!(read(&source).unwrap().len(), 2);
    assert_eq!(read(&source).unwrap().len(), 2);
}

#[test]
fn gzip_in_and_out() {
    let dir = dir("gzip");
    let path = dir.join("x.ndjson.gz");
    let mut writer = package()
        .create(Options::at(path.to_str().unwrap()))
        .unwrap();
    writer.begin(&list(ty("int").unwrap())).unwrap();
    writer.write(vec![Value::Int(1), Value::Int(2)]).unwrap();
    writer.finish().unwrap();
    assert_eq!(std::fs::read(&path).unwrap()[..2], [0x1f, 0x8b]);
    let (_, rows) = open(path.to_str().unwrap(), Options::new());
    assert_eq!(rows, [Value::Int(1), Value::Int(2)]);
}

#[test]
fn following_a_file() {
    let path = file("follow.ndjson", b"1\n2");
    let source = package()
        .open(Options::at(&path).with("follow", true), &context())
        .unwrap();
    let run = Run::new();
    let mut batches = source
        .reader
        .read(&[Vec::new()], &Default::default(), &run)
        .unwrap();
    let mut next = || batches.next().map(|b| b.map(|b| b.into_rows()));
    assert_eq!(next(), Some(Ok(vec![Value::Int(1)])));
    let mut append = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap();
    // The line the file ended in the middle of is one value once it ends.
    let writer = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(120));
        append.write_all(b"3\n4\n").unwrap();
    });
    assert_eq!(next(), Some(Ok(vec![Value::Int(23), Value::Int(4)])));
    writer.join().unwrap();
    let canceller = std::thread::spawn({
        let run = run.clone();
        move || {
            std::thread::sleep(std::time::Duration::from_millis(120));
            run.cancel();
        }
    });
    assert_eq!(next(), Some(Err(PackageError::cancelled())));
    assert_eq!(next(), None);
    canceller.join().unwrap();
}

fn written(ty: &NqlType, batches: Vec<Vec<Value>>, name: &str, options: Options) -> String {
    let path = dir(name).join(name);
    let at = path.to_str().unwrap();
    let mut writer = package().create(options.with("location", at)).unwrap();
    writer.begin(ty).unwrap();
    for batch in batches {
        writer.write(batch).unwrap();
    }
    assert!(!path.exists(), "written in place");
    let done = writer.finish().unwrap();
    assert_eq!(done.to.as_deref(), Some(at));
    assert_eq!(
        std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
        1
    );
    std::fs::read_to_string(path).unwrap()
}

#[test]
fn writing() {
    let int = primitive(&PrimitiveType::new("int"));
    let row = NqlType::structure(
        vec![field("b", int.clone()), field("a", list(int.clone()))],
        false,
    );
    let rows = || {
        vec![
            vec![Value::Struct(vec![Value::Int(1), Value::List(vec![])])],
            vec![Value::Struct(vec![
                Value::Int(2),
                Value::List(vec![Value::Int(3)]),
            ])],
        ]
    };
    assert_eq!(
        written(&list(row.clone()), rows(), "p.json", Options::new()),
        "[\n  {\n    \"b\": 1,\n    \"a\": []\n  },\n  {\n    \"b\": 2,\n    \"a\": [\n      3\n    ]\n  }\n]\n"
    );
    assert_eq!(
        written(
            &list(row.clone()),
            rows(),
            "c.json",
            Options::new().with("compact", true)
        ),
        "[{\"b\":1,\"a\":[]},{\"b\":2,\"a\":[3]}]\n"
    );
    assert_eq!(
        written(&list(row.clone()), rows(), "l.ndjson", Options::new()),
        "{\"b\":1,\"a\":[]}\n{\"b\":2,\"a\":[3]}\n"
    );
    assert_eq!(
        written(&list(int.clone()), vec![], "none.json", Options::new()),
        "[]\n"
    );
    assert_eq!(
        written(&int, vec![vec![Value::Int(5)]], "one.json", Options::new()),
        "5\n"
    );
}

#[test]
fn every_value_as_json() {
    let primitive_of = |name: &str| primitive(&PrimitiveType::new(name));
    let narrow = primitive(&PrimitiveType::of_package(
        "rust",
        "f32",
        Domain::Float { bits: 32 },
        Storage::Float { bytes: 4 },
    ));
    let ty = NqlType::structure(
        vec![
            field("d", primitive_of("decimal")),
            field("t", primitive_of("timestamp")),
            field("day", primitive_of("date")),
            field("b", list(primitive_of("bytes"))),
            field("f", list(primitive_of("float"))),
            field("g", narrow),
            field("s", primitive_of("text")),
            field("y", primitive_of("dynamic")),
        ],
        false,
    );
    let bytes = |b: &[u8]| Value::Bytes(b.into());
    let value = Value::Struct(vec![
        Value::Decimal("-1.50".parse().unwrap()),
        Value::Timestamp(nql::types::time::Timestamp::from_millis(1_000_500)),
        Value::Date(0),
        Value::List(vec![
            bytes(b""),
            bytes(b"a"),
            bytes(b"ab"),
            bytes(b"abc"),
            bytes(&[255; 4]),
        ]),
        Value::List(
            [1.0, -0.0, 1e300, f64::NAN, f64::INFINITY]
                .map(Value::Float)
                .to_vec(),
        ),
        Value::Float(f64::from(0.1f32)),
        t("a\"\\\n\u{1}é"),
        object(&[("z", Value::Null), ("a", Value::Struct(vec![]))]),
    ]);
    assert_eq!(
        to_json(&ty, &value, Style::Compact),
        "{\"d\":-1.50,\"t\":\"1970-01-01T00:16:40.5Z\",\"day\":\"1970-01-01\",\
         \"b\":[\"\",\"YQ==\",\"YWI=\",\"YWJj\",\"/////w==\"],\
         \"f\":[1.0,-0.0,1e+300,null,null],\"g\":0.1,\
         \"s\":\"a\\\"\\\\\\n\\u0001é\",\"y\":{\"z\":null,\"a\":{}}}"
    );
}

#[test]
fn a_failed_write_leaves_nothing() {
    let dir = dir("abort");
    let path = dir.join("out.json");
    std::fs::write(&path, "old").unwrap();
    let mut writer = package()
        .create(Options::at(path.to_str().unwrap()))
        .unwrap();
    writer.begin(&list(ty("int").unwrap())).unwrap();
    let message = writer
        .write(vec![Value::Int(1), error("boom")])
        .unwrap_err();
    assert_eq!(&*message.0, "cannot write an error value: boom");
    writer.abort();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "old");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
}

#[test]
fn example_files_read() {
    let examples = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples");
    for (name, ty, rows) in [
        ("events.json", "list(dynamic)", 4),
        ("issues.json", "list(dynamic)", 5),
        ("logs.jsonl", "list(dynamic)", 7),
        ("orders.json", "dynamic", 1),
        ("package.json", "dynamic", 1),
    ] {
        let path = format!("{examples}/{name}");
        let (found, values) = open(&path, Options::new());
        assert_eq!((found.as_str(), values.len()), (ty, rows), "{name}");
        // What is inferred reads every row without an error.
        let source = package()
            .open(Options::at(&path).with("infer", true), &context())
            .unwrap();
        for row in read(&source).unwrap() {
            assert!(!format!("{row:?}").contains("Error"), "{name}: {row:?}");
        }
    }
    check(&ty("int").unwrap(), &Value::Int(1));
}

const GENERATE: &str = r#"
import json, random, sys
r = random.Random(int(sys.argv[1]))
def scalar():
    return r.choice([None, True, False, 0, -1, 2**63-1, -2**63, 2**64+7, 0.1, -2.5e-7, 1e300, 1.0,
        "", "é☃😀", "a\"b\\c\n\t\u0001/", "x"*r.randrange(300), r.random(), r.randrange(-10**12, 10**12)])
def value(depth):
    if depth > 3 or r.random() < 0.5: return scalar()
    if r.random() < 0.5: return [value(depth+1) for _ in range(r.choice([0, 1, 3, 8]))]
    return {r.choice(["a", "b", "é", "", "k%d" % r.randrange(9)]): value(depth+1) for _ in range(r.choice([0, 1, 4]))}
docs = [value(0) for _ in range(200)]
with open(sys.argv[2], "w", encoding="utf-8") as f:
    json.dump(docs, f, indent=r.choice([None, 1]), ensure_ascii=r.random() < 0.5)
with open(sys.argv[3], "w", encoding="utf-8") as f:
    for d in docs: f.write(json.dumps(d, ensure_ascii=r.random() < 0.5) + r.choice(["\n", "\r\n", "\n\n"]))
"#;

const COMPARE: &str = r#"
import json, sys
def same(a, b):
    assert type(a) == type(b), (a, b)
    if isinstance(a, list):
        assert len(a) == len(b); [same(x, y) for x, y in zip(a, b)]
    elif isinstance(a, dict):
        assert list(a) == list(b), (a, b); [same(a[k], b[k]) for k in a]
    else:
        assert a == b, (a, b)
want = json.load(open(sys.argv[1], encoding="utf-8"))
for path in sys.argv[2:]:
    text = open(path, encoding="utf-8").read()
    same(want, [json.loads(l) for l in text.split("\n") if l] if path.endswith("ndjson") else json.loads(text))
"#;

#[test]
fn round_trips_through_python() {
    let python = |script: &str, args: &[String]| {
        let status = Command::new("python3")
            .arg("-I")
            .arg("-c")
            .arg(script)
            .args(args)
            .status();
        assert!(status.unwrap().success());
    };
    let dir = dir("python");
    let at = |name: &str| dir.join(name).to_str().unwrap().to_string();
    for seed in 0..10 {
        let (document, lines) = (at("in.json"), at("in.ndjson"));
        python(
            GENERATE,
            &[seed.to_string(), document.clone(), lines.clone()],
        );
        let outputs = [at("pretty.json"), at("compact.json"), at("out.ndjson")];
        for input in [&document, &lines] {
            let mut options = Options::at(input);
            if input == &lines {
                // Some of the generated lines are `null`.
                options = options.with("type", "dynamic?");
            }
            let source = package().open(options, &context()).unwrap();
            let rows = read(&source).unwrap();
            for output in &outputs {
                let compact = output.ends_with("compact.json");
                let mut writer = package()
                    .create(Options::at(output).with("compact", compact))
                    .unwrap();
                writer.begin(&source.ty).unwrap();
                writer.write(rows.clone()).unwrap();
                writer.finish().unwrap();
            }
            let [a, b, c] = outputs.clone();
            python(COMPARE, &[document.clone(), a, b, c]);
        }
    }
}
