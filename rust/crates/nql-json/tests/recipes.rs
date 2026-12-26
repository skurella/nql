//! JSON files through a session: the recipes of the semi-structured prototype's
//! README (`nq/README.md` on `semi-structured-prototype`) over `rust/examples`,
//! and the `type` and `infer` options.

use nql::package::prelude::*;
use nql::session::Session;
use nql::types::syntax::type_syntax;
use nql_json::{to_json, Style};

fn open(file: &str, options: Options) -> Session {
    let path = format!("{}/../../examples/{file}", env!("CARGO_MANIFEST_DIR"));
    let mut session = Session::new().with(nql_json::package());
    session
        .open_location(None, &path, options)
        .unwrap_or_else(|e| panic!("{file}: {e}"));
    session
}

/// The result as compact JSON, or the error's message.
fn run(session: &Session, query: &str) -> std::result::Result<String, String> {
    let prepared = session.prepare(query).map_err(|e| e.message)?;
    let value = prepared.run().map_err(|e| e.message)?;
    Ok(to_json(prepared.ty(), &value, Style::Compact))
}

fn check(file: &str, recipes: &[(&str, &str)]) {
    let session = open(file, Options::new());
    for (query, expected) in recipes {
        assert_eq!(run(&session, query).as_deref(), Ok(*expected), "{query}");
    }
}

#[test]
fn events() {
    check(
        "events.json",
        &[
            ("it.user.name", r#"["Ann","Bob",null,"Cy"]"#),
            ("it.user.age", r#"[34,null,null,"41"]"#),
            ("it[has_value(tags)].id", "[1,2,4]"),
            ("it.(user.age::?int)", "[34,null,null,41]"),
            ("sum(it.(amount::?float ?? 0.0))", "22.5"),
            (
                "it.{id::int, name: user.name::?text}",
                r#"[{"id":1,"name":"Ann"},{"id":2,"name":"Bob"},{"id":3,"name":null},{"id":4,"name":"Cy"}]"#,
            ),
            (
                "it[(amount::?float ?? 0.0) > 10.0].{id::int}",
                r#"[{"id":2}]"#,
            ),
            ("it.(tags.(it::text))", r#"[["new","vip"],"vip",null,[]]"#),
            ("it.amount.(it::?float)", "[10.0,12.5,null,[3.0,4.0]]"),
            ("(it.amount).(it::?float)", "[10.0,12.5,null,null]"),
            (
                r#"it.{id::int, vip: count(tags::?list(text)[it = "vip"]) ?? 0}"#,
                r#"[{"id":1,"vip":1},{"id":2,"vip":0},{"id":3,"vip":0},{"id":4,"vip":0}]"#,
            ),
            (
                "it.(entries(user).key)",
                r#"[["name","age"],["name"],null,["name","age"]]"#,
            ),
        ],
    );
    let session = open("events.json", Options::new());
    let message = run(&session, "it.(amount + 1)").unwrap_err();
    assert!(
        message.starts_with("operator '+' takes no dynamic value"),
        "{message}"
    );
    let message = run(&session, "it.(user.age::int)").unwrap_err();
    assert_eq!(message, "cannot cast null to int");
    let prepared = session
        .prepare("it.{id::int, name: user.name::?text}")
        .unwrap();
    assert_eq!(
        type_syntax(prepared.ty()),
        "list(struct{id: int, name: text?})"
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
                "group(it.{author: user.login::text, comments: comments::?int ?? 0}, by: {author})\
                 .{author, issues: count(value), comments: sum(value.comments)}",
                r#"[{"author":"maria","issues":2,"comments":4},{"author":"li","issues":1,"comments":12},{"author":"docs-bot","issues":1,"comments":0},{"author":"sam","issues":1,"comments":9}]"#,
            ),
        ],
    );
}

#[test]
fn a_nested_document() {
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
            // The prototype prints the last total as `0`.
            (
                "orders::list(dynamic).{id::text, total: sum(items::?list(dynamic)\
                 .((price::?float ?? 0.0) * (qty::?int ?? 1))) ?? 0.0}",
                r#"[{"id":"A-1","total":26.25},{"id":"A-2","total":0.0},{"id":"A-3","total":9.5},{"id":"A-4","total":0.0}]"#,
            ),
        ],
    );
}

#[test]
fn log_lines() {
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
fn maps() {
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
fn a_type_is_read_by_the_session() {
    let line = "struct(ts: timestamp, level: text, status: int?, duration_ms: float?, port: int?)";
    let session = open("logs.jsonl", Options::new().with("type", line));
    assert_eq!(
        run(&session, "max(it.(duration_ms ?? 0.0))").as_deref(),
        Ok("1203.0")
    );
    assert_eq!(
        run(&session, r#"it[level = "warn"].{ts, status}"#).as_deref(),
        Ok(r#"[{"ts":"2026-11-27T10:00:06Z","status":200}]"#)
    );
    // The package's refusal of a type the session does not know.
    let mut session = Session::new().with(nql_json::package());
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/logs.jsonl");
    let error = session
        .open_location(None, path, Options::new().with("type", "struct(a: nope)"))
        .unwrap_err();
    assert_eq!(error.message, "no type \"nope\"");
}

#[test]
fn an_inferred_type_takes_typed_queries() {
    let infer = || Options::new().with("infer", true);
    let session = open("events.json", infer());
    assert_eq!(
        run(&session, "count(it[has_value(user)])").as_deref(),
        Ok("3")
    );
    assert_eq!(run(&session, "sum(it.id)").as_deref(), Ok("10"));
    let session = open("orders.json", infer());
    assert_eq!(run(&session, "store").as_deref(), Ok(r#""Corner Books""#));
    assert_eq!(run(&session, "count(orders)").as_deref(), Ok("4"));
    let session = open("logs.jsonl", infer());
    assert_eq!(
        run(&session, "count(it[has_value(port)])").as_deref(),
        Ok("1")
    );
    let session = open("package.json", infer());
    assert_eq!(
        run(&session, "count(entries(scripts::dynamic))").as_deref(),
        Ok("3")
    );
}
