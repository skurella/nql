//! Tests of the parser: spans, literals, escapes, keywords, errors and the
//! depth limit.

use crate::syntax::ast::{Expression, Field, MAX_DEPTH};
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
    assert_eq!(
        text("\"\\\0\"").unwrap_err(),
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
        message("f(it: 1)"),
        "'it' is a reserved word and cannot name an argument"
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
fn optional_types_and_casts() {
    assert_eq!(ast("int?"), "unary_expr ? @0:4\n  name_ref \"int\" @0:3\n");
    // A `?` after a target belongs to the target.
    assert_eq!(
        ast("x::int?"),
        "cast @0:7\n  name_ref \"x\" @0:1\n  unary_expr ? @3:7\n    name_ref \"int\" @3:6\n"
    );
    assert_eq!(
        ast("x::?int"),
        "cast_if @0:7\n  name_ref \"x\" @0:1\n  name_ref \"int\" @4:7\n"
    );
    // A span takes in the parentheses its rule matched.
    assert_eq!(
        ast("(x)::(int)"),
        "cast @0:10\n  name_ref \"x\" @1:2\n  name_ref \"int\" @6:9\n"
    );
    assert_eq!(ast("(x)?").lines().next(), Some("unary_expr ? @0:4"));
}

#[test]
fn casts_and_question_marks_take_everything_before_them() {
    let cases = [
        ("-x?", "unary_expr -", "unary_expr ?"),
        ("x.a?", "unary_expr ?", "dot"),
        ("x.a::int", "cast", "dot"),
        ("x::int.a", "dot", "cast"),
        ("x::int!", "assert_present", "cast"),
        ("x::int[p]", "bracket", "cast"),
        ("x::int::text", "cast", "cast"),
        ("x??y?", "coalesce", "name_ref"),
        ("x::int??y", "coalesce", "cast"),
        ("x? ?", "unary_expr ?", "unary_expr ?"),
    ];
    for (source, root, child) in cases {
        let text = ast(source);
        let mut lines = text.lines();
        assert!(lines.next().unwrap().starts_with(root), "{source}: {text}");
        assert!(
            lines.next().unwrap().trim_start().starts_with(child),
            "{source}: {text}"
        );
    }
    for target in ["list(int)", "{a: int}", "(int?)", "[int]", "true", "1"] {
        let text = ast(&format!("x::{target}"));
        assert!(text.starts_with("cast @"), "{target}: {text}");
    }
    assert_eq!(message("x::-1"), "unexpected token '-' at line 1, column 4");
    assert_eq!(
        message("x::"),
        "unexpected end of input at line 1, column 4"
    );
    assert_eq!(message("x???"), "unexpected token '?' at line 1, column 4");
    assert_eq!(
        message("f(a: 1, b::c)"),
        "unexpected token '::' at line 1, column 10"
    );
}

#[test]
fn a_keyless_field_takes_the_name_through_a_cast() {
    assert_eq!(
        ast("{a::int}").lines().nth(1),
        Some("  named_field \"a\" @1:7")
    );
    assert_eq!(
        ast("{a.{b}::?int}").lines().nth(1),
        Some("  named_field \"a\" @1:12")
    );
    assert_eq!(
        message("{1::int}"),
        "could not infer the name of the field; give it a name, e.g. {n: ...}"
    );
}

#[test]
fn a_value_projection_has_its_own_suffix_span() {
    let Ok(Expression::Dot(dot)) = parse("x.(a).b") else {
        panic!("a dot");
    };
    let Expression::Dot(body) = *dot.body else {
        panic!("a dot");
    };
    let Expression::ValueProjection(projection) = *body.source else {
        panic!("a value projection");
    };
    // The span moves to the outer dot's start; the suffix span stays.
    assert_eq!(projection.span, Span::new(0, 5));
    assert_eq!(projection.suffix_span, Span::new(1, 5));
}

/// The start and end of a node's span, then of its suffix span.
type SpanAndSuffix = ((usize, usize), (usize, usize));

/// The spans of each bracket and projection under `node`.
fn suffix_spans(node: &Expression, found: &mut Vec<SpanAndSuffix>) {
    let pair = |span: Span, suffix: Span| ((span.start, span.end), (suffix.start, suffix.end));
    match node {
        Expression::NameRef(_) | Expression::Literal(_) | Expression::FieldAccess(_) => {}
        Expression::Dot(dot) => {
            suffix_spans(&dot.source, found);
            suffix_spans(&dot.body, found);
        }
        Expression::Bracket(bracket) => {
            found.push(pair(bracket.span, bracket.suffix_span));
            suffix_spans(&bracket.operand, found);
            suffix_spans(&bracket.expr, found);
        }
        Expression::StructProjection(projection) => {
            found.push(pair(projection.span, projection.suffix_span));
            for field in &projection.struct_.fields {
                if let Field::Named(named) = field {
                    suffix_spans(&named.expr, found);
                }
            }
        }
        Expression::ValueProjection(projection) => {
            found.push(pair(projection.span, projection.suffix_span));
            suffix_spans(&projection.expr, found);
        }
        other => panic!("no case uses {other:?}"),
    }
}

/// The expected spans are those `python/nql/planner/parser.py` gives, which
/// the AST's text does not show.
#[test]
fn suffix_spans_of_brackets_and_projections_are_pythons() {
    type Spans = &'static [SpanAndSuffix];
    let cases: [(&str, Spans); 10] = [
        ("xs[a]", &[((0, 5), (2, 5))]),
        ("xs [ x => a ]", &[((0, 13), (3, 13))]),
        ("x.a[b].c", &[((0, 6), (3, 6))]),
        ("x.{a}", &[((0, 5), (1, 5))]),
        ("y.x.{a}.b", &[((0, 7), (3, 7))]),
        ("x.( a )", &[((0, 7), (1, 7))]),
        ("x.(v => v).b", &[((0, 10), (1, 10))]),
        (
            "xs[0].{a}[1].(b)",
            &[
                ((0, 5), (2, 5)),
                ((0, 9), (5, 9)),
                ((0, 12), (9, 12)),
                ((0, 16), (12, 16)),
            ],
        ),
        (
            "(x).{a: ys[1]}.c",
            &[((0, 14), (3, 14)), ((8, 13), (10, 13))],
        ),
        (
            "x.a.{b: c.(d)}[e]",
            &[((0, 14), (3, 14)), ((0, 17), (14, 17)), ((8, 13), (9, 13))],
        ),
    ];

    for (source, expected) in cases {
        let mut found = Vec::new();
        suffix_spans(&parse(source).expect(source), &mut found);
        found.sort();

        assert_eq!(found, expected, "{source}");
    }
}

#[test]
fn depth_limit_for_casts_and_optional_types() {
    check_limit("cast chain", |k| format!("x{}", "::int".repeat(k)), 1);
    check_limit("cast if chain", |k| format!("x{}", "::?int".repeat(k)), 1);
    check_limit(
        "cast nested in a target",
        |k| format!("{}int{}", "x::(".repeat(k), ")".repeat(k)),
        1,
    );
    check_limit("optional chain", |k| format!("x{}", " ?".repeat(k)), 1);
    check_limit(
        "optional chain on a target",
        |k| format!("x::int{}", " ?".repeat(k)),
        1,
    );
}
