//! What the playground's Python bridge (`compilerBridge`: `run_nql`,
//! `nql_check`, `describe_schema`) returns, as plain data. `lib.rs` turns it
//! into JS values; the tests here read it as JSON.
//!
//! Keys are in the order the bridge writes them. An optional key (`plan_graph`,
//! `result_type`, and the keys of `tooling`) is left out where Python has
//! none; `error.span`, `error.snippet`, `check.error` and `check.spans` are
//! `null` as `web/lib/types.ts` says.

use nql::error::{ErrorKind, NqlError};
use nql::exec::Executor;
use nql::plan::builder::Builder;
use nql::plan::catalog::SchemaCatalog;
use nql::plan::format::{format_lqp, TypeFormatter};
use nql::plan::functions::FunctionCatalog;
use nql::stdlib::types::DefaultTypeCatalog;
use nql::syntax::error_format::format_snippet;
use nql::syntax::parser::parse;
use nql::syntax::span::Span;
use nql::tooling::{describe_schema, describe_type, plan_graph, typed_spans};
use nql::types::domain::{text_form, Domain};
use nql::types::element::Kind;
use nql::types::ty::NqlType;
use nql::types::value::Value;
use serde_json::Value as Json;

/// A value on its way to JS.
#[derive(Clone, Debug, PartialEq)]
pub enum Data {
    Null,
    Bool(bool),
    /// An int: a JS Number when `|n| <= 2^53 - 1`, else a BigInt.
    Int(i64),
    Float(f64),
    Text(String),
    List(Vec<Data>),
    /// Fields in order; the JS object is made with `Object.fromEntries`.
    Object(Vec<(String, Data)>),
}

fn object<const N: usize>(entries: [(&str, Data); N]) -> Data {
    Data::Object(
        entries
            .into_iter()
            .map(|(key, value)| (key.to_string(), value))
            .collect(),
    )
}

/// The catalog and function catalogs of one session.
pub struct Bridge {
    catalog: SchemaCatalog,
    functions: FunctionCatalog,
    types: DefaultTypeCatalog,
}

impl Bridge {
    /// A bridge over the catalog written in `corpus.json`'s format.
    pub fn new(catalog_json: &str) -> Bridge {
        Bridge {
            catalog: nql::stdlib::corpus::load_catalog_text(catalog_json),
            functions: nql::stdlib::function_catalog(),
            types: nql::stdlib::types::type_catalog(),
        }
    }

    /// `describe_schema()`.
    pub fn schema(&self) -> Data {
        from_json(&describe_schema(&self.catalog))
    }

    /// `nql_check(query)`: the query's parse or annotation error, or its
    /// hover types. The two calls the playground makes, in one (for tests).
    #[cfg(test)]
    pub fn check(&self, query: &str) -> Data {
        match self.check_error(query) {
            Data::Object(entries) if matches!(entries[0].1, Data::Null) => {
                object([("error", Data::Null), ("spans", self.check_spans(query))])
            }
            other => other,
        }
    }

    /// `nql_check(query)` without the hover types: `{error, spans: null}`.
    /// The playground calls this, then `check_spans` if there is no error.
    pub fn check_error(&self, query: &str) -> Data {
        let ast = match parse(query) {
            Ok(ast) => ast,
            Err(error) => return check_error(&error, query),
        };
        match Builder::new(&self.catalog, &self.functions, &self.types).build(&ast) {
            Ok(_) => object([("error", Data::Null), ("spans", Data::Null)]),
            Err(error) => check_error(&error, query),
        }
    }

    /// The hover types of a query that has no error; `Null` for one that has.
    pub fn check_spans(&self, query: &str) -> Data {
        let Ok(ast) = parse(query) else {
            return Data::Null;
        };
        let Ok(built) = Builder::new(&self.catalog, &self.functions, &self.types).build(&ast)
        else {
            return Data::Null;
        };
        let mut formatter = TypeFormatter::new();
        let spans = typed_spans(&ast, &built)
            .into_iter()
            .map(|(span, ty)| {
                object([
                    ("start", Data::Int(span.start as i64)),
                    ("end", Data::Int(span.end as i64)),
                    (
                        "type_tree",
                        from_json(&describe_type("", &ty, &mut formatter)),
                    ),
                ])
            })
            .collect();
        Data::List(spans)
    }

