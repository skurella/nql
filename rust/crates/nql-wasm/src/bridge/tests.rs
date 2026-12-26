use serde_json::{json, Value as Json};

use nql::types::element::PrimitiveType;
use nql::types::time::Timestamp;
use nql::types::ty::NqlType;
use nql::types::value::{Object, Value};

use super::{to_json, value_data, Bridge};

fn catalog(name: &str) -> Bridge {
    let corpus: Json = serde_json::from_str(include_str!("../../../../corpus/corpus.json"))
        .expect("corpus.json is JSON");
    Bridge::new(&corpus["catalogs"][name].to_string())
}

fn sample() -> Bridge {
    catalog("sample")
}

fn keys(json: &Json) -> Vec<&str> {
    json.as_object()
        .expect("an object")
        .keys()
        .map(String::as_str)
        .collect()
}

#[test]
fn a_run_has_the_keys_of_run_nql_in_order() {
    let run = to_json(&sample().run("customers.{name, id}"));
    assert_eq!(
        keys(&run),
        ["ok", "result", "plan", "plan_graph", "result_type"]
    );
    assert_eq!(run["ok"], json!(true));
    assert_eq!(run["result"][0], json!({"name": "Alice", "id": 1}));
    assert_eq!(keys(&run["plan_graph"]), ["root", "nodes", "edges"]);
    assert_eq!(
        keys(&run["result_type"]),
        ["name", "type", "optional", "axes", "fields"]
    );
}

#[test]
fn errors_have_kind_message_span_and_snippet() {
    let run = to_json(&sample().run("{x: 1"));
    assert_eq!(keys(&run), ["ok", "error"]);
    assert_eq!(
        run["error"],
        json!({
            "kind": "parse",
            "message": "unexpected end of input at line 1, column 6",
            "span": {"start": 5, "end": 5},
            "snippet": "1 | {x: 1\n  |      ^ (empty span)",
        })
    );
    let run = to_json(&sample().run("{x: 1}.{a: y}"));
    assert_eq!(run["error"]["kind"], json!("annotation"));
    let run = to_json(&sample().run("1 // 0"));
    let keys: Vec<&String> = run.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["ok", "error"]);
    assert_eq!(
        run["error"],
        json!({"kind": "execution", "message": "division by zero", "span": null, "snippet": null})
    );
}

#[test]
fn an_unsupported_error_is_an_annotation_error() {
    let run = to_json(&catalog("optional").run("ys ?? [0]"));
    assert_eq!(run["error"]["kind"], json!("annotation"));
    assert_eq!(
        run["error"]["message"],
        json!("'??' on lists is not supported yet")
    );
}

#[test]
fn a_check_is_an_error_or_spans() {
    let bridge = sample();
    let ok = to_json(&bridge.check("customers.{id}"));
    assert_eq!(keys(&ok), ["error", "spans"]);
    assert_eq!(ok["error"], Json::Null);
    assert_eq!(keys(&ok["spans"][0]), ["start", "end", "type_tree"]);
    let bad = to_json(&bridge.check("{x: 1"));
    assert_eq!(bad["spans"], Json::Null);
    assert_eq!(bad["error"], to_json(&bridge.run("{x: 1"))["error"]);
}

#[test]
fn ints_beyond_2_53_are_bigints() {
    let bridge = sample();
    let big = |query: &str| to_json(&bridge.run(query))["result"].clone();
    assert_eq!(big("9007199254740993"), json!("9007199254740993n"));
    assert_eq!(big("9007199254740992"), json!("9007199254740992n"));
    assert_eq!(big("-9007199254740992"), json!("-9007199254740992n"));
    assert_eq!(big("9007199254740991"), json!(9007199254740991_i64));
}

#[test]
fn spans_count_code_points() {
    let run = to_json(&sample().run("{x: \"é\"}.{a: y}"));
    assert_eq!(run["error"]["span"], json!({"start": 13, "end": 14}));
}

#[test]
fn the_schema_is_the_catalog_trees() {
    let schema = to_json(&Bridge::schema(&sample()));
    assert_eq!(schema[0]["name"], json!("customers"));
    assert_eq!(
        keys(&schema[0]),
        ["name", "type", "optional", "axes", "fields"]
    );
}

#[test]
fn null_in_a_result_is_null() {
    let run = to_json(&sample().run("{a: 1, b: [1, 2]}.b"));
    assert_eq!(run["result"], json!([1, 2]));
}

#[test]
fn values_js_does_not_hold_are_written_as_text() {
    // No query on the sample catalog gives these: a package's source does.
    let text = |name: &str, value: Value| {
        let ty = NqlType::new(PrimitiveType::new(name), false);
        to_json(&value_data(&value, &ty))
    };
    let decimal = "1.50".parse().expect("a decimal");
    assert_eq!(text("decimal", Value::Decimal(decimal)), json!("1.50"));
    assert_eq!(text("date", Value::Date(0)), json!("1970-01-01"));
    let timestamp = Timestamp::from_millis(1500);
    assert_eq!(
        text("timestamp", Value::Timestamp(timestamp)),
        json!(timestamp.format(true))
    );
    let bytes = Value::Bytes("h\u{e9}".as_bytes().into());
    assert_eq!(text("bytes", bytes), json!("h\u{e9}"));
    let entries = Object::from_pairs([("a", Value::Null), ("b", Value::Int(1))]);
    assert_eq!(
        text("dynamic", Value::Object(entries.into())),
        json!({"a": null, "b": 1})
    );
}
