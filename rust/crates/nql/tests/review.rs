//! Bugs a review of the language found, each with its siblings.

#[allow(dead_code)]
mod common;

use common::catalog;

use nql::exec::describe_result_checked;
use std::panic::AssertUnwindSafe;

use nql::plan::builder::Builder;
use nql::plan::catalog::{Conversion, SchemaCatalog, TypeCatalog};
use nql::plan::format::{format_lqp, TypeFormatter};
use nql::stdlib::function_catalog;
use nql::stdlib::types::type_catalog;
use nql::syntax::parser::parse;
use nql::types::decimal::Decimal;
use nql::types::domain::{Domain, Storage};
use nql::types::element::PrimitiveType;
use nql::types::time::{parse_date, Timestamp};
use nql::types::ty::NqlType;
use nql::types::value::{LiteralForm, Value};

/// The result of `query` on the library's catalog with the named `queries`, on
/// one line, or the message of its error.
fn run(mut catalog: SchemaCatalog, queries: &[(&str, &str)], query: &str) -> String {
    for (name, text) in queries {
        catalog.register_query(name, parse(text).expect("a named query parses"));
    }
    let ast = match parse(query) {
        Ok(ast) => ast,
        Err(error) => return format!("parse error: {}", error.message),
    };
    let built = match Builder::new(&catalog, &function_catalog(), &Named::new()).build(&ast) {
        Ok(built) => built,
        Err(error) => return format!("annotation error: {}", error.message),
    };
    format_lqp(&built.plan, built.root, &mut TypeFormatter::new());
    let (kind, text) = describe_result_checked(&built.plan, built.root, &catalog);
    if kind != "result" {
        return format!("{kind}: {text}");
    }
    text.lines().map(str::trim_start).collect()
}

#[track_caller]
fn check(queries: &[(&str, &str)], cases: &[(&str, &str)]) {
    compare(&|query| run(catalog(), queries, query), cases);
}

/// `check` on the catalog with `add`'s names too.
#[track_caller]
fn check_with(add: fn(&mut SchemaCatalog), cases: &[(&str, &str)]) {
    let with = |query: &str| {
        let mut catalog = catalog();
        add(&mut catalog);
        run(catalog, &[], query)
    };
    compare(&with, cases);
}

/// Values of types that a package declares.
fn unsigned(catalog: &mut SchemaCatalog) {
    let package = |name: &str, domain| {
        PrimitiveType::of_package("arrow", name, domain, Storage::UInt { bytes: 8 })
    };
    let uint64 = package(
        "uint64",
        Domain::Integer {
            min: 0,
            max: u64::MAX.into(),
        },
    );
    let ty = || NqlType::new(uint64.clone(), false);
    let huge = Value::Decimal(Decimal::from_i128(u64::MAX.into()));
    catalog.register("huge", ty(), huge);
    catalog.register("two", ty(), Value::Decimal(Decimal::from_i128(2)));
    let single = NqlType::new(package("float32", Domain::Float { bits: 32 }), false);
    catalog.register("single_precision", single, Value::Float(f64::from(0.1f32)));
    let pg = |name: &str, domain| PrimitiveType::of_package("pg", name, domain, Storage::Utf8);
    let date = pg("date", Domain::Date);
    let day = Value::Date(parse_date("2026-03-05").expect("a date"));
    catalog.register("day", NqlType::new(date, false), day);
    let zoneless = Domain::Timestamp {
        zoned: false,
        digits: 6,
    };
    let (moment, _) = Timestamp::parse("2026-03-05T00:00:00").expect("a timestamp");
    let naive = NqlType::new(pg("timestamp", zoneless), false);
    catalog.register("naive", naive, Value::Timestamp(moment));
    catalog.register(
        "id",
        NqlType::new(code_type(), false),
        Value::Text("abc".into()),
    );
}

/// An opaque type of the letters `abc`, written in either case.
fn code_type() -> PrimitiveType {
    let opaque = Domain::Opaque("code".into());
    PrimitiveType::of_package("pg", "code", opaque, Storage::Utf8).with_canonical(|text| {
        let lower = text.to_ascii_lowercase();
        (lower == "abc").then_some(lower)
    })
}

/// The standard type catalog, and `code`, which a cast can name.
struct Named(Vec<PrimitiveType>);

