//! Operators, aggregates and casts on the types of packages, derived from
//! what those types hold: whole queries on columns of invented types.

use std::sync::Arc;

use nql::exec::Executor;
use nql::plan::builder::Builder;
use nql::plan::catalog::{Conversion, SchemaCatalog, TypeCatalog};
use nql::plan::format::{format_lqp, TypeFormatter};
use nql::stdlib::function_catalog;
use nql::stdlib::types::type_catalog;
use nql::syntax::parser::parse;
use nql::types::cardinality::Alignment;
use nql::types::decimal::Decimal;
use nql::types::domain::{text_form, Domain, Storage};
use nql::types::element::{FieldDef, Kind, PrimitiveType};
use nql::types::syntax::type_syntax;
use nql::types::time::{parse_date, Timestamp};
use nql::types::ty::NqlType;
use nql::types::value::{format_literal, LiteralForm, Value};

fn pg(name: &str, domain: Domain) -> PrimitiveType {
    PrimitiveType::of_package("pg", name, domain, Storage::Utf8)
}

fn integer(package: &str, name: &str, min: i128, max: i128) -> PrimitiveType {
    PrimitiveType::of_package(
        package,
        name,
        Domain::Integer { min, max },
        Storage::Int { bytes: 8 },
    )
}

struct Types {
    int4: PrimitiveType,
    int8: PrimitiveType,
    numeric: PrimitiveType,
    price: PrimitiveType,
    cost: PrimitiveType,
    u8: PrimitiveType,
    u64: PrimitiveType,
    i64: PrimitiveType,
    float4: PrimitiveType,
    float8: PrimitiveType,
    date: PrimitiveType,
    timestamp: PrimitiveType,
    status: PrimitiveType,
    varchar: PrimitiveType,
    bool: PrimitiveType,
    uuid: PrimitiveType,
}

fn types() -> Types {
    let i64_range = (i128::from(i64::MIN), i128::from(i64::MAX));
    let int8 = integer("pg", "int8", i64_range.0, i64_range.1);
    let numeric = pg("numeric", Domain::decimal());
    let decimal = |precision, scale| {
        pg(
            &format!("numeric({precision},{scale})"),
            Domain::Decimal {
                precision: Some(precision),
                scale: Some(scale),
            },
        )
        .widening_to(&numeric)
    };
    let i64_ = integer("rust", "i64", i64_range.0, i64_range.1);
    let float8 = pg("float8", Domain::Float { bits: 64 });
    Types {
        int4: integer("pg", "int4", i32::MIN.into(), i32::MAX.into()).widening_to(&int8),
        price: decimal(10, 2),
        cost: decimal(8, 4),
        u8: integer("rust", "u8", 0, 255).widening_to(&i64_),
        u64: integer("rust", "u64", 0, u64::MAX.into()),
        float4: PrimitiveType::of_package(
            "arrow",
            "float32",
            Domain::Float { bits: 32 },
            Storage::Float { bytes: 4 },
        )
        .widening_to(&float8),
        date: pg("date", Domain::Date),
        timestamp: pg(
            "timestamp",
            Domain::Timestamp {
                zoned: false,
                digits: 6,
            },
        ),
        status: pg(
            "order_status",
            Domain::OneOf(Arc::from(["new", "paid", "shipped"].map(Arc::from))),
        ),
        varchar: pg("varchar(3)", Domain::Text { max_chars: Some(3) }),
        bool: pg("bool", Domain::Bool),
        uuid: pg("uuid", Domain::Opaque(Arc::from("uuid"))),
        int8,
        numeric,
        i64: i64_,
        float8,
    }
}

fn scalar(ty: &PrimitiveType) -> NqlType {
    NqlType::new(ty.clone(), false)
}

fn optional(ty: &PrimitiveType) -> NqlType {
    NqlType::new(ty.clone(), true)
}

fn dec(text: &str) -> Value {
    Value::Decimal(text.parse::<Decimal>().expect("a decimal"))
}

fn text(text: &str) -> Value {
    Value::Text(text.into())
}

fn day(text: &str) -> Value {
    Value::Date(parse_date(text).expect("a date"))
}

fn moment(text: &str) -> Value {
    Value::Timestamp(Timestamp::parse(text).expect("a timestamp").0)
}

