from collections.abc import Callable

import pytest

from tests.conftest import ParseErrorChecker

PARSE_ERROR_QUERIES = [
    "",
    "   ",
    "1 2",
    "@",
    "1 < 2 < 3",
    "1 = 2 = 3",
    "1 != 2 != 3",
    "1 <= 2 <= 3",
    "1 < 2 = 3",
    "sum(",
    "sum(x,",
    # A projection requires a leading `.` or `->`: `students.{name}`.
    "students{name}",
    "{x: 1}{x}",
    "students[cohort >= 2024]{name}",
    # There are no method calls, and a shorthand field cannot be a call.
    "students.count(name)",
    "{x: 1}.x(1)",
    "count(students)(1)",
    "{count(1)}",
    "students.{count(name)}",
    # A keyless field needs an expression that implies a name. A
    # field step implies none, wherever it appears.
    "t.{a.b}",
    "t.{a.b.c}",
    "t.{a.b.{x}}",
    "t.{a.{x}.b}",
    "t.{a.b[x]}",
    "t.{a!.b}",
    "t.{a.b!}",
    "t.{(a + 1)}",
    "{(a + 1)}",
    "{1}",
    "t.{a + 1}",
    "t.{-a}",
    "t.{not a}",
    "{{x: 1}}",
    "t.{f(x)}",
    # A value projection and a pipe imply no name.
    "t.{a.(x)}",
    "t.{a[x].(y)}",
    "t.{a->b}",
    "t.{a[x]->y}",
    "t.{a[x]->[y]}",
    # After `->` a step is a field, a struct, a parenthesized expression or a list.
    "x.[a]",
    "xs->",
    "xs->1",
    "xs->-a",
    "xs->a b",
    "t.{a | it}",
    "t.{a | b}",
    "t.{f(x)[y]}",
    # A list literal implies no name, even when it is filtered.
    "{[a]}",
    "t.{[a][true]}",
    # A list literal's elements are expressions, separated by commas.
    "[1,,]",
    "[,]",
    "[1 2]",
    "[1",
    "[x => 1]",
    # There is no `group_by` method; grouping is `group(x, by: {...})`.
    "staff.group_by(title)",
    # Positional arguments come first; a named argument needs a name and a value.
    "f(by: {k}, x)",
    "f(x, by: {k}, y)",
    "f(x:)",
    "f(true: 1)",
    "f(,)",
    # `42.` lexes as a float, so a literal needs parentheses: `(42).{x}`.
    "42.{x}",
    "1.(2)",
    # A pipe needs both sides.
    "1 |",
    "| 1",
    "1 || 2",
    # A value projection holds exactly one expression and is not a call.
    "students.()",
    "students.(name",
    "students.(a)(b)",
    # A comment is not an expression; end of input is reported just past
    # the last token, before any trailing comment.
    "-- only a comment",
    "sum(  -- unfinished",
    "{x: 1}\n-- a comment\n{x}",
    # `!` and `?` are postfix, and `??` needs two sides: the lexer takes
    # the longest match, so `int??` is `int ??`.
    "!five",
    "r5!{f}",
    "five!(1)",
    "?int",
    "five ?? ?? 0",
    "five ? ? 0",
    "int??",
    "int???",
    # A cast's target follows `::` with no space before `?`.
    "x:: ?int",
    "x::",
    "x::::int",
    # A target is an atom: `-1` is not one.
    "x::-1",
]

# --- Literals ----------------------------------------------------------------


@pytest.mark.parametrize(
    "source",
    [
        "42",
        "  42",
        "3.14",
        '"hello"',
        r'"say \"hi\""',
        "true",
        "false",
    ],
)
def test_parse_literals(ast_matches_snapshot: Callable[[str], bool], source: str) -> None:
    assert ast_matches_snapshot(source)


# --- Struct literals ---------------------------------------------------------


