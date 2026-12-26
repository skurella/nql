//! Tests of the parser: spans, literals, escapes, keywords, errors and the
//! depth limit.

use crate::syntax::ast::MAX_DEPTH;
use crate::syntax::ast_format::format_ast;
use crate::syntax::error_format::format_error;
use crate::syntax::parser::{decode_text, parse};
use crate::syntax::span::Span;

fn ast(source: &str) -> String {
    format_ast(&parse(source).unwrap_or_else(|e| panic!("{source:?}: {e}")))
}

fn error(source: &str) -> String {
    let e = parse(source).expect_err(source);
    format_error(&e, source)
}

fn message(source: &str) -> String {
    parse(source).expect_err(source).message
}

#[test]
fn spans_include_parentheses_and_move_to_the_dot() {
    assert_eq!(
        ast("(x).a"),
        "dot @0:5\n  name_ref \"x\" @1:2\n  field_access \"a\" @0:5\n"
    );
    assert_eq!(ast("(1+2)*3").lines().next(), Some("binary_expr * @0:7"));
    assert_eq!(
        ast("{(x)}").lines().nth(1),
        Some("  named_field \"x\" @1:4")
    );
}

#[test]
fn literals() {
    assert_eq!(ast("007"), "literal 7 @0:3\n");
    assert_eq!(ast("1.e3"), "literal 1000.0 @0:4\n");
    assert_eq!(ast(".5"), "literal 0.5 @0:2\n");
    assert_eq!(ast("true"), "literal true @0:4\n");
    assert_eq!(ast("1e999"), "literal inf @0:5\n");
    assert_eq!(
        ast("9223372036854775807"),
        "literal 9223372036854775807 @0:19\n"
    );
    assert_eq!(
        message("9223372036854775808"),
        "integer literal out of range"
    );
}

