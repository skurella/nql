use std::io::{self, BufRead, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};

use nql::plan::builder::{Builder, Built};
use nql::plan::format::format_lqp;
use nql::plan::slots::post_order;
use nql::stdlib::corpus::load_catalogs;
use nql::stdlib::function_catalog;
use nql::stdlib::types::type_catalog;
use nql::syntax::ast::*;
use nql::syntax::parser::parse;
use nql::syntax::span::Span;
use nql::types::type_text::TypeFormatter;
use serde_json::{Value, json};

thread_local! { static ORDER: std::cell::RefCell<Vec<nql::plan::node::NodeId>> = const { std::cell::RefCell::new(Vec::new()) }; }

fn rec(built: &Built, name: &str, id: AstId, span: Span, out: &mut Vec<(String, usize, usize, String, i64)>) {
    if let Some(node) = built.try_lqp_of(id) {
        let text = TypeFormatter::default().format(built.plan.output_type(node));
        let at = ORDER.with(|o| o.borrow().iter().position(|n| *n == node).map_or(-1, |p| p as i64));
        out.push((name.to_string(), span.start, span.end, text, at));
    }
}

fn binder(built: &Built, b: &Option<Binder>, out: &mut Vec<(String, usize, usize, String, i64)>) {
    if let Some(b) = b {
        rec(built, "Binder", b.id, b.span, out);
    }
}

fn walk_struct(built: &Built, s: &Struct, out: &mut Vec<(String, usize, usize, String, i64)>) {
    rec(built, "Struct", s.id, s.span, out);
    binder(built, &s.binder, out);
    for f in &s.fields {
        match f {
            Field::Named(n) => {
                rec(built, "NamedField", n.id, n.span, out);
                walk(built, &n.expr, out)
            }
            Field::Star(s) => rec(built, "Star", s.id, s.span, out),
        }
    }
}

fn walk(built: &Built, e: &Expression, out: &mut Vec<(String, usize, usize, String, i64)>) {
    match e {
        Expression::Literal(n) => rec(built, "Literal", n.id, n.span, out),
        Expression::Struct(n) => walk_struct(built, n, out),
        Expression::ListLiteral(n) => {
            rec(built, "ListLiteral", n.id, n.span, out);
            for x in &n.elements {
                walk(built, x, out)
            }
        }
        Expression::Dot(n) => {
            rec(built, "Dot", n.id, n.span, out);
            walk(built, &n.source, out);
            walk(built, &n.body, out)
        }
        Expression::Bracket(n) => {
            rec(built, "Bracket", n.id, n.span, out);
            binder(built, &n.binder, out);
            walk(built, &n.operand, out);
            walk(built, &n.expr, out)
        }
        Expression::FieldAccess(n) => rec(built, "FieldAccess", n.id, n.span, out),
        Expression::StructProjection(n) => {
            rec(built, "StructProjection", n.id, n.span, out);
            walk_struct(built, &n.struct_, out)
        }
        Expression::ValueProjection(n) => {
            rec(built, "ValueProjection", n.id, n.span, out);
            binder(built, &n.binder, out);
            walk(built, &n.expr, out)
        }
        Expression::BinaryExpr(n) => {
            rec(built, "BinaryExpr", n.id, n.span, out);
            walk(built, &n.left, out);
            walk(built, &n.right, out)
        }
        Expression::UnaryExpr(n) => {
            rec(built, "UnaryExpr", n.id, n.span, out);
            walk(built, &n.operand, out)
        }
        Expression::Call(n) => {
            rec(built, "Call", n.id, n.span, out);
            for x in &n.args {
                walk(built, x, out)
            }
            for a in &n.named_args {
                rec(built, "NamedArgument", a.id, a.span, out);
                walk(built, &a.expr, out)
            }
        }
        Expression::NameRef(n) => rec(built, "NameRef", n.id, n.span, out),
        Expression::Pipe(n) => {
            rec(built, "Pipe", n.id, n.span, out);
            binder(built, &n.binder, out);
            walk(built, &n.input, out);
            walk(built, &n.body, out)
        }
        Expression::Coalesce(n) => {
            rec(built, "Coalesce", n.id, n.span, out);
            walk(built, &n.value, out);
            walk(built, &n.fallback, out)
        }
        Expression::AssertPresent(n) => {
            rec(built, "AssertPresent", n.id, n.span, out);
            walk(built, &n.operand, out)
        }
        Expression::Cast(n) => {
            rec(built, "Cast", n.id, n.span, out);
            walk(built, &n.operand, out);
            walk(built, &n.target, out)
        }
    }
}

fn run() {
    let corpus = std::fs::read_to_string("/home/user/nql/rust/corpus/corpus.json").unwrap();
    let mut schemas = load_catalogs(&corpus);
    // Extra catalogs (hidden_catalog.py): {name: catalog}.
    if let Ok(extra) = std::fs::read_to_string("/tmp/claude-0/s/013218108222/scratchpad/r4review/hidden.json") {
        let extra: serde_json::Value = serde_json::from_str(&extra).unwrap();
        for (name, catalog) in extra.as_object().unwrap() {
            schemas.push((name.clone(), nql::stdlib::corpus::load_catalog(&catalog.to_string())));
        }
    }
    let functions = function_catalog();
    let types = type_catalog();
    let mut out = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        if line.is_empty() {
            continue;
        }
        let (catalog, query): (String, String) = serde_json::from_str(&line).unwrap();
        let result = catch_unwind(AssertUnwindSafe(|| -> Value {
            let ast = match parse(&query) {
                Ok(ast) => ast,
                Err(e) => return json!({"err": ["parse", e.message, e.span.start, e.span.end]}),
            };
            let (_, schema) = schemas.iter().find(|(n, _)| *n == catalog).unwrap();
            let built = match Builder::new(schema, &functions, &types).build(&ast) {
                Ok(b) => b,
                Err(e) => {
                    return json!({"err": [format!("{:?}", e.kind).to_lowercase(), e.message, e.span.start, e.span.end]});
                }
            };
            let mut f = TypeFormatter::default();
            let plan = format_lqp(&built.plan, built.root, &mut f);
            let ty = f.format(built.plan.output_type(built.root));
            let order = post_order(&built.plan, built.root);
            ORDER.with(|o| *o.borrow_mut() = order.clone());
            let spans: Vec<Value> = order
                .into_iter()
                .map(|n| match built.source_span(n) {
                    Some(s) => json!([s.start, s.end]),
                    None => json!(null),
                })
                .collect();
            let mut tys = Vec::new();
            walk(&built, &ast, &mut tys);
            tys.sort();
            json!({"type": ty, "plan": plan, "spans": spans, "types": tys})
        }));
        let v = match result {
            Ok(v) => v,
            Err(p) => {
                let m = p.downcast_ref::<String>().cloned().or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
                json!({"panic": m})
            }
        };
        writeln!(out, "{v}").unwrap();
    }
}

fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    std::thread::Builder::new().stack_size(256 << 20).spawn(run).unwrap().join().unwrap();
}