@pytest.mark.parametrize(
    "source",
    [
        "{}",
        '{name: "Alice"}',
        "{name}",
        '{name: "Alice", age: 42}',
        '{name: "Alice", age: 42,}',
        "{outer: {inner: 1}}",
        "{x: 1}",
        # `*` parses in any struct; the LQP builder decides where it is allowed.
        "{*}",
        "{a: 1, *}",
        # A field spans its parenthesised value whole.
        "{a: (1)}",
        "{(a)}",
    ],
)
def test_parse_struct_literals(ast_matches_snapshot: Callable[[str], bool], source: str) -> None:
    assert ast_matches_snapshot(source)


@pytest.mark.parametrize(
    "source",
    [
        "[]",
        "[1]",
        "[1, 2, 3]",
        "[1, 2,]",
        "[[1], []]",
        "[{a: 1}, {a: 2}]",
        # A `[` that starts an expression starts a list literal; after an
        # expression, it starts a bracket.
        "[1, 2][it > 1]",
        "[1][true][true]",
        "x[[1]]",
        "x.a[it > 1]",
        "f([1], by: {a})",
        "[1] | count(it)",
        "-[1]",
    ],
)
def test_parse_list_literals(ast_matches_snapshot: Callable[[str], bool], source: str) -> None:
    assert ast_matches_snapshot(source)


# --- Field access ------------------------------------------------------------


@pytest.mark.parametrize(
    "source",
    [
        "{x: 1}.x",
        "{a: {b: 2}}.a.b",
        "{x: 1}.x",
        # `.` associates to the right, and a bracket belongs to the step
        # before it.
        "x.a[p].b",
        "x.a.b[p]",
        "(x.a)[p]",
        "x.(e)[p]",
        "x[p].a",
        "x.{a}.{b}",
        "-x.a.b",
        "x.a[l => l > 1]",
        # `->` applies a step to each element of the whole path before it, and
        # a bracket after it filters the whole path too.
        "xs->a",
        "xs->a->b",
        "(xs->a)->b",
        "xs->(a->b)",
        "xs->a.b",
        "xs->a.b.c",
        "x.a->b",
        "x.a.b->c",
        "xs[p]->a[q]->b",
        "x.a[p]->b[q]",
        "xs->{a}->(b)",
        "xs->[a]",
        "xs->[a, b->c]->d",
        "xs->[x => a]",
        "xs->[]",
        "-xs->a",
        "xs->a + 1",
        "xs -> a",
        "xs\n  ->{a}",
        # `-` and `>` still lex apart, and `--` starts a comment.
        "a - b->c",
        "a->b - 1",
        "a->b>1",
        "a--->b",
        "x::int?->a",
        "xs->a::int",
        "xs::list(int)->a",
        "x::int->a",
    ],
)
def test_parse_field_access(ast_matches_snapshot: Callable[[str], bool], source: str) -> None:
    assert ast_matches_snapshot(source)


# --- Arithmetic expressions --------------------------------------------------


@pytest.mark.parametrize(
    "source",
    [
        "1 + 2",
        "1 + 2 * 3",
        "(1 + 2) * 3",
        "-5",
        "-(1 + 2)",
        "7 % 3",
        "1 + 7 % 3",
        "7 % 3 * 2",
        "2 * 7 % 3",
        "7 % 3 % 2",
        "-7 % 3",
        "7 // 2",
        "1 + 7 // 2",
        "7 // 2 // 2",
        "7 / 2 // 3",
        "-7 // 2",
    ],
)
def test_parse_arithmetic_expression(
    ast_matches_snapshot: Callable[[str], bool], source: str
) -> None:
    assert ast_matches_snapshot(source)


# --- Comments ----------------------------------------------------------------


@pytest.mark.parametrize(
    "source",
    [
        "1 -- one",
        "-- leading\nstudents.{name}",
        '{a: 1, -- first\n b: "x -- y"}',
        # A bare carriage return ends a comment, as it ends a line.
        "1 -- one\r+ 2",
        # The longest token wins: `--` starts a comment, so two minus signs
        # need a space or parentheses.
        "1--1",
        "1 - -1",
        "-(-1)",
    ],
)
def test_parse_comments(ast_matches_snapshot: Callable[[str], bool], source: str) -> None:
    assert ast_matches_snapshot(source)


