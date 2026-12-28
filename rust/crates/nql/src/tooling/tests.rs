//! Tests of the tooling exports on a small catalog; the playground's outputs
//! on generated queries are compared with Python's by `nql outcomes`.

use serde_json::json;

use crate::plan::builder::{Builder, Built};
use crate::plan::catalog::SchemaCatalog;
use crate::plan::test_support::{axis, int_type, lists, optional, struct_of, text_type};
use crate::stdlib::function_catalog;
use crate::stdlib::types::type_catalog;
use crate::syntax::ast::Expression;
use crate::syntax::parser::parse;
use crate::tooling::{describe_schema, plan_graph, typed_spans};
use crate::types::type_text::TypeFormatter;
use crate::types::value::Value;

/// The table `xs: {a: int, b: text?} @ (X,)`.
fn catalog() -> SchemaCatalog {
    let mut catalog = SchemaCatalog::new();
    let row = struct_of(&[("a", int_type()), ("b", optional(text_type()))]);
    catalog.register("xs", lists(row, &[&axis("xs")]), Value::List([].into()));
    catalog
}

fn build(source: &str) -> (Expression, Built) {
    let catalog = catalog();
    let ast = parse(source).expect("the query parses");
    let built = Builder::new(&catalog, &function_catalog(), &type_catalog())
        .build(&ast)
        .expect("the query builds");
    (ast, built)
}

#[test]
fn schema_display_keeps_python_key_order() {
    let described = describe_schema(&catalog());
    assert_eq!(
        serde_json::to_string(&described).unwrap(),
        r#"[{"name":"xs","type":"struct","optional":false,"axes":[{"alignment":"A","optional":false}],"fields":[{"name":"a","type":"int","optional":false,"axes":[]},{"name":"b","type":"text","optional":true,"axes":[]}]}]"#
    );
}

#[test]
fn plan_graph_of_a_projection() {
    let (_, built) = build("xs.{a}");
    let graph = plan_graph(
        &built.plan,
        built.root,
        |n| built.source_span(n),
        &mut TypeFormatter::default(),
    );
    let nodes = graph["nodes"].as_array().unwrap();
    let kinds: Vec<&str> = nodes.iter().map(|n| n["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["scan", "field_access", "struct", "projection"]);
    assert_eq!(nodes[0]["detail"], "xs");
    assert_eq!(nodes[3]["depth"], 1);
    assert_eq!(nodes[3]["span"], json!({"start": 2, "end": 6}));
    // The projection's `input` edge is its shape; its value's is not.
    assert_eq!(
        graph["edges"],
        json!([
            {"source": 0, "target": 1, "role": "producer"},
            {"source": 1, "target": 2, "role": "a"},
            {"source": 2, "target": 3, "role": "value"},
            {"source": 0, "target": 3, "role": "input", "shape": true},
        ])
    );
    // A node's keys, in Python's order.
    let keys: Vec<&String> = nodes[0].as_object().unwrap().keys().collect();
    assert_eq!(
        keys,
        [
            "id",
            "kind",
            "detail",
            "type",
            "alignments",
            "type_tree",
            "span"
        ]
    );
}

#[test]
fn typed_spans_are_in_source_order_outer_first() {
    let (ast, built) = build("xs.a");
    let mut formatter = TypeFormatter::default();
    let spans: Vec<(String, String)> = typed_spans(&ast, &built)
        .into_iter()
        .map(|(span, ty)| (format!("{span:?}"), formatter.format(&ty)))
        .collect();
    let spans: Vec<(&str, &str)> = spans
        .iter()
        .map(|(s, t)| (s.as_str(), t.as_str()))
        .collect();
    assert_eq!(
        spans,
        [
            ("[0:4]", "int @ (A,)"),
            ("[0:2]", "{a: int, b: text?} @ (A,)"),
        ]
    );
}