/// One entry per column type, and `orders`, lines of different numbers, one
/// with no tags.
fn catalog() -> SchemaCatalog {
    let t = types();
    let mut catalog = SchemaCatalog::new();
    let mut entry = |name: &str, ty: NqlType, value: Value| catalog.register(name, ty, value);
    entry("quantity", scalar(&t.int4), Value::Int(3));
    entry("big4", scalar(&t.int4), Value::Int(i32::MAX.into()));
    entry("price", scalar(&t.price), dec("12.50"));
    entry("cost", scalar(&t.cost), dec("12.5000"));
    entry("total", scalar(&t.numeric), dec("100.125"));
    entry("small", scalar(&t.u8), Value::Int(200));
    entry("huge", scalar(&t.u64), dec("18446744073709551615"));
    entry("minus", scalar(&t.int8), Value::Int(-1));
    entry("most", scalar(&t.int8), Value::Int(i64::MAX));
    entry("most_rust", scalar(&t.i64), Value::Int(5));
    entry("ratio", scalar(&t.float4), Value::Float(f64::from(0.1f32)));
    entry("factor", scalar(&t.float8), Value::Float(0.1));
    entry("due", scalar(&t.date), day("2024-03-01"));
    entry("seen", scalar(&t.timestamp), moment("2024-03-01 00:00:00"));
    entry("status", scalar(&t.status), text("paid"));
    let size = pg(
        "size",
        Domain::OneOf(Arc::from(["small", "medium", "large"].map(Arc::from))),
    );
    entry("size", scalar(&size), text("medium"));
    let duration = PrimitiveType::of_package(
        "arrow",
        "duration",
        Domain::Opaque(Arc::from("duration")),
        Storage::Utf8,
    );
    entry("wait", scalar(&duration), text("PT9S"));
    entry(
        "waits",
        NqlType::list(Alignment::catalog("waits"), scalar(&duration), false),
        Value::List(vec![text("PT9S"), text("PT10S"), text("PT9S")]),
    );
    // A float32 that declares no wider type.
    let half = PrimitiveType::of_package(
        "arrow",
        "half",
        Domain::Float { bits: 32 },
        Storage::Float { bytes: 4 },
    );
    entry("narrow", scalar(&half), Value::Float(f64::from(0.1f32)));
    entry("code", scalar(&t.varchar), text("ab"));
    entry("flag", scalar(&t.bool), Value::Bool(true));
    entry("id", scalar(&t.uuid), text("a-b"));
    entry("none", optional(&t.price), Value::Null);
    entry("some", optional(&t.int4), Value::Int(5));
    entry(
        "plain",
        NqlType::new(PrimitiveType::new("int"), false),
        Value::Int(2),
    );
    entry(
        "stamp",
        NqlType::new(PrimitiveType::new("timestamp"), false),
        moment("2024-03-01 12:00:00"),
    );

    let line = |name: &str, ty: NqlType| FieldDef::new(name, ty);
    let order = NqlType::structure(
        vec![
            line("qty", scalar(&t.int4)),
            line("price", scalar(&t.price)),
            line("status", scalar(&t.status)),
            line("day", scalar(&t.date)),
            line("ok", scalar(&t.bool)),
            line(
                "tags",
                NqlType::list(Alignment::catalog("orders.tags"), scalar(&t.int4), false),
            ),
        ],
        false,
    );
    let row = |qty: i64, price: &str, status: &str, date: &str, ok: bool, tags: &[i64]| {
        Value::Struct(vec![
            Value::Int(qty),
            dec(price),
            text(status),
            day(date),
            Value::Bool(ok),
            Value::List(tags.iter().map(|n| Value::Int(*n)).collect()),
        ])
    };
    entry(
        "orders",
        NqlType::list(Alignment::catalog("orders"), order, false),
        Value::List(vec![
            row(2, "1.25", "new", "2024-01-05", true, &[1, 2]),
            row(1, "10.00", "paid", "2023-12-31", false, &[]),
            row(5, "0.10", "shipped", "2024-02-01", true, &[7, 3, 5]),
        ]),
    );
    catalog
}