# --- Comparison / boolean expressions ----------------------------------------


@pytest.mark.parametrize("source", ["1 = 2", "1 != 2", "1 < 2", "1 <= 2", "1 > 2", "1 >= 2"])
def test_parse_comparison_operator(
    ast_matches_snapshot: Callable[[str], bool], source: str
) -> None:
    assert ast_matches_snapshot(source)


@pytest.mark.parametrize(
    "source",
    [
        "true and false",
        "true or false",
        "not true",
        "not (1 = 1)",
        "not a = b",
        "not a and b",
        "not not a",
        "true or false and false",
        "1 < 2 and 3 > 4",
        "1 + 2 < 3 * 4",
    ],
)
def test_parse_boolean_expression(ast_matches_snapshot: Callable[[str], bool], source: str) -> None:
    assert ast_matches_snapshot(source)


# --- Optional values ---------------------------------------------------------


@pytest.mark.parametrize(
    "source",
    [
        # Where `??` falls among the other operators; it groups to the left.
        "a ?? b ?? c",
        "a or b ?? c",
        "a ?? b or c",
        "a ?? b > c",
        "a > b ?? c",
        "not a ?? b",
        "a ?? b + c",
        "1 + mark ?? 2",
        "x ?? y | it + 1",
        "x | v => v ?? 0",
        # `!` binds like a step: tighter than unary operators, and steps
        # follow it.
        "not x!",
        "-x!",
        "zs![p]",
        "x!.(e)",
        "r5!.{f}",
        "r5!.f!",
        "(x)!",
        "f(x)!",
        "xs.(it)!",
        # The lexer takes the longest match: `!=` is not-equal.
        "five!=5",
        "five!!=5",
        "five ! = 5",
        # `?` binds like `!`, and `int? ?? x` needs the space between `?` and
        # `??`.
        "int?",
        "rows.mark?",
        "-int?",
        "f(x)?",
        "x?.a",
        "x?!",
        "int ? ?",
        "int? ?? x",
    ],
)
def test_parse_optional_operators(ast_matches_snapshot: Callable[[str], bool], source: str) -> None:
    assert ast_matches_snapshot(source)


# --- Casts ------------------------------------------------------------------


@pytest.mark.parametrize(
    "source",
    [
        "x::int",
        "x::?int",
        # The target is an atom followed by any number of `?`.
        "x::int?",
        "x::?int?",
        "x::int? ?",
        "x::list(int)",
        "x::list(int?)?",
        "x::(int?)",
        # `::` takes everything before it, like `!`.
        "-x::int",
        "mark::float + 1",
        "-1::text",
        '"1.0"::float::int',
        "x::int!",
        "x!::int",
        # The lexer takes `??` first, so a coalesce follows a cast.
        "x::int?? 0",
        "x::int??0",
        "x::y.z",
        "x.a::int",
        "x.(a)::int",
        # In a field, an argument and a bracket.
        "{a::int}",
        "f(a::int)",
        "f(by: a::int)",
        "x[a::int > 1]",
        "t.{a::int, b::?text}",
        # What follows a target: a step, a bracket; and other targets.
        "x::int[a]",
        "x::{a: int}",
        "x::[int]",
        "x::1",
        "x::it",
        "not x::bool",
    ],
)
def test_parse_casts(ast_matches_snapshot: Callable[[str], bool], source: str) -> None:
    assert ast_matches_snapshot(source)


# --- Filter ------------------------------------------------------------------


@pytest.mark.parametrize(
    "source",
    [
        "students[cohort >= 2024]",
        'students[cohort >= 2024][name = "Ada"]',
        "students[cohort >= 2024].name",
        "students[cohort >= 2024].{name}",
        "courses.lectures[week > 1]",
        "students[true] + 1",
    ],
)
def test_parse_filter(ast_matches_snapshot: Callable[[str], bool], source: str) -> None:
    assert ast_matches_snapshot(source)


# --- Errors ------------------------------------------------------------------


