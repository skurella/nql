//! Tests of the builder on a small catalog, with the default functions and
//! types, and of the depth limit through it. The corpus is checked by
//! `nql-conformance`.

use std::collections::HashMap;

use crate::error::{ErrorKind, NqlError};
use crate::plan::builder::{Builder, Built};
use crate::plan::catalog::SchemaCatalog;
use crate::plan::format::format_lqp;
use crate::plan::functions::FunctionCatalog;
use crate::plan::node::NodeKind;
use crate::plan::slots::slots;
use crate::plan::test_support::{
    axis, int_type, lists, optional, optional_axis, struct_of, text_type,
};
use crate::stdlib::function_catalog;
use crate::stdlib::types::type_catalog;
use crate::syntax::ast::{Expression, MAX_DEPTH};
use crate::syntax::parser::parse;
use crate::types::nql_type::NqlType;
use crate::types::type_text::TypeFormatter;
use crate::types::value::Value;

/// The tables
///
/// - `xs: {a: int, b: text} @ (X,)` and `n: int`;
/// - `groups: {k: int, ys: {v: int} @ (Y,)} @ (G,)`;
/// - `rows: {f: int}? @ (R,)`, optional elements;
/// - `maybe: int @ (M?,)`, an optional list;
/// - `marks: int? @ (Z,)`;
/// - `one: {g: int}?`;
/// - `deep: {g: {g: … int}}`, `g` nested `MAX_DEPTH` times.
fn catalog() -> SchemaCatalog {
    let mut catalog = SchemaCatalog::new();
    let mut register = |name: &str, nql_type: NqlType| {
        catalog.register(name, nql_type, Value::Null);
    };
    let row = struct_of(&[("a", int_type()), ("b", text_type())]);
    register("xs", lists(row, &[&axis("xs")]));
    register("n", int_type());
    let ys = lists(struct_of(&[("v", int_type())]), &[&axis("groups.ys")]);
    let group = struct_of(&[("k", int_type()), ("ys", ys)]);
    register("groups", lists(group, &[&axis("groups")]));
    let f = struct_of(&[("f", int_type())]);
    register("rows", lists(optional(f), &[&axis("rows")]));
    register(
        "maybe",
        lists(int_type(), &[&optional_axis(&axis("maybe"))]),
    );
    register("marks", lists(optional(int_type()), &[&axis("marks")]));
    register("one", optional(struct_of(&[("g", int_type())])));
    let deep = (0..MAX_DEPTH).fold(int_type(), |inner, _| struct_of(&[("g", inner)]));
    register("deep", deep);
    catalog
}

/// The plan of `source` and its text, with the root's type.
struct Outcome {
    built: Built,
    plan: String,
    root_type: String,
}

fn build_on(
    catalog: &SchemaCatalog,
    functions: &FunctionCatalog,
    source: &str,
) -> Result<Outcome, NqlError> {
    let types = type_catalog();
    let ast = parse(source).expect("the query parses");
    let built = Builder::new(catalog, functions, &types).build(&ast)?;
    let mut formatter = TypeFormatter::default();
    let plan = format_lqp(&built.plan, built.root, &mut formatter);
    // Named apart from the plan's, from `A`.
    let root_type = TypeFormatter::default().format(built.plan.output_type(built.root));
    Ok(Outcome {
        built,
        plan,
        root_type,
    })
}

fn build(source: &str) -> Result<Outcome, NqlError> {
    build_on(&catalog(), &function_catalog(), source)
}

fn built(source: &str) -> Outcome {
    build(source).unwrap_or_else(|error| panic!("{source}: {error}"))
}

fn plan_of(source: &str) -> String {
    built(source).plan
}

fn type_of(source: &str) -> String {
    built(source).root_type
}

fn error_of(source: &str) -> (ErrorKind, String) {
    match build(source) {
        Ok(outcome) => panic!("{source} built: {}", outcome.plan),
        Err(error) => (error.kind, error.message),
    }
}

fn annotation(message: &str) -> (ErrorKind, String) {
    (ErrorKind::Annotation, message.to_string())
}

