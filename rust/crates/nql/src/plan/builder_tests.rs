//! Tests of the builder on a small catalog, and of the depth limit through
//! it. The corpus is checked by `nql conformance`.

use crate::error::ErrorKind;
use crate::plan::builder::{Builder, Built};
use crate::plan::catalog::SchemaCatalog;
use crate::plan::format::{format_lqp, TypeFormatter};
use crate::plan::node::NodeKind;
use crate::stdlib::function_catalog;
use crate::stdlib::types::{int, text, type_catalog};
use crate::syntax::ast::MAX_DEPTH;
use crate::syntax::parser::parse;
use crate::types::cardinality::{Alignment, Axis};
use crate::types::element::FieldDef;
use crate::types::ty::{list_depth, wrap, NqlType};
use crate::types::value::Value;

/// `xs: {a: int, b: text} @ (X,)`, `n: int`, and `groups: {k: int, ys:
/// {v: int} @ (Y,)} @ (G,)`.
fn catalog() -> SchemaCatalog {
    let scalar = |p| NqlType::primitive(&p, false);
    let table = |fields: Vec<FieldDef>, path: &str| {
        wrap(
            NqlType::structure(fields, false),
            &[Axis::new(Alignment::catalog(path), false)],
        )
    };
    let mut catalog = SchemaCatalog::new();
    catalog.register(
        "xs",
        table(
            vec![
                FieldDef::new("a", scalar(int())),
                FieldDef::new("b", scalar(text())),
            ],
            "xs",
        ),
        Value::List(Vec::new()),
    );
    catalog.register("n", scalar(int()), Value::Int(3));
    let ys = table(vec![FieldDef::new("v", scalar(int()))], "groups.ys");
    catalog.register(
        "groups",
        table(
            vec![FieldDef::new("k", scalar(int())), FieldDef::new("ys", ys)],
            "groups",
        ),
        Value::List(Vec::new()),
    );
    catalog
}

fn build(source: &str) -> Result<(Built, String), crate::error::NqlError> {
    let catalog = catalog();
    let functions = function_catalog();
    let types = type_catalog();
    let ast = parse(source).expect("the query parses");
    let built = Builder::new(&catalog, &functions, &types).build(&ast)?;
    let text = format_lqp(&built.plan, built.root, &mut TypeFormatter::new());
    Ok((built, text))
}

fn plan_of(source: &str) -> String {
    build(source).unwrap_or_else(|e| panic!("{source}: {e}")).1
}

fn error_of(source: &str) -> (ErrorKind, String) {
    let error = build(source)
        .err()
        .unwrap_or_else(|| panic!("{source} built"));
    (error.kind, error.message)
}

#[test]
fn a_projection_reads_each_field_once() {
    let text = plan_of("xs.{a, c: a + 1}");
    assert_eq!(text.matches("field_access").count(), 1, "{text}");
    assert!(text.contains("function + "), "{text}");
}

#[test]
fn a_catalog_name_is_scanned_at_each_reference() {
    let text = plan_of("[n, n]");
    assert_eq!(text.matches("scan \"n\"").count(), 2, "{text}");
}

#[test]
fn a_literal_in_a_projection_is_lifted_to_its_rows() {
    let text = plan_of("xs.{a, one: 1}");
    assert!(text.contains("lift"), "{text}");
}

#[test]
fn an_int_operand_converts_to_float() {
    let text = plan_of("n + 1.5");
    assert!(text.contains("cast"), "{text}");
}

#[test]
fn a_filter_mints_rows() {
    let (built, text) = build("xs[a > 1].b").unwrap();
    assert!(text.contains("filter"), "{text}");
    assert_eq!(list_depth(built.plan.ty(built.root)), 1);
}

#[test]
fn group_builds_a_key_and_a_value() {
    let text = plan_of("group(xs, by: {a})");
    assert!(text.contains("group "), "{text}");
    assert!(text.contains("\"key\""), "{text}");
    assert!(text.contains("\"value\""), "{text}");
    let text = plan_of("group(xs, by: {a}, into: {n: count(it)})");
    assert!(text.contains("aggregate count"), "{text}");
}