@pytest.mark.parametrize("source", PARSE_ERROR_QUERIES)
def test_parse_error(source: str, parse_error_matches_snapshot: ParseErrorChecker) -> None:
    assert parse_error_matches_snapshot(source)


# --- Field ref / projection --------------------------------------------------


@pytest.mark.parametrize(
    "source",
    [
        "ident",
        "{x: 1}.{x}",
        "{x: 1}.{x, y: x,}",
        "{x: 1}.{y: x + 1}",
        "{x: 1}.{*}",
        "(42).{x}",
        # Whitespace around the dot is insignificant.
        "students .{name}",
        "students. {name}",
        "students\n  .{name}",
    ],
)
def test_parse_field_ref_and_projection(
    ast_matches_snapshot: Callable[[str], bool], source: str
) -> None:
    assert ast_matches_snapshot(source)


# --- Keyless fields -----------------------------------------------------------


# A keyless field takes the name its expression implies.
@pytest.mark.parametrize(
    "source",
    [
        "{a.{x, y}}",
        "{a.{x}.{y}}",
        "{(a).{x}}",
        "{(a.{x})}",
        # A filter keeps the name of what it filters.
        "{a[x]}",
        "{a[x].{y}}",
        "{a.{y}[x]}",
        "t.{a.{b}, c: a}",
        "t.{ a . { b } }",
        "group(t, by: {a.{b}})",
        # `!` keeps the name of what it asserts.
        "{a!}",
        "{a.{x}!}",
        "{a![x]}",
        # So does a projection after `->`.
        "{a->{x}}",
        "{a->{x}->{y}}",
        "{(a)->{x}}",
        "{a[p]->{x}}",
        "{a.{x}->{y}}",
    ],
)
def test_parse_keyless_fields(ast_matches_snapshot: Callable[[str], bool], source: str) -> None:
    assert ast_matches_snapshot(source)


# --- Value projection --------------------------------------------------------


@pytest.mark.parametrize(
    "source",
    [
        "students.(name)",
        "x.(a + 1).b",
        "items.(count * price)",
        "f(x).(y)",
        "(x).(y)",
        "x[p].(e)",
        "x.(y.(z))",
        "-x.(y)",
        "x | y.(z)",
    ],
)
def test_parse_value_projection(ast_matches_snapshot: Callable[[str], bool], source: str) -> None:
    assert ast_matches_snapshot(source)


# --- Binders -----------------------------------------------------------------


@pytest.mark.parametrize(
    "source",
    [
        "courses.(c => count(c.lectures))",
        "results[r => r.grade > 90]",
        "results | rs => count(rs)",
        "x.(it => it)",
        "x.{it => *}",
        # `=>` lexes as one token only where a binder may stand.
        "results[r=>r.grade>=90]",
        "a = b",
        "a >= b",
        # A pipe binder's body ends at the next `|`.
        "x | a => f(a) | b => g(b)",
        "x | a => f(a) | g(it)",
        "x.(c => y) | d => d",
        "{n: x | xs => count(xs)}",
        "x.{c => a, b: c.b}",
        "x.{c => *}",
        "x.{c => }",
        "{g => n: count(g)}",
        "{g => }",
        "{it => a}",
        "group(x, by: {k => a})",
        "group(results, by: {student_name}, into: {g => n: count(g)})",
    ],
)
def test_parse_binder(ast_matches_snapshot: Callable[[str], bool], source: str) -> None:
    assert ast_matches_snapshot(source)


# A binder stands only at the start of `{`, of a `(` or `[` step or of a
# filter's `[`, or after a `|`.
@pytest.mark.parametrize(
    "source",
    [
        "a => 1",
        "x | (a => 1)",
        "{f: x => x}",
        "a.(b => c => 1)",
        "f(x => 1)",
        "x.{a, c => b}",
        "{a, c => b}",
    ],
)
def test_parse_binder_error(source: str, parse_error_matches_snapshot: ParseErrorChecker) -> None:
    assert parse_error_matches_snapshot(source)


# --- Group by ----------------------------------------------------------------