#[test]
fn a_field_is_read_by_one_node() {
    let plan = plan_of("xs.{a, c: a + 1, d: it.a}");

    assert_eq!(plan.matches("field_access").count(), 1, "{plan}");
    assert!(plan.contains("function + "), "{plan}");
}

#[test]
fn a_catalog_name_is_scanned_at_each_reference() {
    let plan = plan_of("[n, n]");

    assert_eq!(plan.matches("scan \"n\"").count(), 2, "{plan}");
}

#[test]
fn a_type_name_is_a_type_literal_unless_a_table_hides_it() {
    assert_eq!(plan_of("int"), "%0 = literal int : type\n");
    assert_eq!(plan_of("bool"), "%0 = literal bool : type\n");
    assert_eq!(
        plan_of("timestamp?"),
        "%0 = literal timestamp : type\n%1 = function ? (%0) : type\n"
    );

    let mut hiding = SchemaCatalog::new();
    hiding.register("int", text_type(), Value::Null);
    let shadowed = build_on(&hiding, &function_catalog(), "int").unwrap();

    assert_eq!(shadowed.plan, "%0 = scan \"int\" : text\n");
}

#[test]
fn a_struct_without_fields_is_lifted_to_its_rows() {
    let plan = plan_of("xs.{}");

    assert!(plan.contains("struct {} : {}\n"), "{plan}");
    assert!(plan.contains("lift"), "{plan}");
}

#[test]
fn an_int_operand_converts_to_float() {
    let plan = plan_of("n + 1.5");

    assert!(plan.contains("cast %0 to float"), "{plan}");
}

#[test]
fn a_filter_mints_rows() {
    assert_eq!(type_of("xs[a > 1].b"), "text @ (A,)");
}

#[test]
fn a_step_over_an_element_that_may_be_null_asserts_it_present() {
    let outcome = built("rows.(f)");

    assert!(
        outcome.plan.contains("assert_present %0 depth 1"),
        "{}",
        outcome.plan
    );
    assert_eq!(outcome.root_type, "int? @ (A,)");
    assert_eq!(type_of("one.{g}"), "{g: int}?");
    // An optional list is not a step over null elements.
    assert!(!plan_of("maybe.(it)").contains("assert_present"));
}

#[test]
fn optional_lists_stay_optional() {
    assert_eq!(type_of("maybe.(it + 1)"), "int @ (A?,)");
    assert_eq!(type_of("maybe[it > 1]"), "int @ (A?,)");
    assert_eq!(type_of("count(maybe)"), "int?");
    assert_eq!(type_of("has_value(maybe)"), "bool");
    assert_eq!(type_of("has_value(marks)"), "bool @ (A,)");
    assert_eq!(type_of("maybe!"), "int @ (A,)");
    assert_eq!(type_of("marks ?? 0"), "int @ (A,)");
}

#[test]
fn group_builds_a_key_and_a_value() {
    let plan = plan_of("group(xs, by: {a})");
    assert!(plan.contains("group "), "{plan}");
    assert!(plan.contains("\"key\""), "{plan}");
    assert!(plan.contains("\"value\""), "{plan}");

    let plan = plan_of("group(xs, by: {a}, into: {n: count(it)})");
    assert!(plan.contains("aggregate count"), "{plan}");

    let plan = plan_of("group(xs, by: {}, into: {})");
    assert!(plan.contains("lift"), "{plan}");

    plan_of("groups.{k, g: group(ys, by: {v})}");
}