    /// `run_nql(query)`: the two calls the playground makes, in one (for tests).
    #[cfg(test)]
    pub fn run(&self, query: &str) -> Data {
        let mut run = self.run_core(query);
        let ok = matches!(&run, Data::Object(entries) if entries.iter().any(|(key, value)| key == "ok" && matches!(value, Data::Bool(true))));
        if let (true, Data::Object(entries), Data::Object(facts)) =
            (ok, &mut run, self.run_facts(query))
        {
            entries.extend(facts);
        }
        run
    }

    /// `run_nql(query)` without the optional facts: `{ok, result, plan}` or
    /// `{ok: false, error}`.
    pub fn run_core(&self, query: &str) -> Data {
        let ast = match parse(query) {
            Ok(ast) => ast,
            Err(error) => return run_error(&error, query),
        };
        let built = match Builder::new(&self.catalog, &self.functions, &self.types).build(&ast) {
            Ok(built) => built,
            Err(error) => return run_error(&error, query),
        };
        let mut formatter = TypeFormatter::new();
        let plan = format_lqp(&built.plan, built.root, &mut formatter);
        let value = match Executor::new(&self.catalog).execute(&built.plan, built.root) {
            Ok(value) => value,
            Err(error) => {
                return object([
                    ("ok", Data::Bool(false)),
                    (
                        "error",
                        object([
                            ("kind", Data::Text("execution".to_string())),
                            ("message", Data::Text(error.to_string())),
                            ("span", Data::Null),
                            ("snippet", Data::Null),
                        ]),
                    ),
                ]);
            }
        };
        let result_type = built.plan.ty(built.root);
        object([
            ("ok", Data::Bool(true)),
            ("result", value_data(&value, result_type)),
            ("plan", Data::Text(plan)),
        ])
    }

    /// The optional facts of a run, `{plan_graph, result_type}`, of a query
    /// that builds; `Null` for one that does not. One formatter per query
    /// names each alignment as the text plan does, which it formats first.
    pub fn run_facts(&self, query: &str) -> Data {
        let Ok(ast) = parse(query) else {
            return Data::Null;
        };
        let Ok(built) = Builder::new(&self.catalog, &self.functions, &self.types).build(&ast)
        else {
            return Data::Null;
        };
        let mut formatter = TypeFormatter::new();
        format_lqp(&built.plan, built.root, &mut formatter);
        let result_type = built.plan.ty(built.root);
        let graph = plan_graph(
            &built.plan,
            built.root,
            |node| built.source_span(node),
            &mut formatter,
        );
        let result_tree = describe_type("", result_type, &mut formatter);
        object([
            ("plan_graph", from_json(&graph)),
            ("result_type", from_json(&result_tree)),
        ])
    }
}

fn kind_name(error: &NqlError) -> &'static str {
    // An unsupported error is an annotation error to the playground.
    match error.kind {
        ErrorKind::Parse => "parse",
        ErrorKind::Annotation | ErrorKind::Unsupported => "annotation",
    }
}

fn error_data(error: &NqlError, query: &str) -> Data {
    let Span { start, end } = error.span;
    object([
        ("kind", Data::Text(kind_name(error).to_string())),
        ("message", Data::Text(error.message.clone())),
        (
            "span",
            object([
                ("start", Data::Int(start as i64)),
                ("end", Data::Int(end as i64)),
            ]),
        ),
        ("snippet", Data::Text(format_snippet(error.span, query))),
    ])
}

fn run_error(error: &NqlError, query: &str) -> Data {
    object([
        ("ok", Data::Bool(false)),
        ("error", error_data(error, query)),
    ])
}