impl Named {
    fn new() -> Named {
        let mut primitives = type_catalog().primitives().to_vec();
        primitives.push(code_type());
        Named(primitives)
    }
}

impl TypeCatalog for Named {
    fn primitives(&self) -> &[PrimitiveType] {
        &self.0
    }

    fn conversions(&self) -> &[Conversion] {
        &[]
    }

    fn is_namespace(&self, name: &str) -> bool {
        name == "pg"
    }

    fn named(&self, name: &str) -> Option<PrimitiveType> {
        let language = [PrimitiveType::bool(), PrimitiveType::new("dynamic")];
        let mut all = language.iter().chain(&self.0);
        all.find(|p| p.qualified_name() == name).cloned()
    }

    fn literal(&self, form: LiteralForm, value: &Value) -> (NqlType, Value) {
        type_catalog().literal(form, value)
    }

    fn conversion(&self, source: &PrimitiveType, target: &PrimitiveType) -> Option<Conversion> {
        let standard = type_catalog().conversion(source, target);
        standard.or_else(|| Conversion::derived(source, target))
    }
}

#[track_caller]
fn compare(run: &dyn Fn(&str) -> String, cases: &[(&str, &str)]) {
    let wrong: Vec<String> = cases
        .iter()
        .filter_map(|(query, expected)| {
            let got = std::panic::catch_unwind(AssertUnwindSafe(|| run(query)))
                .unwrap_or_else(|_| "panic".to_string());
            (got != *expected).then(|| format!("{query}\n  expected {expected}\n  got      {got}"))
        })
        .collect();
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

const QUERIES: [(&str, &str); 5] = [
    ("big", "xs[it > 1]"),
    ("second", "xs[1]"),
    ("one", "1"),
    ("odd", "[10, 20, 30][it > 10]"),
    ("deep", "big[second - 1]"),
];

#[test]
fn a_named_query_first_used_in_brackets() {
    check(
        &QUERIES,
        &[
            ("xs[count(big) - 2]", "3"),
            ("xs[count(big) - 2] + count(big)", "5"),
            ("xs[one]", "1"),
            ("xs[count(xs[one:count(big)])]", "1"),
            ("xs[it > count(big)]", "[3]"),
            ("xs[it = (second ?? 0)]", "[1,1]"),
            ("xs[(deep ?? 0):]", "[1]"),
        ],
    );
}

#[test]
fn a_bracket_in_a_named_query_is_decided_for_itself() {
    check(
        &QUERIES,
        &[
            ("[second, count(odd)]", "[1,2]"),
            ("[1, 2, 3][0] + count(odd)", "3"),
            ("[count(odd), second]", "[2,1]"),
            ("xs[1] + count(big)", "3"),
            ("deep ?? 0", "3"),
        ],
    );
}

#[test]
fn an_index_may_read_the_list_it_indexes() {
    check(
        &[],
        &[
            ("xs[count(xs) - 1]", "1"),
            ("xs[xs[1]]", "1"),
            ("xs[max(xs.(it - 1))]", "2"),
            ("grid.(x => x[count(x) - 1])", "[1,null,2]"),
            ("customers.(orders[count(orders) - 1].id)", "[3,null,4]"),
            ("xs[it = count(xs)]", "[]"),
            ("xs[it > 0]", "[3,1,2,1]"),
            ("customers[top > 1].name", r#"["Ada"]"#),
        ],
    );
}

#[test]
fn decimal_results_round_where_they_have_no_room() {
    check(
        &[],
        &[
            // A quotient keeps 28 digits, which leaves a larger number no
            // room beside it: the result rounds, half to even.
            (
                "\"100000000000\"::decimal + \"1\"::decimal / 3",
                "100000000000.333333333333333333333333333",
            ),
            (
                "\"100000000000\"::decimal - \"2\"::decimal / 3",
                "99999999999.333333333333333333333333333",
            ),
            (
                "(\"1\"::decimal / 3) * \"3000000000000\"::decimal",
                "999999999999.99999999999999990000000000",
            ),
            (
                "sum([\"100000000000\"::decimal, \"1\"::decimal / 3])",
                "100000000000.333333333333333333333333333",
            ),
            (
                "avg([\"100000000000000\"::decimal, \"1\"::decimal / 3])",
                "50000000000000.16666666666667",
            ),
            (
                "\"170141183460469231731687303715884105727\"::decimal + \"1\"::decimal",
                "execution error: out of range for decimal",
            ),
        ],
    );
}

#[test]
fn a_decimal_literal_keeps_its_digits() {
    check(
        &[],
        &[
            (
                "\"0\"::decimal + 12345678901234567.89",
                "12345678901234567.89",
            ),
            (
                "12345678901234567.89 - \"0\"::decimal",
                "12345678901234567.89",
            ),
            (
                "\"0\"::decimal + -12345678901234567.89",
                "-12345678901234567.89",
            ),
            ("12345678901234567.89::decimal", "12345678901234567.89"),
            (
                "[\"0\"::decimal, 0.1234567890123456789]",
                "[0,0.1234567890123456789]",
            ),
            (
                "\"12345678901234567.89\"::decimal = 12345678901234567.89",
                "true",
            ),
            (
                "\"12345678901234567.89\"::decimal = 12345678901234567.88",
                "false",
            ),
        ],
    );
}

#[test]
fn a_literal_with_a_point_is_never_an_integer() {
    check(
        &[],
        &[
            ("xs[0] * 1.0 ?? 0", "3.0"),
            ("xs.(it * 1.0)", "[3.0,1.0,2.0,1.0]"),
        ],
    );
}

#[test]
fn an_index_or_slice_bound_of_any_integer_type() {
    // `uint64` is not one of the standard catalog's types: a source has it.
    check_with(
        unsigned,
        &[
            ("xs[two]", "2"),
            ("xs[huge]", "null"),
            ("xs[two:]", "[2,1]"),
            ("xs[:huge]", "[3,1,2,1]"),
            ("xs[huge:]", "[]"),
        ],
    );
}

#[test]
fn a_function_of_an_integer_stays_in_its_type() {
    check_with(
        unsigned,
        &[
            ("round(huge, -1)", "execution error: integer overflow"),
            ("round(two, -1)", "0"),
            ("abs(two)", "2"),
            ("floor(huge)", "18446744073709551615"),
        ],
    );
}

#[test]
fn shared_subexpressions_of_a_constant_are_read_once() {
    let mut query = String::from("{a0: 1");
    for i in 1..60 {
        query.push_str(&format!(", a{i}: a{} + a{}", i - 1, i - 1));
    }
    query.push_str("}.a0 ?? 0");
    let shared = query.replace("}.a0 ?? 0", ", out: \"1\"::decimal + a59}.out");
    check(&[], &[(&shared, "576460752303423489")]);
}

#[test]
fn a_step_that_takes_part_of_one_dynamic_value() {
    check(
        &[],
        &[
            ("{a: [1, 2, 3]}::dynamic.a[0]", "1"),
            ("({a: [1, 2, 3]}::dynamic).a[-1]", "3"),
            ("({a: [1, 2, 3]}::dynamic).a[5]", "null"),
            ("({a: [1, 2, 3]}::dynamic).a[1:]", "[2,3]"),
            ("({a: 1}::dynamic).a[0]", "null"),
            ("({a: 1}::dynamic).a[0:]", "null"),
            ("({a: \"x\"}::dynamic).b[0]", "null"),
            ("([1, 2]::list(int)::dynamic)[1]", "2"),
            ("({a: [[1, 2], [3]]}::dynamic).a[1][0]", "3"),
            ("({a: [1, 2, 3]}::dynamic).a[it::int > 1]", "[2,3]"),
        ],
    );
}

#[test]
fn a_typed_value_keeps_what_its_type_says_as_dynamic() {
    check(
        &[],
        &[
            ("created::dynamic", r#""2026-03-05T10:20:30Z""#),
            ("{t: created}::dynamic.t", r#""2026-03-05T10:20:30Z""#),
            ("created::dynamic::timestamp", r#""2026-03-05T10:20:30Z""#),
        ],
    );
    check_with(
        unsigned,
        &[
            ("single_precision::dynamic", "0.1"),
            ("kind(two::dynamic)", r#""int""#),
        ],
    );
}

#[test]
fn equal_dynamic_values_group_as_one() {
    let mixed = "[1::dynamic, 1.0::dynamic, \"1\"::dynamic, 2.5::dynamic]";
    check(
        &[],
        &[
            (&format!("distinct({mixed})"), r#"[1,"1",2.5]"#),
            (&format!("count(union({mixed}, [1.0::dynamic]))"), "3"),
            (
                "count(distinct([{a: 1}::dynamic, {a: 1, b: (xs[9])}::dynamic]))",
                "1",
            ),
            (&format!("count(group({mixed}.{{d: it}}, by: {{d}}))"), "3"),
            (
                &format!("count(recurse({mixed}, x => x, max_depth: 1))"),
                "3",
            ),
            ("kind(1.0::dynamic)", r#""int""#),
            ("kind(1.5::dynamic)", r#""float""#),
            ("1.0::dynamic::int", "1"),
        ],
    );
}

#[test]
fn one_common_type_rule_everywhere() {
    check(
        &[],
        &[
            // Numbers, as operators take them.
            ("[1, 2.5]", "[1.0,2.5]"),
            ("union([1, 2], [2.0, 2.5])", "[1.0,2.0,2.5]"),
            ("union_all(xs, [0.5])", "[3.0,1.0,2.0,1.0,0.5]"),
            ("[marks[0] ?? 0.5, marks[1] ?? 0.5]", "[0.5,8.0]"),
            // Structs field by field, lists item by item.
            (
                "[{a: 1, b: [1]}, {a: 2.5, b: [0.5]}]",
                r#"[{"a": 1.0,"b": [1.0]},{"a": 2.5,"b": [0.5]}]"#,
            ),
            (
                "union([{a: {n: 1}}], [{a: {n: 1.0}}])",
                r#"[{"a": {"n": 1.0}}]"#,
            ),
            ("[[1], [2.5]]", "[[1.0],[2.5]]"),
            (
                "people[0].{name: parents[9]}.name ?? 1",
                "annotation error: '??' fallback must have the type of the optional value on \
                 its left",
            ),
            (
                "[{a: 1}, {b: 1}]",
                "annotation error: the list literal's elements have different types",
            ),
            ("recurse(1, x => x * 0.5, max_depth: 2)", "[1.0,0.5,0.25]"),
            (
                "recurse({a: 1}, x => {a: x.a * 0.5}, max_depth: 1)",
                r#"[{"a": 1.0},{"a": 0.5}]"#,
            ),
        ],
    );
}

#[test]
fn recurse_gathers_a_path() {
    check(
        &[],
        &[
            (
                "recurse({id: 1, path: [1]}, x => {id: x.id + 1, path: union_all(x.path, [x.id + 1])}, \
                 max_depth: 2)",
                r#"[{"id": 1,"path": [1]},{"id": 2,"path": [1,2]},{"id": 3,"path": [1,2,3]}]"#,
            ),
            (
                "recurse({id: 1, seen: xs}, x => {id: x.id + 1, seen: x.seen[1:]}, max_depth: 1).id",
                "[1,2]",
            ),
        ],
    );
}

#[test]
fn bools_are_ordered_in_comparisons_too() {
    check(
        &[],
        &[
            ("false < true", "true"),
            ("true <= false", "false"),
            ("max([false, true, false])", "true"),
            ("min(xs.(it > 1))", "false"),
            ("sort([true, false])", "[false,true]"),
        ],
    );
}

#[test]
fn comparing_times_needs_what_converting_them_needs() {
    check_with(
        unsigned,
        &[
            (
                "naive = created",
                "annotation error: pg.timestamp and timestamp have no common type; cast one \
                 of them",
            ),
            (
                "day < created",
                "annotation error: pg.date and timestamp have no common type; cast one of them",
            ),
            (
                "day = naive",
                "annotation error: pg.date and pg.timestamp have no common type; cast one of \
                 them",
            ),
            ("naive = \"2026-03-05T00:00:00\"", "true"),
            ("day = \"2026-03-05\"", "true"),
            ("day::timestamp < created", "true"),
            // A literal beside a 32-bit float rounds to it.
            ("single_precision = 0.1", "true"),
            ("single_precision < 0.1", "false"),
            (
                "[single_precision, 0.2]",
                "[0.10000000149011612,0.20000000298023224]",
            ),
        ],
    );
}

#[test]
fn an_opaque_type_checks_its_texts_and_gives_them_one_form() {
    check_with(
        unsigned,
        &[
            ("id = \"ABC\"", "true"),
            ("id = \"abc\"", "true"),
            ("\"AbC\"::(pg.code)", r#""abc""#),
            (
                "\"garbage\"::(pg.code)",
                "execution error: cannot cast \"garbage\" to pg.code",
            ),
            (
                "id = \"garbage\"",
                "annotation error: \"garbage\" is not a value of pg.code",
            ),
            ("{t: \"ABC\"}::dynamic.t::(pg.code)", r#""abc""#),
        ],
    );
}

#[test]
fn a_filter_skips_the_rows_whose_condition_is_null() {
    check(
        &[],
        &[
            ("marks[it > 2]", "[8]"),
            ("marks[not (it > 2)]", "[2]"),
            ("customers.orders[total > 15].id", "[[1],[],[4]]"),
            ("customers.(orders[total > 15].id)", "[[1],[],[4]]"),
            // One condition per row of the context.
            ("marks.(x => xs[x > 2])", "[null,[3,1,2,1],[],null]"),
            ("xs[marks[0] > 1]", "[]"),
            // A dynamic value still needs a cast, which may be optional.
            (
                "[{f: true}::dynamic, {f: 1}::dynamic, {g: 1}::dynamic][f::?bool].f",
                "[true]",
            ),
            (
                "[{f: true}::dynamic][f]",
                "annotation error: filter predicate is a dynamic value; cast it, e.g. f::bool",
            ),
        ],
    );
}

#[test]
fn an_aggregate_skips_null_elements() {
    check(
        &[],
        &[
            ("sum(marks)", "10"),
            ("avg(marks)", "5.0"),
            ("min(marks)", "2"),
            ("max(marks)", "8"),
            ("count(marks)", "4"),
            ("sum(marks[not has_value(it)])", "0"),
            ("avg(marks[not has_value(it)])", "null"),
            ("max(marks[not has_value(it)])", "null"),
            ("any(marks.(x => x > 5))", "true"),
            ("all(marks.(x => x > 1))", "true"),
            ("customers.(sum(orders.total))", "[40,0,20]"),
            ("customers.(avg(orders.total))", "[20.0,null,20.0]"),
            ("customers.(any(orders.(total > 15)))", "[true,false,true]"),
            ("customers.(all(orders.(total > 15)))", "[false,true,true]"),
        ],
    );
}

#[test]
fn a_cast_targets_names_are_types_whatever_fields_are_called() {
    check(
        &[],
        &[
            ("{date: \"1\", int: 2}.(date::int)", "1"),
            ("{int: 1}.(2.0::int)", "2"),
            ("{text: 1, list: 2}.(text::text)", r#""1""#),
            ("{int: \"x\"}.([1]::list(int))", "[1]"),
            (
                "[{timestamp: \"2026-01-01T00:00:00Z\"}].(timestamp::timestamp)",
                r#"["2026-01-01T00:00:00Z"]"#,
            ),
            ("{int: 1}.({a: 2}::dynamic::struct(a: int)).a", "2"),
            ("{pg: 1}.(\"abc\"::(pg.code))", r#""abc""#),
            // Elsewhere the field hides the type.
            ("{int: 1}.int", "1"),
        ],
    );
}

#[test]
fn a_message_says_what_a_field_written_before_is() {
    check(
        &[],
        &[
            (
                "customers.{orders: count(orders), last: max(orders.total)}",
                "annotation error: 'orders' is int here, the field written before it; it has \
                 no field 'total'",
            ),
            (
                "xs[[true]]",
                "annotation error: a filter's condition is one bool per element, but this is a \
                 list of them",
            ),
        ],
    );
}

#[test]
fn a_cast_is_suggested_only_where_the_call_says_which() {
    check(
        &[],
        &[
            (
                "group([{level: 1}::dynamic], by: {level})",
                "annotation error: function 'group' takes no dynamic value; cast it, e.g. \
                 x::list(struct(level: text))",
            ),
            (
                "union_all([\"a\"], [1::dynamic])",
                "annotation error: function 'union_all' takes no dynamic value; cast it, e.g. \
                 x::list(text)",
            ),
            (
                "max([1::dynamic])",
                "annotation error: function 'max' takes no dynamic value; cast it, e.g. \
                 x::list(…)",
            ),
            (
                "1::dynamic = 1::dynamic",
                "annotation error: operator '=' takes no dynamic value",
            ),
        ],
    );
}
