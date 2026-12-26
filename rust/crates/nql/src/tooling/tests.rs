//! Tests of the tooling exports on a small catalog; the playground's outputs
//! on generated queries are compared with Python's by `nql outcomes`.

use serde_json::json;

use crate::plan::builder::Builder;
use crate::plan::catalog::SchemaCatalog;
use crate::plan::format::TypeFormatter;
use crate::stdlib::function_catalog;
use crate::stdlib::types::{int, text, type_catalog};
use crate::syntax::parser::parse;
use crate::tooling::{describe_schema, plan_graph, typed_spans};
use crate::types::cardinality::Alignment;
use crate::types::element::FieldDef;
use crate::types::ty::NqlType;
use crate::types::value::Value;

fn catalog() -> SchemaCatalog {
    let mut catalog = SchemaCatalog::new();
    catalog.register(
        "xs",
        NqlType::list(
            Alignment::catalog("xs"),
            NqlType::structure(
                vec![
                    FieldDef::new("a", NqlType::primitive(&int(), false)),
                    FieldDef::new("b", NqlType::primitive(&text(), true)),
                ],
                false,
            ),
            false,
        ),
        Value::List(Vec::new()),
    );
    catalog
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
    let catalog = catalog();
    let ast = parse("xs.{a}").unwrap();
    let built = Builder::new(&catalog, &function_catalog(), &type_catalog())
        .build(&ast)
        .unwrap();
    let graph = plan_graph(
        &built.plan,
        built.root,
        |n| built.source_span(n),
        &mut TypeFormatter::new(),
    );
    let nodes = graph["nodes"].as_array().unwrap();
    let kinds: Vec<&str> = nodes.iter().map(|n| n["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["scan", "field_access", "struct", "projection"]);
    assert_eq!(nodes[0]["detail"], "xs");
    assert_eq!(nodes[3]["span"], json!({"start": 2, "end": 6}));
    // The projection's `input` edge is its shape; its field's is not.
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
    let catalog = catalog();
    let ast = parse("xs.a").unwrap();
    let built = Builder::new(&catalog, &function_catalog(), &type_catalog())
        .build(&ast)
        .unwrap();
    let mut formatter = TypeFormatter::new();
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
