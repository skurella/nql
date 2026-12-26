//! Queries over `dynamic` documents: the recipes of the `nq` README, on the
//! files in `rust/examples/`, and the rules of the semi-structured design.

use std::sync::Arc;

use nql::exec::describe_result_checked;
use nql::plan::builder::Builder;
use nql::plan::catalog::SchemaCatalog;
use nql::plan::format::{format_lqp, TypeFormatter};
use nql::stdlib::function_catalog;
use nql::stdlib::types::type_catalog;
use nql::syntax::parser::parse;
use nql::tooling::plan_graph::plan_graph;
use nql::tooling::type_spans::typed_spans;
use nql::types::cardinality::Alignment;
use nql::types::element::PrimitiveType;
use nql::types::ty::NqlType;
use nql::types::value::{Object, Value};
use serde_json::Value as Json;

fn value(json: &Json) -> Value {
    match json {
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Bool(*b),
        Json::Number(n) => match n.as_i64() {
            Some(n) => Value::Int(n),
            None => Value::Float(n.as_f64().expect("a JSON number")),
        },
        Json::String(s) => Value::Text(s.as_str().into()),
        Json::Array(items) => Value::List(items.iter().map(value).collect()),
        Json::Object(map) => Value::Object(Arc::new(Object::from_pairs(
            map.iter().map(|(k, v)| (k.as_str(), value(v))),
        ))),
    }
}