#[test]
fn group_inside_a_row_groups_each_row() {
    plan_of("groups.{k, g: group(ys, by: {v})}");
}

#[test]
fn flatten_and_has_value() {
    plan_of("flatten(groups.ys)");
    assert_eq!(
        error_of("has_value(n)"),
        (
            ErrorKind::Annotation,
            "has_value needs an optional value".to_string()
        )
    );
}

#[test]
fn errors_come_in_the_pythons_order_and_words() {
    let cases = [
        ("nope", ErrorKind::Annotation, "name 'nope' not in scope"),
        ("it", ErrorKind::Annotation, "name 'it' not in scope"),
        (
            "xs.{a}.b",
            ErrorKind::Annotation,
            "no field 'b'",
        ),
        (
            "1 + \"a\"",
            ErrorKind::Annotation,
            "function '+' not supported for these types",
        ),
        (
            "xs.(a) + xs.(a)",
            ErrorKind::Annotation,
            "function '+' cannot be applied between two lists; write it inside a value projection, e.g. items.(count * price)",
        ),
        (
            "flatten(xs)",
            ErrorKind::Annotation,
            "flatten input has nothing to flatten beneath the enclosing context; it needs a nested list",
        ),
        (
            "group(n)",
            ErrorKind::Annotation,
            "group requires a struct",
        ),
        (
            "group(xs, by: 1)",
            ErrorKind::Annotation,
            "'by:' must be a struct, e.g. by: {status}",
        ),
        (
            "group(xs, bye: {a})",
            ErrorKind::Annotation,
            "function 'group' has no parameter 'bye'",
        ),
        (
            "group(xs, xs)",
            ErrorKind::Annotation,
            "function 'group' takes 1 positional argument, got 2",
        ),
        (
            "count(1, 2)",
            ErrorKind::Annotation,
            "function 'count' takes 1 argument, got 2",
        ),
        ("nope(1)", ErrorKind::Annotation, "unknown function 'nope'"),
        (
            "group(xs, by: {a: b})",
            ErrorKind::Annotation,
            "group key 'a' is not a pure field reference; give the key another name, e.g. {k: ...}",
        ),
        (
            "xs[c]",
            ErrorKind::Annotation,
            "name 'c' not in scope",
        ),
        ("[]", ErrorKind::Annotation, "'[]' has no element type"),
        (
            "n[true]",
            ErrorKind::Annotation,
            "filter requires a list, but what it follows is a single value",
        ),
        (
            "{n: count(xs), s: sort(n)}",
            ErrorKind::Annotation,
            "sort requires a non-singleton input; 'n' is the field written before it here, one value and not a list",
        ),
        (
            "{n: count(xs), s: n[true]}",
            ErrorKind::Annotation,
            "filter requires a list, but what it follows is a single value; 'n' is the field written before it here, one value and not a list",
        ),
    ];
    for (source, kind, message) in cases {
        assert_eq!(error_of(source), (kind, message.to_string()), "{source}");
    }
}

#[test]
fn the_binder_takes_the_place_of_it() {
    let (kind, message) = error_of("xs.(x => it)");
    assert_eq!(kind, ErrorKind::Annotation);
    assert_eq!(
        message,
        "'it' is not bound here: the binder 'x' takes its place"
    );
}

#[test]
fn every_reachable_node_has_a_span() {
    use crate::plan::slots::slots;
    for source in [
        "xs.{a, one: 1, c: a + 1.5}",
        "group(xs, by: {a}, into: {n: count(it), bs: b})",
        "groups.{k, g: group(ys, by: {v})}",
        "xs[a > 1].(b)",
        "flatten(groups.ys).{v}",
    ] {
        let (built, _) = build(source).unwrap();
        let mut stack = vec![built.root];
        while let Some(node) = stack.pop() {
            let span = built.source_span(node);
            assert!(
                span.is_some(),
                "{source}: {node:?} {:?}",
                built.plan.kind(node)
            );
            stack.extend(slots(built.plan.kind(node)).into_iter().map(|s| s.child));
        }
    }
}

