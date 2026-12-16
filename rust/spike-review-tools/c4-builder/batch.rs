use std::io::{BufRead, Write};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::process::ExitCode;

use nql::plan::builder::{Builder, Built};
use nql::plan::format::TypeFormatter;
use nql::plan::slots::post_order;
use nql::syntax::ast::*;
use nql::syntax::parser::parse;
use nql::syntax::span::Span;

use crate::describe::{catalogs, describe, functions, types};

fn rec(out: &mut Vec<(String, usize, usize, String)>, built: &Built, kind: &str, id: AstId, span: Span) {
    if let Some(node) = built.try_lqp_of(id) {
        let ty = TypeFormatter::new().format(built.plan.ty(node));
        out.push((kind.to_string(), span.start, span.end, ty));
    }
}
fn binder(out: &mut Vec<(String, usize, usize, String)>, built: &Built, b: &Option<Binder>) {
    if let Some(b) = b { rec(out, built, "Binder", b.id, b.span); }
}
fn strukt(out: &mut Vec<(String, usize, usize, String)>, built: &Built, s: &Struct, as_expr: bool) {
    let _ = as_expr;
    rec(out, built, "Struct", s.id, s.span);
    binder(out, built, &s.binder);
    for f in &s.fields {
        if let Field::Named(n) = f { walk(out, built, &n.expr); }
    }
}
fn walk(out: &mut Vec<(String, usize, usize, String)>, built: &Built, e: &Expression) {
    match e {
        Expression::Literal(n) => rec(out, built, "Literal", n.id, n.span),
        Expression::Struct(s) => strukt(out, built, s, true),
        Expression::ListLiteral(n) => { rec(out, built, "ListLiteral", n.id, n.span); for x in &n.elements { walk(out, built, x); } }
        Expression::Dot(n) => { rec(out, built, "Dot", n.id, n.span); walk(out, built, &n.source); walk(out, built, &n.body); }
        Expression::FieldAccess(n) => rec(out, built, "FieldAccess", n.id, n.span),
        Expression::BinaryExpr(n) => { rec(out, built, "BinaryExpr", n.id, n.span); walk(out, built, &n.left); walk(out, built, &n.right); }
        Expression::UnaryExpr(n) => { rec(out, built, "UnaryExpr", n.id, n.span); walk(out, built, &n.operand); }
        Expression::Bracket(n) => { rec(out, built, "Bracket", n.id, n.span); binder(out, built, &n.binder); walk(out, built, &n.operand); walk(out, built, &n.expr); }
        Expression::Call(n) => { rec(out, built, "Call", n.id, n.span); for a in &n.args { walk(out, built, a); } for a in &n.named_args { walk(out, built, &a.expr); } }
        Expression::NameRef(n) => rec(out, built, "NameRef", n.id, n.span),
        Expression::Pipe(n) => { rec(out, built, "Pipe", n.id, n.span); binder(out, built, &n.binder); walk(out, built, &n.input); walk(out, built, &n.body); }
        Expression::StructProjection(n) => { rec(out, built, "StructProjection", n.id, n.span); strukt(out, built, &n.struct_, false); }
        Expression::ValueProjection(n) => { rec(out, built, "ValueProjection", n.id, n.span); binder(out, built, &n.binder); walk(out, built, &n.expr); }
        Expression::Coalesce(n) => { rec(out, built, "Coalesce", n.id, n.span); walk(out, built, &n.value); walk(out, built, &n.fallback); }
        Expression::AssertPresent(n) => { rec(out, built, "AssertPresent", n.id, n.span); walk(out, built, &n.operand); }
    }
}

pub fn run() -> ExitCode {
    crate::with_big_stack(|| {
        std::panic::set_hook(Box::new(|_| {}));
        let stdin = std::io::stdin();
        let mut out = std::io::BufWriter::new(std::io::stdout());
        for line in stdin.lock().lines() {
            let line = line.expect("stdin");
            if line.is_empty() { continue; }
            let (catalog, source): (String, String) = serde_json::from_str(&line).expect("json");
            let text = catch_unwind(AssertUnwindSafe(|| describe(&source, &catalog))).unwrap_or_else(|_| "PANIC in describe".to_string());
            let mut spans: Vec<(usize, usize)> = Vec::new();
            let mut tys: Vec<(String, usize, usize, String)> = Vec::new();
            if let Ok(ast) = parse(&source) {
                let cat = catalogs().get(&catalog).unwrap();
                let r = catch_unwind(AssertUnwindSafe(|| Builder::new(cat, functions(), types()).build(&ast)));
                if let Ok(Ok(built)) = r {
                    for node in post_order(&built.plan, built.root) {
                        let s = built.source_span(node).unwrap_or(Span::new(999999, 999999));
                        spans.push((s.start, s.end));
                    }
                    walk(&mut tys, &built, &ast);
                    tys.sort();
                }
            }
            let record = serde_json::json!({"text": text, "spans": spans, "types": tys});
            writeln!(out, "{record}").expect("stdout");
        }
        ExitCode::SUCCESS
    })
}

pub fn rules() -> ExitCode {
    let stdin = std::io::stdin();
    let mut out = std::io::BufWriter::new(std::io::stdout());
    for line in stdin.lock().lines() {
        let line = line.expect("stdin");
        if line.is_empty() { continue; }
        let (source, text): (String, String) = serde_json::from_str(&line).expect("json");
        let sections = crate::rules::apply_rules(crate::rules::split_sections(&text), &source);
        let joined = sections.into_iter().map(|s| s.text).collect::<Vec<_>>().join("\n");
        writeln!(out, "{}", serde_json::Value::String(joined)).expect("stdout");
    }
    ExitCode::SUCCESS
}