fn check_error(error: &NqlError, query: &str) -> Data {
    object([("error", error_data(error, query)), ("spans", Data::Null)])
}

/// A tooling JSON value (keys in Python's order) as data.
fn from_json(json: &Json) -> Data {
    match json {
        Json::Null => Data::Null,
        Json::Bool(b) => Data::Bool(*b),
        Json::Number(n) => match n.as_i64() {
            Some(int) => Data::Int(int),
            None => Data::Float(n.as_f64().expect("a JSON number is a float")),
        },
        Json::String(text) => Data::Text(text.clone()),
        Json::Array(items) => Data::List(items.iter().map(from_json).collect()),
        Json::Object(map) => Data::Object(
            map.iter()
                .map(|(key, value)| (key.clone(), from_json(value)))
                .collect(),
        ),
    }
}

/// `value`, of type `ty`, as data. The depth is the type's, which the parser
/// limits. A type is its text, as `to_json_value` writes it.
fn value_data(value: &Value, ty: &NqlType) -> Data {
    match (value, &ty.kind) {
        (Value::Null, _) => Data::Null,
        (Value::List(items), Kind::List(list)) => Data::List(
            items
                .iter()
                .map(|item| value_data(item, &list.item))
                .collect(),
        ),
        (Value::Struct(values), Kind::Struct(struct_type)) => Data::Object(
            struct_type
                .fields
                .iter()
                .zip(values)
                .map(|(field, value)| (field.name.clone(), value_data(value, &field.ty)))
                .collect(),
        ),
        (Value::Bool(b), _) => Data::Bool(*b),
        (Value::Int(n), _) => Data::Int(*n),
        (Value::Float(x), _) => Data::Float(*x),
        (Value::Text(text), _) => Data::Text(text.to_string()),
        (Value::Type(t), _) => Data::Text(t.to_string()),
        // No JS value holds these: each is its text, bytes read as UTF-8.
        (Value::Decimal(_) | Value::Date(_) | Value::Timestamp(_) | Value::Bytes(_), _) => {
            let primitive = ty.kind.as_primitive();
            // Inside a `dynamic` value the type says nothing: a timestamp is
            // then written without a zone.
            let zoned = primitive
                .is_some_and(|p| matches!(p.domain(), Domain::Timestamp { zoned: true, .. }));
            Data::Text(match value {
                Value::Timestamp(timestamp) => timestamp.format(zoned),
                Value::Date(_) => text_form(value, &Domain::Date),
                _ => text_form(value, &Domain::Text { max_chars: None }),
            })
        }
        // Inside a `dynamic` value, which describes itself.
        (Value::List(items), _) => {
            Data::List(items.iter().map(|item| value_data(item, ty)).collect())
        }
        (Value::Object(object), _) => Data::Object(
            object
                .iter()
                .map(|(key, value)| (key.to_string(), value_data(value, ty)))
                .collect(),
        ),
        (other, _) => panic!("cannot write {other:?} as a result"),
    }
}

/// `data` as JSON text, for the tests: ints beyond 2^53 - 1 as a string
/// `"<n>n"` (a BigInt), NaN and infinities as strings.
#[cfg(test)]
pub fn to_json(data: &Data) -> Json {
    match data {
        Data::Null => Json::Null,
        Data::Bool(b) => Json::Bool(*b),
        Data::Int(n) if n.unsigned_abs() < (1 << 53) => Json::from(*n),
        Data::Int(n) => Json::String(format!("{n}n")),
        Data::Float(x) if x.is_finite() => Json::from(*x),
        Data::Float(x) => Json::String(x.to_string()),
        Data::Text(text) => Json::String(text.clone()),
        Data::List(items) => Json::Array(items.iter().map(to_json).collect()),
        Data::Object(entries) => Json::Object(
            entries
                .iter()
                .map(|(key, value)| (key.clone(), to_json(value)))
                .collect(),
        ),
    }
}

#[cfg(test)]
mod tests;
