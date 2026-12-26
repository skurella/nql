//! A catalog for the library's tests, and running a query on it.

use nql::exec::describe_result_checked;
use nql::plan::builder::Builder;
use nql::plan::catalog::SchemaCatalog;
use nql::stdlib::corpus::load_catalog_text;
use nql::stdlib::function_catalog;
use nql::stdlib::types::type_catalog;
use nql::syntax::parser::parse;

fn primitive(name: &str, optional: bool) -> String {
    format!(r#"{{"kind":{{"primitive":"{name}"}},"optional":{optional}}}"#)
}

fn structure(fields: &[(&str, String)]) -> String {
    let fields: Vec<String> = fields
        .iter()
        .map(|(name, ty)| format!(r#"{{"name":"{name}","type":{ty}}}"#))
        .collect();
    format!(
        r#"{{"kind":{{"struct":[{}]}},"optional":false}}"#,
        fields.join(",")
    )
}

fn list(alignment: &str, item: String) -> String {
    format!(r#"{{"kind":{{"list":{{"alignment":"{alignment}","item":{item}}}}},"optional":false}}"#)
}

fn entry(name: &str, ty: String, value: &str) -> String {
    format!(r#"{{"name":"{name}","type":{ty},"value":{value}}}"#)
}

pub fn catalog() -> SchemaCatalog {
    let order = structure(&[
        ("id", primitive("int", false)),
        ("total", primitive("int", true)),
        ("code", primitive("text", false)),
        ("created", primitive("timestamp", false)),
    ]);
    let customers = structure(&[
        ("name", primitive("text", false)),
        ("top", primitive("int", false)),
        ("orders", list("orders", order)),
    ]);
    let person = structure(&[
        ("name", primitive("text", false)),
        ("parents", list("parents", primitive("text", false))),
    ]);
    let entries = [
        entry(
            "customers",
            list("customers", customers),
            r#"[
              {"name":"Ada","top":2,"orders":[
                {"id":1,"total":30,"code":"A-1","created":"2026-03-05T10:20:30Z"},
                {"id":2,"total":null,"code":"B-22","created":"2025-12-31T23:59:59Z"},
                {"id":3,"total":10,"code":"A-333","created":"2026-03-01T00:00:00Z"}]},
              {"name":"bob","top":1,"orders":[]},
              {"name":"Cy","top":1,"orders":[
                {"id":4,"total":20,"code":"C","created":"2024-02-29T12:00:00Z"}]}]"#,
        ),
        entry(
            "people",
            list("people", person),
            r#"[{"name":"kid","parents":["mum","dad"]},
                {"name":"mum","parents":["gran"]},
                {"name":"dad","parents":[]},
                {"name":"gran","parents":["kid"]},
                {"name":"loner","parents":[]}]"#,
        ),
        entry("xs", list("xs", primitive("int", false)), "[3,1,2,1]"),
        entry("none", list("none", primitive("int", false)), "[]"),
        entry(
            "marks",
            list("marks", primitive("int", true)),
            "[null,8,2,null]",
        ),
        entry(
            "grid",
            list("grid", list("grid.row", primitive("int", false))),
            "[[3,1],[],[2]]",
        ),
        entry(
            "floats",
            list("floats", primitive("float", false)),
            r#"[{"float":"nan"},{"float":2.5},{"float":-2.5},{"float":"inf"}]"#,
        ),
        entry(
            "created",
            primitive("timestamp", false),
            r#""2026-03-05T10:20:30Z""#,
        ),
        entry(
            "shipped",
            primitive("timestamp", false),
            r#""2026-03-07T10:20:30Z""#,
        ),
    ];
    load_catalog_text(&format!("[{}]", entries.join(",")))
}

/// The result of `query` on one line, or the kind of its error and its
/// message. Every node's value is checked against its type.
pub fn run(query: &str) -> String {
    let catalog = catalog();
    let functions = function_catalog();
    let types = type_catalog();
    let ast = match parse(query) {
        Ok(ast) => ast,
        Err(error) => return format!("parse error: {}", error.message),
    };
    let built = match Builder::new(&catalog, &functions, &types).build(&ast) {
        Ok(built) => built,
        Err(error) => return format!("annotation error: {}", error.message),
    };
    let (kind, text) = describe_result_checked(&built.plan, built.root, &catalog);
    if kind != "result" {
        return format!("{kind}: {text}");
    }
    text.lines().map(str::trim_start).collect()
}

/// Asserts that each query gives what is written beside it.
pub fn check(cases: &[(&str, &str)]) {
    let wrong: Vec<String> = cases
        .iter()
        .filter_map(|(query, expected)| {
            let got = run(query);
            (got != *expected).then(|| format!("{query}\n  expected {expected}\n  got      {got}"))
        })
        .collect();
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}