#[test]
fn the_ast_node_of_each_given_argument_has_a_type() {
    let ast = parse("group(xs, by: {a})").unwrap();
    let catalog = catalog();
    let functions = function_catalog();
    let types = type_catalog();
    let built = Builder::new(&catalog, &functions, &types)
        .build(&ast)
        .unwrap();
    let crate::syntax::ast::Expression::Call(call) = &ast else {
        panic!()
    };
    // The positional argument and the given `by:` struct are recorded.
    assert!(built.try_lqp_of(call.args[0].id()).is_some());
    let by = &call.named_args[0].expr;
    assert!(matches!(
        built.plan.kind(built.lqp_of(by.id())),
        NodeKind::Struct { .. }
    ));
}

// --- The depth limit, through the builder ------------------------------------

/// Parses and builds the longest query `make` gives that the parser accepts,
/// on this thread, and returns the depth reached.
fn build_at_the_limit(make: impl Fn(usize) -> String) -> u32 {
    let mut best = None;
    for n in 1..=MAX_DEPTH as usize + 2 {
        match parse(&make(n)) {
            Ok(ast) => best = Some((n, ast)),
            Err(_) => break,
        }
    }
    let (n, ast) = best.expect("a short query parses");
    assert!(
        parse(&make(n + 1)).is_err(),
        "the limit is reached by {}",
        make(1)
    );
    let depth = ast.depth();
    let catalog = catalog();
    let functions = function_catalog();
    let types = type_catalog();
    // Built or refused, but not a stack overflow.
    let _ = Builder::new(&catalog, &functions, &types).build(&ast);
    depth
}

/// On a stack of the size `nql-wasm` links with: a debug build needs more than
/// the 2 MB of a test thread.
#[test]
fn a_query_at_the_depth_limit_builds_for_each_recursive_construct() {
    std::thread::Builder::new()
        .stack_size(8 << 20)
        .spawn(build_each_construct_at_the_limit)
        .expect("spawn")
        .join()
        .expect("each construct builds");
}

fn build_each_construct_at_the_limit() {
    type Make = Box<dyn Fn(usize) -> String>;
    let constructs: Vec<(&str, Make)> = vec![
        (
            "struct",
            Box::new(|n| format!("{}1{}", "{a: ".repeat(n), "}".repeat(n))),
        ),
        ("dot", Box::new(|n| format!("xs{}", ".(it)".repeat(n)))),
        ("bracket", Box::new(|n| format!("xs{}", "[true]".repeat(n)))),
        ("binary", Box::new(|n| format!("1{}", " + 1".repeat(n)))),
        ("unary", Box::new(|n| format!("{}1", "- ".repeat(n)))),
        ("pipe", Box::new(|n| format!("1{}", " | it".repeat(n)))),
        (
            "list",
            Box::new(|n| format!("{}1{}", "[".repeat(n), "]".repeat(n))),
        ),
        (
            "call",
            Box::new(|n| format!("{}xs{}", "flatten(".repeat(n), ")".repeat(n))),
        ),
        ("coalesce", Box::new(|n| format!("1{}", " ?? 1".repeat(n)))),
        ("cast", Box::new(|n| format!("1{}", "::int".repeat(n)))),
        (
            "optional type",
            Box::new(|n| format!("int{}", " ?".repeat(n))),
        ),
        (
            "projection",
            Box::new(|n| format!("xs{}", ".{a}".repeat(n))),
        ),
    ];
    for (name, make) in constructs {
        let depth = build_at_the_limit(make);
        assert!(depth <= MAX_DEPTH, "{name}: {depth}");
        assert!(depth >= MAX_DEPTH - 2, "{name} stopped at {depth}");
    }
}