fn shown(value: &Value, ty: &NqlType) -> String {
    match (value, &ty.kind) {
        (Value::List(items), Kind::List(list)) => {
            let items: Vec<String> = items.iter().map(|v| shown(v, &list.item)).collect();
            format!("[{}]", items.join(", "))
        }
        (Value::Struct(values), Kind::Struct(s)) => {
            let fields: Vec<String> = s
                .fields
                .iter()
                .zip(values)
                .map(|(field, v)| format!("{}: {}", field.name, shown(v, &field.ty)))
                .collect();
            format!("{{{}}}", fields.join(", "))
        }
        (Value::Error(message), _) => format!("error: {message}"),
        (Value::Date(_) | Value::Timestamp(_) | Value::Decimal(_), Kind::Primitive(p)) => {
            text_form(value, p.domain())
        }
        (Value::Null, _) => "null".to_string(),
        _ => format_literal(value),
    }
}

/// The standard type catalog, and the package types a cast can name.
struct Named(Vec<PrimitiveType>);

impl Named {
    fn new() -> Named {
        let t = types();
        let mut primitives = type_catalog().primitives().to_vec();
        primitives.extend([t.int4, t.u8, t.u64, t.i64, t.numeric, t.status, t.float4]);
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

    /// Bare names, which a configuration would give.
    fn named(&self, name: &str) -> Option<PrimitiveType> {
        self.0.iter().find(|ty| ty.name() == name).cloned()
    }

    fn literal(&self, form: LiteralForm, value: &Value) -> (NqlType, Value) {
        type_catalog().literal(form, value)
    }

    fn conversion(&self, source: &PrimitiveType, target: &PrimitiveType) -> Option<Conversion> {
        let standard = type_catalog().conversion(source, target);
        standard.or_else(|| Conversion::derived(source, target))
    }
}

/// `TYPE = VALUE`, or the annotation error.
fn run(catalog: &SchemaCatalog, source: &str) -> String {
    let ast = parse(source).unwrap_or_else(|error| panic!("{source}: {error}"));
    let built = match Builder::new(catalog, &function_catalog(), &Named::new()).build(&ast) {
        Ok(built) => built,
        Err(error) => return error.message,
    };
    // Checked: every node's value is one of its type.
    // The plan text shows every literal, the retyped constants included.
    format_lqp(&built.plan, built.root, &mut TypeFormatter::new());
    let ty = built.plan.ty(built.root);
    let executed = Executor::new(catalog)
        .checked()
        .execute(&built.plan, built.root);
    match executed {
        Ok(value) => format!("{} = {}", type_syntax(ty), shown(&value, ty)),
        // The first error value the result holds.
        Err(error) => format!("{} = error: {}", type_syntax(ty), error.0),
    }
}

#[track_caller]
fn check(cases: &[(&str, &str)]) {
    let catalog = catalog();
    let wrong: Vec<String> = cases
        .iter()
        .filter_map(|(source, expected)| {
            let got = run(&catalog, source);
            (got != *expected).then(|| format!("{source}\n  expected {expected}\n  got      {got}"))
        })
        .collect();
    if std::env::var("SHOW").is_ok() {
        for (source, _) in cases {
            println!("SHOW {source}  =>  {}", run(&catalog, source));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

#[test]
fn arithmetic() {
    check(&[
        ("quantity * price", "pg.numeric = 37.50"),
        ("price * quantity", "pg.numeric = 37.50"),
        ("quantity + quantity", "pg.int8 = 6"),
        ("big4 + big4", "pg.int8 = 4294967294"),
        ("most + most", "pg.int8 = error: integer overflow"),
        ("price * price", "pg.numeric = 156.2500"),
        ("price + cost", "pg.numeric = 25.0000"),
        ("price * 0.9", "pg.numeric = 11.2500"),
        ("price * (1 - 0.1)", "pg.numeric = 11.2500"),
        ("price * -0.9", "pg.numeric = -11.2500"),
        ("-0.9 * price", "pg.numeric = -11.2500"),
        ("price * 0.125", "pg.numeric = 1.56250"),
        ("quantity + 1", "pg.int8 = 4"),
        ("quantity + 100000000000", "pg.int8 = 100000000003"),
        ("quantity * 2.0", "float = 6.0"),
        ("quantity * 2.5", "float = 7.5"),
        ("quantity + plain", "int = 5"),
        ("plain + quantity", "int = 5"),
        ("most_rust + minus", "pg.int8 = 4"),
        ("minus + most_rust", "pg.int8 = 4"),
        (
            "huge + minus",
            "rust.u64 and pg.int8 have no common type; cast one of them",
        ),
        ("huge + 1", "rust.u64 = error: integer overflow"),
        ("huge * 2", "rust.u64 = error: integer overflow"),
        ("small + small", "rust.i64 = 400"),
        ("small - 300", "rust.i64 = -100"),
        ("-small", "rust.i64 = -200"),
        ("-price", "pg.numeric = -12.50"),
        ("quantity / 2", "float = 1.5"),
        ("price / 3", "pg.numeric = 4.166666666666666666666666667"),
        (
            "price / quantity",
            "pg.numeric = 4.166666666666666666666666667",
        ),
        ("price / 0", "pg.numeric = error: division by zero"),
        ("quantity // 2", "pg.int8 = 1"),
        ("price % 0.3", "pg.numeric = 0.20"),
        (
            "price + factor",
            "pg.`numeric(10,2)` and pg.float8 have no common type; cast one of them",
        ),
        (
            "price / factor",
            "pg.`numeric(10,2)` and pg.float8 have no common type; cast one of them",
        ),
        ("factor / quantity", "pg.float8 = 0.03333333333333333"),
        ("quantity / factor", "pg.float8 = 30.0"),
        ("price / 0.9", "pg.numeric = 13.88888888888888888888888889"),
        ("ratio + ratio", "pg.float8 = 0.20000000298023224"),
        ("ratio * 0.5", "pg.float8 = 0.05000000074505806"),
        ("factor + quantity", "pg.float8 = 3.1"),
        (
            "status + 1",
            "operator '+' takes no pg.order_status and int",
        ),
        (
            "price + \"1\"",
            "operator '+' takes no pg.`numeric(10,2)` and text",
        ),
        ("price + none", "pg.numeric? = null"),
        ("some + some", "pg.int8? = 10"),
    ]);
}

#[test]
fn comparisons_and_logic() {
    check(&[
        ("price = cost", "bool = true"),
        ("price = 12.5", "bool = true"),
        ("price = 0.125", "bool = false"),
        ("price > 12", "bool = true"),
        ("small > 300", "bool = false"),
        ("small < -1", "bool = false"),
        ("huge = minus", "bool = false"),
        ("huge > most", "bool = true"),
        ("total = factor", "bool = false"),
        ("ratio = 0.1", "bool = true"),
        ("factor = 0.1", "bool = true"),
        ("status = \"paid\"", "bool = true"),
        (
            "status != \"shiped\"",
            "\"shiped\" is not a value of pg.order_status",
        ),
        (
            "\"shiped\" = status",
            "\"shiped\" is not a value of pg.order_status",
        ),
        ("status < \"new\"", "bool = false"),
        ("status = code", "bool = false"),
        ("code = \"abcdef\"", "bool = false"),
        ("code < \"b\"", "bool = true"),
        ("due = \"2024-03-01\"", "bool = true"),
        (
            "due < \"2024-13-01\"",
            "\"2024-13-01\" is not a value of pg.date",
        ),
        (
            "due = seen",
            "pg.date and pg.timestamp have no common type; cast one of them",
        ),
        ("seen <= \"2024-03-01T00:00:00\"", "bool = true"),
        ("stamp > \"2024-03-01\"", "bool = true"),
        (
            "stamp > seen",
            "timestamp and pg.timestamp have no common type; cast one of them",
        ),
        ("id = \"a-b\"", "bool = true"),
        ("id < \"b\"", "values of pg.uuid have no order"),
        ("flag = true", "bool = true"),
        ("flag and quantity > 1", "bool = true"),
        ("not flag", "bool = false"),
        ("flag < true", "bool = false"),
        (
            "price = status",
            "operator '=' takes no pg.`numeric(10,2)` and pg.order_status",
        ),
    ]);
}

#[test]
fn coalesce_and_lists() {
    check(&[
        ("none ?? 0", "pg.`numeric(10,2)` = 0.00"),
        ("none ?? 0.125", "pg.numeric = 0.125"),
        ("none ?? price", "pg.`numeric(10,2)` = 12.50"),
        ("none ?? cost", "pg.numeric = 12.5000"),
        ("some ?? 0", "pg.int4 = 5"),
        ("some ?? price", "pg.numeric = 5"),
        ("some ?? factor", "pg.float8 = 5.0"),
        (
            "none ?? \"x\"",
            "pg.`numeric(10,2)` and text have no common type; cast one of them",
        ),
        ("[1, quantity]", "list(pg.int4) = [1, 3]"),
        ("[quantity, 1.5]", "list(float) = [3.0, 1.5]"),
        ("[quantity, price]", "list(pg.numeric) = [3, 12.50]"),
        ("[price, cost, 0]", "list(pg.numeric) = [12.50, 12.5000, 0]"),
        (
            "[status, \"new\"]",
            "list(pg.order_status) = [\"paid\", \"new\"]",
        ),
        (
            "[status, \"old\"]",
            "\"old\" is not a value of pg.order_status",
        ),
        ("[1, 2.5]", "list(float) = [1.0, 2.5]"),
        (
            "[price, factor]",
            "pg.`numeric(10,2)` and pg.float8 have no common type; cast one of them",
        ),
    ]);
}

#[test]
fn casts() {
    check(&[
        ("total::int", "int = error: cannot cast 100.125 to int"),
        ("price::int", "int = error: cannot cast 12.50 to int"),
        ("\"12\"::int", "int = 12"),
        ("price::text", "text = \"12.50\""),
        ("due::text", "text = \"2024-03-01\""),
        ("status::text", "text = \"paid\""),
        ("small::int", "int = 200"),
        (
            "huge::int",
            "int = error: cannot cast 18446744073709551615 to int",
        ),
        ("minus::text::int", "int = -1"),
        ("\"2024-01-02\"::date", "date = 2024-01-02"),
        ("\"1.10\"::decimal", "decimal = 1.10"),
        ("quantity::float", "float = 3.0"),
        ("1.5::decimal", "decimal = 1.5"),
        ("orders.(price::?int)", "list(int?) = [null, 10, null]"),
        ("orders.(qty::float)", "list(float) = [2.0, 1.0, 5.0]"),
        (
            "total::u64",
            "rust.u64 = error: cannot cast 100.125 to rust.u64",
        ),
        (
            "price::u64",
            "rust.u64 = error: cannot cast 12.50 to rust.u64",
        ),
        ("minus::u64", "rust.u64 = error: cannot cast -1 to rust.u64"),
        ("most_rust::u8", "rust.u8 = 5"),
        ("small::u8", "rust.u8 = 200"),
        (
            "big4::u8",
            "rust.u8 = error: cannot cast 2147483647 to rust.u8",
        ),
        (
            "huge::i64",
            "rust.i64 = error: cannot cast 18446744073709551615 to rust.i64",
        ),
        ("price::numeric", "pg.numeric = 12.50"),
        ("plain::u8", "rust.u8 = 2"),
        ("\"paid\"::order_status", "pg.order_status = \"paid\""),
        (
            "\"shiped\"::order_status",
            "pg.order_status = error: cannot cast \"shiped\" to pg.order_status",
        ),
        (
            "code::order_status",
            "pg.order_status = error: cannot cast \"ab\" to pg.order_status",
        ),
        ("factor::float32", "arrow.float32 = 0.10000000149011612"),
        (
            "total::int4",
            "pg.int4 = error: cannot cast 100.125 to pg.int4",
        ),
        ("orders.(qty::u8)", "list(rust.u8) = [2, 1, 5]"),
        ("orders.(price::?u8)", "list(rust.u8?) = [null, 10, null]"),
        (
            "(quantity * price)::u64",
            "rust.u64 = error: cannot cast 37.50 to rust.u64",
        ),
        ("(price * 4)::u64", "rust.u64 = 50"),
        ("sum(orders.qty)::int4", "pg.int4 = 8"),
        ("minus::?u64", "rust.u64? = null"),
    ]);
}

#[test]
fn aggregates_and_lifts() {
    check(&[
        ("sum(orders.qty)", "pg.int8 = 8"),
        ("sum(orders.price)", "pg.numeric = 11.35"),
        ("avg(orders.price)", "pg.numeric? = 3.783333333333333333333333333"),
        ("avg(orders.qty)", "float? = 2.6666666666666665"),
        ("min(orders.price)", "pg.`numeric(10,2)`? = 0.10"),
        ("max(orders.status)", "pg.order_status? = \"shipped\""),
        ("min(orders.day)", "pg.date? = 2023-12-31"),
        ("max(orders.ok)", "pg.bool? = true"),
        ("any(orders.ok)", "bool = true"),
        ("all(orders.ok)", "bool = false"),
        ("count(orders.status)", "int = 3"),
        ("sum(orders.status)", "aggregate 'sum' takes no pg.order_status"),
        ("orders.(sum(tags))", "list(pg.int8) = [3, 0, 15]"),
        ("orders.(avg(tags))", "list(float?) = [1.5, null, 5.0]"),
        ("orders.(max(tags))", "list(pg.int4?) = [2, null, 7]"),
        ("orders.(qty * price)", "list(pg.numeric) = [2.50, 10.00, 0.50]"),
        ("orders.(price * (1 - 0.1))", "list(pg.numeric) = [1.1250, 9.0000, 0.0900]"),
        ("orders.(tags.(it * 2))", "list(list(pg.int8)) = [[2, 4], [], [14, 6, 10]]"),
        ("orders.(tags[it > 2])", "list(list(pg.int4)) = [[], [], [7, 3, 5]]"),
        ("orders.tags.(it + 1.5)", "list(list(float)) = [[2.5, 3.5], [], [8.5, 4.5, 6.5]]"),
        ("orders[ok].qty", "list(pg.int4) = [2, 5]"),
        ("orders[status = \"paid\"].price", "list(pg.`numeric(10,2)`) = [10.00]"),
        ("orders[day >= \"2024-01-01\"].day", "list(pg.date) = [2024-01-05, 2024-02-01]"),
        (
            "group(orders, by: {status}).{status, total: sum(value.qty)}",
            "list(struct{status: pg.order_status, total: pg.int8}) = \
             [{status: \"new\", total: 2}, {status: \"paid\", total: 1}, {status: \"shipped\", total: 5}]",
        ),
        ("sum(orders[false].price)", "pg.numeric = 0"),
        ("max(orders[false].day)", "pg.date? = null"),
        ("avg(orders[false].price)", "pg.numeric? = null"),
        ("orders.(tags.(it + 1))", "list(list(pg.int8)) = [[2, 3], [], [8, 4, 6]]"),
        ("orders.(tags.(it * (1 + 1)))", "list(list(pg.int8)) = [[2, 4], [], [14, 6, 10]]"),
        ("orders.(tags.([it, 1]))", "list(list(list(pg.int4))) = [[[1, 1], [2, 1]], [], [[7, 1], [3, 1], [5, 1]]]"),
        ("orders.([qty, 2 * 3])", "list(list(pg.int4)) = [[2, 6], [1, 6], [5, 6]]"),
        ("orders.(none ?? 0)", "list(pg.`numeric(10,2)`) = [0.00, 0.00, 0.00]"),
        ("orders.(tags.(some ?? it))", "list(list(pg.int4)) = [[5, 5], [], [5, 5, 5]]"),
        ("orders.(price > 1)", "list(bool) = [true, true, false]"),
    ]);
}

#[test]
fn a_packages_integer_takes_the_narrowest_declared_signature() {
    use nql::plan::functions::{choose_signature, Signature};

    let t = types();
    let of = |name: &str| {
        let ty = PrimitiveType::new(name);
        Signature::new(&[("operand", ty.clone())], ty, ())
    };
    let signatures = [of("float"), of("int")];
    let argument = Kind::Primitive(t.int4);
    let choice = choose_signature(&signatures, &[&argument], &type_catalog());
    assert_eq!(choice.map(|c| c.index), Ok(1));
}

#[test]
fn one_order_of_values() {
    check(&[
        ("size < \"large\"", "bool = true"),
        ("size > \"small\"", "bool = true"),
        ("\"small\" >= size", "bool = false"),
        ("size < code", "bool = false"),
        (
            "sort([size, \"large\", \"small\"])",
            "list(pg.size) = [\"small\", \"medium\", \"large\"]",
        ),
        (
            "sort(desc([size, \"large\", \"small\"]))",
            "list(pg.size) = [\"large\", \"medium\", \"small\"]",
        ),
        ("min([size, \"large\", \"small\"])", "pg.size? = \"small\""),
        ("max([size, \"large\", \"small\"])", "pg.size? = \"large\""),
        ("max([\"nan\"::float, 1.0])", "float? = nan"),
        ("min([\"nan\"::float, 1.0])", "float? = 1.0"),
        ("sort([\"nan\"::float, 1.0])", "list(float) = [1.0, nan]"),
        ("\"nan\"::float > 1.0", "bool = false"),
    ]);
}

#[test]
fn library_functions() {
    check(&[
        ("starts_with(code, \"a\")", "bool = true"),
        ("starts_with(status, \"p\")", "bool = true"),
        ("contains(code, \"abcdef\")", "bool = false"),
        ("upper(status)", "text = \"PAID\""),
        ("length(code)", "int = 2"),
        ("concat(code, \"-\", status)", "text = \"ab-paid\""),
        ("split(code, \"b\")", "list(text) = [\"a\", \"\"]"),
        ("slice(code, small)", "text = \"\""),
        (
            "slice(code, huge)",
            "function 'slice' takes no pg.`varchar(3)` and rust.u64",
        ),
        ("upper(quantity)", "function 'upper' takes no pg.int4"),
        ("abs(price)", "decimal = 12.50"),
        ("abs(quantity)", "pg.int8 = 3"),
        ("floor(huge)", "rust.u64 = 18446744073709551615"),
        ("round(price, 1)", "decimal = 12.5"),
        ("round(quantity, quantity)", "pg.int8 = 3"),
        ("year(due)", "int = 2024"),
        ("add_days(due, quantity)", "pg.date = 2024-03-04"),
        (
            "truncate(seen, \"month\")",
            "pg.timestamp = 2024-03-01T00:00:00",
        ),
        ("seconds_between(due, \"2024-03-02\")", "int = 86400"),
        ("seconds_between(stamp, \"2024-03-02\")", "int = 43200"),
        (
            "seconds_between(due, \"soon\")",
            "\"soon\" is not a value of pg.date",
        ),
        ("orders.(year(day))", "list(int) = [2024, 2023, 2024]"),
    ]);
}

#[test]
fn opaque_values_are_equal_or_not() {
    check(&[
        ("wait = \"PT9S\"", "bool = true"),
        ("wait != \"PT10S\"", "bool = true"),
        ("count(waits)", "int = 3"),
        (
            "distinct(waits)",
            "list(arrow.duration) = [\"PT9S\", \"PT10S\"]",
        ),
        (
            "group(waits.{d: it}, by: {d}).{d, n: count(value)}",
            "list(struct{d: arrow.duration, n: int}) = [{d: \"PT9S\", n: 2}, {d: \"PT10S\", n: 1}]",
        ),
        (
            "waits[it = wait]",
            "list(arrow.duration) = [\"PT9S\", \"PT9S\"]",
        ),
        ("wait < \"PT10S\"", "values of arrow.duration have no order"),
        ("wait >= wait", "values of arrow.duration have no order"),
        ("wait < code", "values of arrow.duration have no order"),
        ("min(waits)", "values of arrow.duration have no order"),
        ("max(waits)", "values of arrow.duration have no order"),
        ("sort(waits)", "values of arrow.duration have no order"),
        (
            "sort(desc(waits))",
            "values of arrow.duration have no order",
        ),
        (
            "sort([1, 2], by: {wait})",
            "values of arrow.duration have no order",
        ),
        ("sum(waits)", "aggregate 'sum' takes no arrow.duration"),
    ]);
}

#[test]
fn a_float32_is_computed_in_float() {
    check(&[
        ("narrow + narrow", "float = 0.20000000298023224"),
        ("narrow * 3", "float = 0.30000000447034836"),
        ("-narrow", "float = -0.10000000149011612"),
        ("narrow / narrow", "float = 1.0"),
        ("narrow + quantity", "float = 3.100000001490116"),
        (
            "sum([narrow, narrow, narrow])",
            "float = 0.30000000447034836",
        ),
        ("avg([narrow, narrow])", "float? = 0.10000000149011612"),
        ("max([narrow, narrow])", "arrow.half? = 0.10000000149011612"),
        ("narrow = 0.1", "bool = true"),
    ]);
}