#[test]
fn errors_have_pythons_words() {
    let cases = [
        ("nope", annotation("name 'nope' not in scope")),
        ("it", annotation("name 'it' not in scope")),
        (
            "xs.(x => it)",
            annotation("'it' is not bound here: the binder 'x' takes its place"),
        ),
        ("xs.{a}.b", annotation("no field 'b'")),
        ("n.f", annotation("cannot access field on non-struct type")),
        ("{a: 1, a: 2}", annotation("duplicate field 'a'")),
        ("{*}", annotation("'*' has nothing to expand")),
        ("n | {*}", annotation("'*' needs a struct to expand")),
        (
            "{x => a: 1}",
            annotation("a struct literal takes no binder"),
        ),
        (
            "n[true]",
            annotation("filter requires a list, but what it follows is a single value"),
        ),
        ("xs[1]", annotation("filter predicate must be bool")),
        (
            "xs[marks]",
            annotation(
                "filter predicate has incompatible cardinality: it's a list for each element",
            ),
        ),
        (
            "xs[a > marks!]",
            annotation(
                "filter predicate has incompatible cardinality: it's a list for each element",
            ),
        ),
        ("[]", annotation("'[]' has no element type")),
        (
            "[1, \"a\"]",
            annotation("the list literal's elements have different types"),
        ),
        (
            "n ?? 1",
            annotation("'??' needs an optional value on its left"),
        ),
        (
            "marks! ?? 1",
            annotation("'??' needs an optional value on its left"),
        ),
        (
            "marks ?? \"a\"",
            annotation("'??' fallback must have the type of the optional value on its left"),
        ),
        (
            "marks ?? marks",
            (
                ErrorKind::Unsupported,
                "'??' on lists is not supported yet".to_string(),
            ),
        ),
        ("n!", annotation("'!' needs an optional value")),
        (
            "has_value(n)",
            annotation("has_value needs an optional value"),
        ),
        (
            "1 + \"a\"",
            annotation("function '+' not supported for these types"),
        ),
        (
            "- \"a\"",
            annotation("function '-' not supported for this type"),
        ),
        (
            "xs.(a) + xs.(a)",
            annotation(
                "function '+' cannot be applied between two lists; write it inside a value projection, e.g. items.(count * price)",
            ),
        ),
        ("nope(1)", annotation("unknown function 'nope'")),
        ("and(true, false)", annotation("unknown function 'and'")),
        ("or(true, false)", annotation("unknown function 'or'")),
        (
            "count(1, 2)",
            annotation("function 'count' takes 1 argument, got 2"),
        ),
        (
            "group(xs, xs)",
            annotation("function 'group' takes 1 positional argument, got 2"),
        ),
        (
            "group(xs, bye: {a})",
            annotation("function 'group' has no parameter 'bye'"),
        ),
        (
            "group(input: xs)",
            annotation("parameter 'input' of function 'group' is passed by position"),
        ),
        (
            "group(xs, by: {a}, by: {a})",
            annotation("duplicate argument 'by'"),
        ),
        (
            "group(xs, by: 1)",
            annotation("'by:' must be a struct, e.g. by: {status}"),
        ),
        ("group(n)", annotation("group requires a struct")),
        (
            "group(one!)",
            annotation("group requires a non-singleton input"),
        ),
        (
            "group(rows)",
            (
                ErrorKind::Unsupported,
                "group of a list with optional elements is not supported yet".to_string(),
            ),
        ),
        (
            "group(xs, by: {value: a})",
            annotation("group key 'value' conflicts with group value field"),
        ),
        (
            "group(xs, by: {a: b})",
            annotation(
                "group key 'a' is not a pure field reference; give the key another name, e.g. {k: ...}",
            ),
        ),
        (
            "group(xs, by: {a}, into: {a: 1})",
            annotation("duplicate field 'a'"),
        ),
        (
            "flatten(xs)",
            annotation(
                "flatten input has nothing to flatten beneath the enclosing context; it needs a nested list",
            ),
        ),
        (
            "count(n)",
            annotation(
                "aggregate 'count' operand has nothing to fold beneath the enclosing context",
            ),
        ),
        ("n::float", annotation("casts are not implemented yet")),
        ("n::?float", annotation("casts are not implemented yet")),
        // A cast's children are not visited.
        ("nope::float", annotation("casts are not implemented yet")),
    ];
    for (source, expected) in cases {
        assert_eq!(error_of(source), expected, "{source}");
    }
}

#[test]
fn an_operator_the_catalog_lacks_is_unknown() {
    let functions = FunctionCatalog::new(HashMap::new());
    let cases = [
        ("1 + 1", "unknown operator '+'"),
        ("- n", "unknown unary operator '-'"),
    ];

    for (source, message) in cases {
        let built = build_on(&catalog(), &functions, source);

        let error = built.err().expect("no operator");
        assert_eq!(error.message, message);
    }
}