#[test]
fn text_escapes() {
    let text = decode_text;
    assert_eq!(text(r#""a\nb\t\\\"\'""#).unwrap(), "a\nb\t\\\"'");
    assert_eq!(text(r#""\a\b\f\v\r""#).unwrap(), "\u{7}\u{8}\u{c}\u{b}\r");
    assert_eq!(text(r#""\0\7\101\1018\777""#).unwrap(), "\0\u{7}AA8\u{1ff}");
    assert_eq!(text(r#""\x41\u00e9\U0001F600""#).unwrap(), "Aé😀");
    // An unknown escape is kept as written.
    assert_eq!(text(r#""\d\8\é""#).unwrap(), "\\d\\8\\é");
    // Backslash and carriage return continue the line.
    assert_eq!(text("\"a\\\rb\"").unwrap(), "ab");
    assert_eq!(
        text("\"a\rb\"").unwrap_err(),
        "invalid character in text literal"
    );
    assert_eq!(
        text("\"a\0b\"").unwrap_err(),
        "invalid character in text literal"
    );
    for bad in [
        r#""\x4""#,
        r#""\xg1""#,
        r#""\u12""#,
        r#""\ud800""#,
        r#""\U00110000""#,
        r#""\U0000d800""#,
    ] {
        assert_eq!(
            text(bad).unwrap_err(),
            "invalid escape in text literal",
            "{bad}"
        );
    }
    for bad in [r#""\N{BULLET}""#, r#""\N""#, r#""\N{}""#] {
        assert_eq!(
            text(bad).unwrap_err(),
            "unsupported escape \\N{...}",
            "{bad}"
        );
    }
    assert_eq!(
        error(r#""\x4""#),
        "invalid escape in text literal\n\n1 | \"\\x4\"\n  | ^^^^^"
    );
}

#[test]
fn keywords_parse_as_python_does() {
    for source in [
        "and",
        "[and, or]",
        "x and and",
        "or(1)",
        "{and}",
        "x | and => and",
        "{x: 1}.not",
        "x + not",
        "x = not",
        "- not",
        "1 // not",
        "x ?? not.a",
        "1 - not * 2",
        "x < not and y",
        "{not: 1}",
        "{true: 1}",
        "f(not: 1)",
    ] {
        parse(source).unwrap_or_else(|e| panic!("{source}: {e}"));
    }
    assert_eq!(ast("and"), "name_ref \"and\" @0:3\n");
    assert_eq!(
        message("1 andy"),
        "unexpected token 'andy' at line 1, column 3"
    );
}

#[test]
fn parse_errors() {
    assert_eq!(message(""), "empty input");
    assert_eq!(message(" \u{a0}\n"), "empty input");
    assert_eq!(message("-- comment"), "empty input");
    assert_eq!(message("1e"), "unexpected token 'e' at line 1, column 2");
    assert_eq!(
        message("1 +"),
        "unexpected end of input at line 1, column 4"
    );
    assert_eq!(message("("), "unexpected end of input at line 1, column 2");
    assert_eq!(
        message("1 $ "),
        "unexpected character '$' at line 1, column 3"
    );
    assert_eq!(
        error("\"a\nb\""),
        "unexpected character '\"' at line 1, column 1\n\n1 | \"a\n  | ^\n2 | b\""
    );
    assert_eq!(
        message("'"),
        "unexpected character \"'\" at line 1, column 1"
    );
    assert_eq!(message("1 2"), "unexpected token '2' at line 1, column 3");
    assert_eq!(
        message("{it}"),
        "could not infer the name of the field; give it a name, e.g. {n: ...}"
    );
    assert_eq!(
        message("{it: 1}"),
        "'it' is a reserved word and cannot name a field"
    );
    assert_eq!(
        message("it(1)"),
        "'it' is a reserved word and cannot name a function"
    );
    assert!(parse("x | it => it").is_ok());
}

#[test]
fn the_first_deferred_error_in_post_order_wins_and_a_parse_error_beats_it() {
    assert_eq!(
        message("{it: {it}}"),
        "could not infer the name of the field; give it a name, e.g. {n: ...}"
    );
    assert_eq!(
        message("{it: 1, 99999999999999999999}"),
        "'it' is a reserved word and cannot name a field"
    );
    assert_eq!(
        message("{99999999999999999999, it: 1}"),
        "integer literal out of range"
    );
    assert_eq!(
        message("{it: 1} +"),
        "unexpected end of input at line 1, column 10"
    );
}

/// The depth of the AST of `source` if it parses.
fn depth_of(source: &str) -> Option<u32> {
    parse(source).ok().map(|e| e.depth())
}

/// Check one construct: the deepest query that parses is at the limit (or
/// within `step` of it, for a construct that adds `step` per level), formats,
/// and one level more is the depth error, as are 100,000 levels.
fn check_limit(name: &str, build: impl Fn(usize) -> String, step: u32) {
    let mut k = 1;
    let mut last_ok = 0;
    while let Some(depth) = depth_of(&build(k)) {
        assert!(depth <= MAX_DEPTH, "{name}: {depth}");
        last_ok = depth;
        k += 1;
        assert!(k < 1000, "{name}: no limit");
    }
    assert!(last_ok > MAX_DEPTH - step, "{name}: deepest is {last_ok}");
    let ok = parse(&build(k - 1)).unwrap();
    assert!(!format_ast(&ok).is_empty());
    let e = parse(&build(k)).unwrap_err();
    assert_eq!(e.message, "expression nested too deeply", "{name}");
    assert_eq!(
        parse(&build(100_000)).unwrap_err().message,
        "expression nested too deeply",
        "{name}"
    );
}

#[test]
fn depth_limit_for_each_recursive_construct() {
    check_limit("binary", |k| vec!["1"; k].join("+"), 1);
    check_limit("unary minus", |k| format!("{}1", "- ".repeat(k)), 1);
    check_limit("not", |k| format!("{}1", "not ".repeat(k)), 1);
    check_limit(
        "list",
        |k| format!("{}1{}", "[".repeat(k), "]".repeat(k)),
        1,
    );
    check_limit(
        "struct",
        |k| format!("{}1{}", "{a: ".repeat(k), "}".repeat(k)),
        2,
    );
    check_limit("dot chain", |k| format!("x{}", ".a".repeat(k)), 1);
    check_limit(
        "brackets in a dot body",
        |k| format!("x.a{}", "[p]".repeat(k)),
        1,
    );
    check_limit("brackets", |k| format!("x{}", "[p]".repeat(k)), 1);
    check_limit("pipe", |k| vec!["1"; k].join("|"), 1);
    check_limit("coalesce", |k| vec!["x"; k].join("??"), 1);
    check_limit("assert present", |k| format!("x{}", "!".repeat(k)), 1);
    check_limit(
        "call",
        |k| format!("{}1{}", "f(".repeat(k), ")".repeat(k)),
        1,
    );
    check_limit(
        "named argument",
        |k| format!("{}1{}", "f(a: ".repeat(k), ")".repeat(k)),
        2,
    );
    check_limit("value projection", |k| format!("x{}", ".(a)".repeat(k)), 1);
    check_limit("struct projection", |k| format!("x{}", ".{a}".repeat(k)), 2);
}

#[test]
fn parentheses_add_no_depth() {
    let source = format!("{}1{}", "(".repeat(100_000), ")".repeat(100_000));
    assert_eq!(depth_of(&source), Some(1));
}

#[test]
fn depth_error_span_is_the_first_node_over_the_limit() {
    let source = vec!["1"; 257].join("+");
    let e = parse(&source).unwrap_err();
    assert_eq!(e.span, Span::new(0, source.len()));
}

#[test]
fn a_comma_run_is_a_parse_error_in_lists_structs_and_calls() {
    for (source, at) in [
        ("[1,,]", "line 1, column 4"),
        ("[1,,,]", "line 1, column 4"),
        ("[1,,2]", "line 1, column 4"),
        ("[[1,,],]", "line 1, column 5"),
        ("[,]", "line 1, column 2"),
        ("{a,,}", "line 1, column 4"),
        ("{,}", "line 1, column 2"),
        ("f(1,,)", "line 1, column 5"),
        ("f(a: 1,,)", "line 1, column 8"),
        ("f(,)", "line 1, column 3"),
    ] {
        assert_eq!(
            message(source),
            format!("unexpected token ',' at {at}"),
            "{source}"
        );
    }
    assert!(parse("[1,]").is_ok());
    assert!(parse("{a,}").is_ok());
    assert!(parse("f(1,)").is_ok());
}

#[test]
fn a_keyless_field_over_a_too_deep_expression_is_the_depth_error() {
    for source in [
        format!("{{x{}}}", ".{a}".repeat(255)),
        format!("{{x.{{a}}{}}}", "[1]".repeat(255)),
    ] {
        assert_eq!(message(&source), "expression nested too deeply");
    }
}

#[test]
fn keyless_fields_over_dot_bodies_and_the_depth_limit() {
    let no_name = |source: &str| message(source);
    assert!(
        no_name("{x.{a}.(a)}").contains("name"),
        "{}",
        no_name("{x.{a}.(a)}")
    );
    // `!` at, just under and past the limit, inside a keyless field.
    let mut saw_depth_error = false;
    for k in 245..=258 {
        let source = format!("{{x{}!}}", ".{a}".repeat(k));
        if let Err(e) = parse(&source) {
            saw_depth_error |= e.message == "expression nested too deeply";
        }
        let source = format!("{{x{}.(a)!}}", ".{a}".repeat(k));
        let _ = parse(&source);
    }
    assert!(saw_depth_error);
}

#[test]
fn casts_and_optional_types_parse() {
    assert_eq!(
        ast("x::?list(int?)?"),
        "cast_if @0:15\n  name_ref \"x\" @0:1\n  unary_expr ? @4:15\n    call \"list\" @4:14\n      \
         unary_expr ? @9:13\n        name_ref \"int\" @9:12\n"
    );
    // A `?` after a target belongs to it; `!` and a step take the cast.
    assert!(ast("x::int!").starts_with("assert_present @0:7\n  cast @0:6\n"));
    assert!(ast("x::int.a").starts_with("dot @0:8\n  cast @0:6\n"));
    assert_eq!(message("x::1.a"), message("x::1.a"));
    assert!(message("x::").starts_with("unexpected end of input"));
    assert!(message("group(x, it: {})").starts_with("'it' is a reserved word"));
}

#[test]
fn a_keyless_path_is_named_by_its_last_step() {
    for query in [
        "{a.b}",
        "{a.b.c}",
        "{a.b[x > 0]}",
        "{a.b.{c}}",
        "{a.b!}",
        "{a.b::int}",
        "{a.b[:2]}",
    ] {
        assert!(parse(query).is_ok(), "{query}");
    }
    for query in ["{a.(b)}", "{a.it}", "{it}"] {
        assert!(parse(query).is_err(), "{query}");
    }
}