/// The document of an example file: a list of dynamic values for an array or a
/// `.jsonl` file, one dynamic value otherwise.
fn document(file: &str) -> (NqlType, Value) {
    let path = format!("{}/../../examples/{file}", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(path).expect("an example file");
    let json: Json = if file.ends_with(".jsonl") {
        Json::Array(
            text.lines()
                .map(|line| serde_json::from_str(line).expect("a JSON line"))
                .collect(),
        )
    } else {
        serde_json::from_str(&text).expect("JSON")
    };
    let dynamic = || NqlType::new(PrimitiveType::new("dynamic"), false);
    match json {
        Json::Array(_) => (
            NqlType::list(Alignment::catalog("document"), dynamic(), false),
            value(&json),
        ),
        _ => (dynamic(), value(&json)),
    }
}

/// The result as JSON, the type, or the message of the error.
struct Run {
    result: Result<Json, String>,
    ty: String,
    plan: String,
}

fn run(file: &str, query: &str) -> Run {
    let (ty, data) = document(file);
    let mut catalog = SchemaCatalog::new();
    catalog.register("document", ty, data);
    catalog.set_input("document");
    let functions = function_catalog();
    let types = type_catalog();
    let ast = parse(query).unwrap_or_else(|e| panic!("{query}: {e:?}"));
    let builder = Builder::new(&catalog, &functions, &types);
    let built = match builder.build(&ast) {
        Ok(built) => built,
        Err(error) => {
            return Run {
                result: Err(error.message.to_string()),
                ty: String::new(),
                plan: String::new(),
            }
        }
    };
    let mut formatter = TypeFormatter::new();
    let ty = formatter.format(built.plan.ty(built.root));
    let plan = format_lqp(&built.plan, built.root, &mut formatter);
    // The tooling reads every node kind.
    let spans = |node| built.source_span(node);
    plan_graph(&built.plan, built.root, spans, &mut formatter);
    typed_spans(&ast, &built);
    let (kind, text) = describe_result_checked(&built.plan, built.root, &catalog);
    let result = match kind {
        "result" => Ok(serde_json::from_str(&text).expect("a JSON result")),
        _ => Err(text),
    };
    Run { result, ty, plan }
}

#[track_caller]
fn check(file: &str, cases: &[(&str, &str)]) {
    let mut failures = Vec::new();
    for (query, expected) in cases {
        let actual = run(file, query).result;
        let matches = match (&actual, expected.strip_prefix("error: ")) {
            (Err(message), Some(expected)) => message == expected,
            (Ok(actual), None) => {
                *actual == serde_json::from_str::<Json>(expected).expect("expected JSON")
            }
            _ => false,
        };
        if !matches {
            let actual = match actual {
                Ok(json) => json.to_string(),
                Err(message) => format!("error: {message}"),
            };
            failures.push(format!(
                "{query}\n  expected {expected}\n  actual   {actual}"
            ));
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

#[test]
fn navigate() {
    check(
        "events.json",
        &[
            ("it.user.name", r#"["Ann","Bob",null,"Cy"]"#),
            ("it.user.age", r#"[34,null,null,"41"]"#),
            ("it[has_value(tags)].id", "[1,2,4]"),
            // A field of what is not an object is null.
            ("it.amount.value", "[null,null,null,[null,null]]"),
            ("it.tags.label", "[[null,null],null,null,[]]"),
            ("it.(has_value(user))", "[true,true,false,true]"),
            ("count(it)", "4"),
        ],
    );
}

#[test]
fn cast_before_computing() {
    check(
        "events.json",
        &[
            (
                "it.(amount + 1)",
                "error: operator '+' takes no dynamic value; cast it, e.g. amount::float",
            ),
            ("it.(user.age::int)", "error: cannot cast null to int"),
            ("it.(user.age::?int)", "[34,null,null,41]"),
            ("it.(amount::?float)", "[10.0,12.5,null,null]"),
            ("sum(it.(amount::?float ?? 0.0))", "22.5"),
            ("it.(id::int)", "[1,2,3,4]"),
            ("it.(id!::int)", "[1,2,3,4]"),
            (
                "sum(it.amount)",
                "error: function 'sum' takes no dynamic value; \
                 cast it, e.g. it.amount::list(float)",
            ),
            (
                "it[amount > 3]",
                "error: operator '>' takes no dynamic value; cast it, e.g. amount::float",
            ),
            (
                r#"it[user.name = "Ann"]"#,
                "error: operator '=' takes no dynamic value; cast it, e.g. user.name::text",
            ),
            (
                "it[user]",
                "error: filter predicate is a dynamic value; cast it, e.g. user::bool",
            ),
            (
                "it.{*}",
                "error: '*' cannot expand a dynamic value: its fields are unknown; name them",
            ),
        ],
    );
}

#[test]
fn cast_once() {
    check(
        "events.json",
        &[
            (
                "it.{id::int, name: user.name::?text}",
                r#"[{"id":1,"name":"Ann"},{"id":2,"name":"Bob"},{"id":3,"name":null},{"id":4,"name":"Cy"}]"#,
            ),
            (
                "it[(amount::?float ?? 0.0) > 10.0].{id::int}",
                r#"[{"id":2}]"#,
            ),
            (
                "it::list(struct(id: int, user: struct(name: text)?))",
                r#"[{"id":1,"user":{"name":"Ann"}},{"id":2,"user":{"name":"Bob"}},{"id":3,"user":null},{"id":4,"user":{"name":"Cy"}}]"#,
            ),
            (
                "it::list(struct(user: struct(age: int)))",
                "error: cannot cast null to int at [1].user.age",
            ),
            (
                "it::list(struct(amount: float?))",
                "error: cannot cast [3, 4] to float at [3].amount",
            ),
            (
                "it::list(struct(tags: list(text)?))",
                r#"error: cannot cast "vip" to list(text) at [1].tags"#,
            ),
            ("it::?list(struct(tags: list(text)?))", "null"),
            (
                "it::list(struct(user: struct(name: text)))",
                "error: cannot cast null to struct(name: text) at [2].user",
            ),
        ],
    );
    let typed = run("events.json", "it.{id::int, name: user.name::?text}");
    assert_eq!(typed.ty, "{id: int, name: text?} @ (A,)");
    let cast = run("events.json", "it::list(struct(id: int))");
    assert_eq!(cast.ty, "{id: int} @ (A,)");
    assert!(
        cast.plan.contains("cast %0 to list(struct(id: int))"),
        "{}",
        cast.plan
    );
}

#[test]
fn steps_look_inside() {
    check(
        "events.json",
        &[
            ("it.(tags.(it::text))", r#"[["new","vip"],"vip",null,[]]"#),
            (
                r#"it.(tags.(it::text = "vip"))"#,
                "[[false,true],true,null,[]]",
            ),
            ("it.amount.(it::?float)", "[10.0,12.5,null,[3.0,4.0]]"),
            ("(it.amount).(it::?float)", "[10.0,12.5,null,null]"),
            (
                r#"it.{id::int, vip: count(tags::?list(text)[it = "vip"]) ?? 0}"#,
                r#"[{"id":1,"vip":1},{"id":2,"vip":0},{"id":3,"vip":0},{"id":4,"vip":0}]"#,
            ),
            // A filter of a value that is not an array keeps it or gives null.
            (
                r#"it.(tags[(it::?text ?? "") = "vip"])"#,
                r#"[["vip"],"vip",null,[]]"#,
            ),
            (
                r#"it.(tags[it::text = "new"])"#,
                r#"[["new"],null,null,[]]"#,
            ),
            // A typed result is a dynamic value again.
            (
                "it.(user.{n: name::text})",
                r#"[{"n":"Ann"},{"n":"Bob"},null,{"n":"Cy"}]"#,
            ),
            (
                "it.(amount.(kind(it)))",
                r#"["int","text",null,["int","int"]]"#,
            ),
            (
                "it.(tags.(t => t::text))",
                r#"[["new","vip"],"vip",null,[]]"#,
            ),
        ],
    );
}

#[test]
fn objects_as_maps() {
    check(
        "events.json",
        &[
            (
                "it.(entries(user).key)",
                r#"[["name","age"],["name"],null,["name","age"]]"#,
            ),
            ("it.(kind(amount))", r#"["int","text",null,"list"]"#),
            ("kind(1)", "error: function 'kind' takes a dynamic value"),
        ],
    );
}

#[test]
fn to_dynamic() {
    check(
        "events.json",
        &[
            ("it.amount ?? 0", r#"[10,"12.5",0,[3,4]]"#),
            (
                "it.(amount ?? {none: true})",
                r#"[10,"12.5",{"none":true},[3,4]]"#,
            ),
            ("{a: 1, b: [1.5]}::dynamic", r#"{"a":1,"b":[1.5]}"#),
            ("[{a: 1}, {a: 2}]::list(dynamic)", r#"[{"a":1},{"a":2}]"#),
            ("[{a: 1}, {a: 2}]::dynamic.a", "[1,2]"),
            (
                "{a: 1}::dynamic::struct(a: float, b: int?)",
                r#"{"a":1.0,"b":null}"#,
            ),
            ("1::dynamic::text", r#""1""#),
            ("[[1], [2, 3]]::dynamic::list(list(int))", "[[1],[2,3]]"),
            ("int::dynamic", "error: no conversion from type to dynamic"),
            (
                "it::int",
                "error: the cast's target has 0 list levels, but the value has 1",
            ),
        ],
    );
}

#[test]
fn struct_types() {
    check(
        "events.json",
        &[
            (
                "struct(a: int, b: list(text?))",
                r#""struct(a: int, b: list(text?))""#,
            ),
            ("struct()", r#""struct()""#),
            (
                "struct(a: [int, text])",
                r#"["struct(a: int)","struct(a: text)"]"#,
            ),
            (
                "it.{u: user::?struct(name: text)}",
                r#"[{"u":{"name":"Ann"}},{"u":{"name":"Bob"}},{"u":null},{"u":{"name":"Cy"}}]"#,
            ),
            (
                "{a: 1}::struct(a: float)",
                "error: casts between struct types are not supported yet",
            ),
            (
                "struct(a: 1)",
                "error: struct() takes types, but a is not one",
            ),
        ],
    );
}

#[test]
fn issues() {
    check(
        "issues.json",
        &[
            (r#"it[state::text = "open"].number"#, "[101,103,104]"),
            (
                "it.{number::int, author: user.login::text, assignee: assignee.login::?text}",
                r#"[{"number":101,"author":"maria","assignee":"li"},{"number":102,"author":"li","assignee":null},{"number":103,"author":"docs-bot","assignee":null},{"number":104,"author":"sam","assignee":"maria"},{"number":105,"author":"maria","assignee":"li"}]"#,
            ),
            (
                "it.(labels.(name::?text ?? it::?text))",
                r#"[["bug","good first issue"],["enhancement"],[],["bug","performance"],"enhancement"]"#,
            ),
            (
                "it[has_value(pull_request)].{number, merged: pull_request.merged::bool}",
                r#"[{"number":102,"merged":true},{"number":105,"merged":false}]"#,
            ),
            (
                "it.{number::int, reactions: sum(entries(reactions).(value::int)) ?? 0}",
                r#"[{"number":101,"reactions":8},{"number":102,"reactions":2},{"number":103,"reactions":0},{"number":104,"reactions":20},{"number":105,"reactions":0}]"#,
            ),
            (
                "group(it.{author: user.login::text, comments: comments::?int ?? 0}, by: {author}).{author, issues: count(value), comments: sum(value.comments)}",
                r#"[{"author":"maria","issues":2,"comments":4},{"author":"li","issues":1,"comments":12},{"author":"docs-bot","issues":1,"comments":0},{"author":"sam","issues":1,"comments":9}]"#,
            ),
        ],
    );
}

#[test]
fn orders() {
    check(
        "orders.json",
        &[
            ("store", r#""Corner Books""#),
            (
                "orders.items.title",
                r#"[["Dune","Emma"],"Ulysses",["Dune","Beloved"],[]]"#,
            ),
            (
                "orders.(customer.name::?text ?? customer::?text)",
                r#"["Ann","Bob","guest","Ann"]"#,
            ),
            (
                "orders.(items[(price::?float ?? 0.0) > 9.0].title)",
                r#"[["Dune"],"Ulysses",["Dune"],[]]"#,
            ),
            (
                "orders::list(dynamic).{id::text, total: sum(items::?list(dynamic).((price::?float ?? 0.0) * (qty::?int ?? 1))) ?? 0.0}",
                r#"[{"id":"A-1","total":26.25},{"id":"A-2","total":0.0},{"id":"A-3","total":9.5},{"id":"A-4","total":0.0}]"#,
            ),
            // A name the group's rows do not have is a field of the document.
            (
                "group(orders::list(dynamic).{id::text}, by: {id}).{id, n: key.name}",
                r#"[{"id":"A-1","n":null},{"id":"A-2","n":null},{"id":"A-3","n":null},{"id":"A-4","n":null}]"#,
            ),
            // The catalog, type names included, comes before a field.
            (
                "orders.(o => o.items.{t: title::text, o: o.id::text})",
                r#"[[{"t":"Dune","o":"A-1"},{"t":"Emma","o":"A-1"}],{"t":"Ulysses","o":"A-2"},[{"t":"Dune","o":"A-3"},{"t":"Beloved","o":"A-3"}],[]]"#,
            ),
            (
                "orders.(items.(price::float))",
                "error: cannot cast null to float",
            ),
        ],
    );
}

#[test]
fn logs() {
    check(
        "logs.jsonl",
        &[
            (
                r#"it[level::text = "error"].{msg, error: error.type::?text ?? error::?text}"#,
                r#"[{"msg":"GET /orders","error":"Timeout"},{"msg":"POST /login","error":"bad password"}]"#,
            ),
            (
                "avg(it[has_value(duration_ms::?float)].(duration_ms::float))",
                "330.5",
            ),
            (
                "group(it.{level: level::text}, by: {level}).{level, n: count(value)}",
                r#"[{"level":"info","n":4},{"level":"warn","n":1},{"level":"error","n":2}]"#,
            ),
            ("it[(status::?int ?? 0) >= 500].msg", r#"["GET /orders"]"#),
        ],
    );
}

#[test]
fn package_json() {
    check(
        "package.json",
        &[
            (
                "entries(scripts).{name: key, run: value::text}",
                r#"[{"name":"build","run":"tsc"},{"name":"test","run":"vitest run"},{"name":"lint","run":"eslint ."}]"#,
            ),
            (
                "entries(devDependencies).key",
                r#"["typescript","vitest","eslint"]"#,
            ),
            (
                "{deps: count(entries(dependencies)), dev: count(entries(devDependencies))}",
                r#"{"deps":2,"dev":3}"#,
            ),
        ],
    );
}

#[test]
fn design_and_edges() {
    check(
        "events.json",
        &[
            ("it.(id::int)", "[1,2,3,4]"),
            (
                "it.(age::?int)",
                "[null,null,null,null]",
            ),
            (
                "{cutoff: 2, late: it[id::int > cutoff].{id::int}}",
                r#"{"cutoff":2,"late":[{"id":3},{"id":4}]}"#,
            ),
            ("{id: 0, rows: it.(id::int)}", r#"{"id":0,"rows":[0,0,0,0]}"#),
            (
                "it.(o => o.tags.(t => o.id))",
                "[[1,1],2,null,[]]",
            ),
            ("count(it.user[has_value(it)])", "4"),
            (
                "it.user.{n: name::?text}",
                r#"[{"n":"Ann"},{"n":"Bob"},null,{"n":"Cy"}]"#,
            ),
            ("it.(user!.name)", "error: 'dynamic' is not optional, but found null"),
            ("it.(tags ?? id)", r#"[["new","vip"],"vip",3,[]]"#),
            (
                "flatten(it)",
                "error: function 'flatten' takes no dynamic value; cast it, e.g. it::list(list(dynamic))",
            ),
            (
                "group(it, by: {id})",
                "error: function 'group' takes no dynamic value; cast it, e.g. it::list(struct(id: text))",
            ),
            (
                "it.(count(tags))",
                "error: function 'count' takes no dynamic value; cast it, e.g. tags::list(dynamic)",
            ),
            ("count(it.(tags::?list(dynamic)))", "4"),
            ("it.(1::id)", "error: the cast's target is not a type"),
            (
                "it.(1 // (id::int - 1))::dynamic",
                "error: division by zero",
            ),
            ("it.(not amount)", "error: operator 'not' takes no dynamic value; cast it, e.g. amount::bool"),
            ("it.(-amount)", "error: operator '-' takes no dynamic value; cast it, e.g. amount::float"),
            ("[it.(id), it.(amount)]", r#"[[1,2,3,4],[10,"12.5",null,[3,4]]]"#),
            ("group(it.{id::int, t: tags}, by: {t}).{n: count(value)}", r#"[{"n":1},{"n":1},{"n":1},{"n":1}]"#),
        ],
    );
}