#[test]
fn every_reachable_node_has_a_span() {
    for source in [
        "xs.{a, one: 1, c: a + 1.5}",
        "group(xs, by: {a}, into: {n: count(it), bs: b})",
        "group(xs, by: {}, into: {})",
        "group(xs)",
        "groups.{k, g: group(ys, by: {v})}",
        "xs[a > 1].(b)",
        "rows.(f)",
        "flatten(groups.ys).{v}",
    ] {
        let built = built(source).built;
        let mut stack = vec![built.root];
        while let Some(node) = stack.pop() {
            let kind = built.plan.kind(node);
            assert!(built.source_span(node).is_some(), "{source}: {kind:?}");
            stack.extend(slots(kind).into_iter().map(|slot| slot.child));
        }
    }
}

#[test]
fn a_given_argument_and_a_binder_have_types() {
    let ast = parse("group(xs, by: {g => a})").unwrap();
    let types = type_catalog();
    let catalog = catalog();
    let functions = function_catalog();
    let built = Builder::new(&catalog, &functions, &types)
        .build(&ast)
        .unwrap();
    let Expression::Call(call) = &ast else {
        panic!("a call");
    };
    let Expression::Struct(by) = &*call.named_args[0].expr else {
        panic!("a struct");
    };
    let binder = by.binder.as_ref().expect("a binder");

    assert!(built.try_lqp_of(call.args[0].id()).is_some());
    assert!(matches!(
        built.plan.kind(built.lqp_of(by.id)),
        NodeKind::Struct { .. }
    ));
    assert_eq!(built.lqp_of(binder.id), built.lqp_of(call.args[0].id()));
}

// --- The depth limit, through the builder ------------------------------------

/// The stack the depth-limit test builds on: half of the 2 MiB a thread gets by
/// default, which leaves a caller room.
const BUILD_STACK: usize = 1 << 20;

/// Parses and builds the longest query `make` gives that the parser accepts, on
/// this thread, and returns its depth.
fn build_at_the_limit(make: &dyn Fn(usize) -> String) -> u32 {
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
    let catalog = catalog();
    let functions = function_catalog();
    let types = type_catalog();
    // Built or refused, but not a stack overflow.
    let _ = Builder::new(&catalog, &functions, &types).build(&ast);
    ast.depth()
}

/// `open` n times, `middle`, then `close` n times.
fn nested(open: &str, middle: &str, close: &str, n: usize) -> String {
    format!("{}{middle}{}", open.repeat(n), close.repeat(n))
}

#[test]
fn a_query_at_the_depth_limit_builds_for_each_recursive_construct() {
    std::thread::Builder::new()
        .stack_size(BUILD_STACK)
        .spawn(build_each_construct_at_the_limit)
        .expect("the thread starts")
        .join()
        .expect("every construct builds");
}

fn build_each_construct_at_the_limit() {
    // Each is what comes before, in and after the nesting. A cast is not here:
    // it is refused before its operand is built, so it does not recurse.
    let constructs: [(&str, &str, &str); 19] = [
        ("{a: ", "1", "}"),
        ("[", "1", "]"),
        ("", "1", " + 1"),
        ("- ", "1", ""),
        ("", "1", " | it"),
        ("", "one", " ?? one"),
        ("", "n", "!"),
        ("", "xs", ".(it)"),
        ("", "xs", ".{a}"),
        ("", "xs", "[true]"),
        ("", "deep", ".g"),
        ("xs.(", "1", ")"),
        ("flatten(", "xs", ")"),
        ("count(", "xs", ")"),
        ("has_value(", "one", ")"),
        ("list(", "int", ")"),
        ("group(", "xs", ")"),
        ("group(xs, by: {a: ", "1", "})"),
        ("group(xs, into: {v: ", "1", "})"),
    ];
    for (open, middle, close) in constructs {
        let make = |n| nested(open, middle, close, n);

        let depth = build_at_the_limit(&make);

        assert!(depth <= MAX_DEPTH, "{}: {depth}", make(1));
        assert!(depth >= MAX_DEPTH - 4, "{} stopped at {depth}", make(1));
    }
}