@pytest.mark.parametrize(
    "source",
    [
        "group(staff, by: {title})",
        "group(staff, by: {name, title})",
        "group(staff, by: {*})",
        "group(staff, by: {title, *})",
        "group(staff, by: {title}).{title, value}",
        "group(staff, by: {})",
    ],
)
def test_parse_group_by(ast_matches_snapshot: Callable[[str], bool], source: str) -> None:
    assert ast_matches_snapshot(source)


# --- Call arguments ----------------------------------------------------------


@pytest.mark.parametrize(
    "source",
    [
        # The parser does not check arity or parameter names.
        "f()",
        "f(x, y)",
        "f(x,)",
        "count(x,)",
        "f(a: 1, b: 2)",
        "f(a->b, c->d, by: e->f)",
        "f(xs->(x => a))",
        "f(x, by: {k})",
        "f(x, y, by: {k}, z: 1,)",
        # A named argument spans its parenthesised value whole.
        "f(k: (a + b))",
    ],
)
def test_parse_call_arguments(ast_matches_snapshot: Callable[[str], bool], source: str) -> None:
    assert ast_matches_snapshot(source)


# --- Pipe ------------------------------------------------------------------


@pytest.mark.parametrize(
    "source",
    [
        "a | f(it)",
        # The loosest binary operator, left-associative.
        "a | b | c",
        "a | (b | c)",
        "a or b | c",
        "a | b or c",
        "a.b | f(it) + 1",
        "a + 1 | it",
        "a | it > 1",
        "a | it = 1 and true",
        # Valid wherever an expression is.
        "{x: a | it}",
        "f(a | it)",
        "group(a, by: b | c)",
        "t[a | it]",
        "(a | it).b",
    ],
)
def test_parse_pipe(ast_matches_snapshot: Callable[[str], bool], source: str) -> None:
    assert ast_matches_snapshot(source)


# --- Aggregates --------------------------------------------------------------


@pytest.mark.parametrize(
    "source",
    [
        "count(customers)",
        "sum(customers)",
        "min(customers)",
        "max(customers)",
        "avg(customers)",
        "sum(customers.age)",
        "sum(customers.orders.total)",
        "customers.{c: count(orders)}",
        "customers[count(orders) > 5]",
        "sum(sum(customers.orders.total))",
        "sum(orders.total) / count(orders)",
        "-sum(customers.age)",
        "not count(customers) > 0",
        "count (customers)",
        "count(customers.count)",
        "customers.{count: count(orders)}",
    ],
)
def test_parse_aggregate(ast_matches_snapshot: Callable[[str], bool], source: str) -> None:
    assert ast_matches_snapshot(source)


# --- Function names as ordinary names ----------------------------------------


@pytest.mark.parametrize(
    "source",
    [
        "count",
        "{count}",
        "{count: 1}.count",
        "{sum: 1, x: sum}",
        "t.{count}",
        "t.count[x > 1]",
        "group(t, by: {count})",
        "{x: summary}",
        "{x: (1)}",
        "t.{y: (x)}",
        # The parser does not know which functions exist.
        "foo(1)",
        "{f: 1}.{y: f\n(1)}",
    ],
)
def test_parse_function_name_as_name(
    ast_matches_snapshot: Callable[[str], bool], source: str
) -> None:
    assert ast_matches_snapshot(source)


# --- `it` --------------------------------------------------------------------


# `it` is a reserved word: it cannot name a field, an argument or a function,
# so a field without `name:` cannot take the name `it`.
@pytest.mark.parametrize(
    "source",
    [
        "{it: 1}",
        "{it}",
        "t.{it}",
        "t.{a: 1, it: 2}",
        "it(1)",
        "f(it: 1)",
        "f(x, it: 1)",
        "group(rows, it: {name})",
        "count(xs, it: 1)",
        "group(t, by: {it})",
        "t.{a.it}",
        "t.{it.{x}}",
        "t.{it[x]}",
        "t.{it.(x)}",
        "t.{it.name}",
    ],
)
def test_parse_it_reserved(source: str, parse_error_matches_snapshot: ParseErrorChecker) -> None:
    assert parse_error_matches_snapshot(source)
