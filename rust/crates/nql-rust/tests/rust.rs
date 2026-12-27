use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use nql::package::prelude::*;
use nql::package::testing::{check, follow, read};
use nql::types::decimal::Decimal;
use nql::types::syntax::type_syntax;
use nql_rust::{
    collect, from_value, package, rows, rows_owned, value, Bytes, Nql, VecWriter, INTEGERS,
};

#[derive(Nql, Clone, Copy, Debug, PartialEq)]
enum Status {
    Active,
    #[nql(rename = "gone away")]
    Gone,
}

#[derive(Nql, Clone, Debug, PartialEq)]
struct Customer {
    id: u64,
    name: String,
    r#type: Option<Status>,
    scores: Vec<f32>,
    #[nql(skip)]
    cache: u32,
    attributes: BTreeMap<String, i8>,
    seen: SystemTime,
    photo: Box<Option<Bytes>>,
}

#[derive(Nql, Clone, Debug, PartialEq)]
struct Order {
    number: i64,
    customer: u32,
    total: Decimal,
}

fn customers() -> Vec<Customer> {
    vec![
        Customer {
            id: u64::MAX,
            name: "x".repeat(10_000),
            r#type: Some(Status::Gone),
            scores: vec![0.1, f32::MAX, f32::MIN_POSITIVE],
            cache: 0,
            attributes: BTreeMap::from([("b".into(), i8::MIN), ("a".into(), i8::MAX)]),
            seen: UNIX_EPOCH - Duration::from_millis(1500),
            photo: Box::new(Some(Bytes(vec![0, 255]))),
        },
        Customer {
            id: 0,
            name: String::new(),
            r#type: None,
            scores: vec![],
            cache: 0,
            attributes: BTreeMap::new(),
            seen: UNIX_EPOCH + Duration::from_nanos(1_000_000_001),
            photo: Box::new(None),
        },
    ]
}

fn orders() -> Vec<Order> {
    let order = |number, customer, total: &str| Order {
        number,
        customer,
        total: total.parse().unwrap(),
    };
    vec![order(1, 0, "1.50"), order(2, 7, "0"), order(3, 0, "-2")]
}

#[test]
fn values_round_trip_and_have_their_type() {
    let all = customers();
    for source in [rows(&all).source(), rows_owned(all.clone()).source()] {
        assert_eq!(
            type_syntax(&source.ty),
            "list(struct{id: rust.u64, name: text, type: rust.Status?, scores: list(rust.f32), \
             attributes: list(struct{key: text, value: rust.i8}), seen: timestamp, photo: bytes?})"
        );
        read(&source).unwrap();
        assert_eq!(collect::<Customer>(&source).unwrap(), all);
    }
    let one = value(&all[0]);
    check(&one.ty, &read(&one).unwrap()[0]);
    assert_eq!(collect::<Customer>(&one).unwrap(), all[..1]);
    let map: HashMap<String, u16> = HashMap::from([("k".into(), 9)]);
    assert_eq!(
        from_value::<HashMap<String, u16>>(&<HashMap<String, u16>>::nql_type(), map.to_value())
            .unwrap(),
        map
    );
    assert_eq!(collect::<i32>(&rows(&[1, -1]).source()).unwrap(), [1, -1]);
    // Many batches.
    let many: Vec<u32> = (0..10_000).collect();
    assert_eq!(
        collect::<u32>(&rows_owned(many.clone()).source()).unwrap(),
        many
    );
}

fn refused<T: Nql>(ty: NqlType) -> String {
    nql_rust::check::<T>(&ty)
        .err()
        .expect("refused")
        .to_string()
}

#[test]
fn a_narrowing_is_refused_by_type() {
    #[derive(Nql, Debug)]
    #[allow(dead_code)]
    struct Total {
        total: u64,
    }
    let numeric = primitive(&PrimitiveType::of_package(
        "postgres",
        "numeric",
        Domain::Decimal {
            precision: None,
            scale: None,
        },
        Storage::Decimal { bytes: 16 },
    ));
    let row = |ty: NqlType| NqlType::structure(vec![field("total", ty)], false);
    assert_eq!(
        refused::<Total>(row(numeric.clone())),
        "field 'total': postgres.numeric does not fit u64; write total::(rust.u64)"
    );
    assert_eq!(
        refused::<Total>(row(optional(numeric.clone()))),
        "field 'total': postgres.numeric? does not fit u64; write total!::(rust.u64)"
    );
    assert_eq!(
        refused::<Option<u64>>(optional(numeric.clone())),
        "the result: postgres.numeric? does not fit u64; write it::(rust.u64?)"
    );
    assert_eq!(
        refused::<Total>(row(optional(u64::nql_type()))),
        "field 'total': rust.u64? may be null, and u64 cannot; write total!"
    );
    assert_eq!(
        refused::<i32>(i64::nql_type()),
        "the result: rust.i64 does not fit i32; write it::(rust.i32)"
    );
    assert_eq!(
        refused::<u64>(i8::nql_type()),
        "the result: rust.i8 does not fit u64; write it::(rust.u64)"
    );
    assert_eq!(
        refused::<f64>(i64::nql_type()),
        "the result: rust.i64 does not fit f64; write it::(float)"
    );
    assert_eq!(
        refused::<Status>(String::nql_type()),
        "the result: text does not fit Status; write it::(rust.Status)"
    );
    assert_eq!(
        refused::<Total>(row(list(u64::nql_type()))),
        "field 'total': list(rust.u64) is not u64"
    );
    assert_eq!(
        refused::<Total>(u64::nql_type()),
        "the result: rust.u64 is not Total"
    );
    assert_eq!(
        refused::<Total>(NqlType::structure(vec![], false)),
        "the result: no field 'total'"
    );
    assert_eq!(
        refused::<Vec<Total>>(list(row(String::nql_type()))),
        "field 'total': text does not fit u64; write total::(rust.u64)"
    );
}

#[test]
fn widenings_are_made() {
    let int = primitive(&PrimitiveType::new("int"));
    assert_eq!(from_value::<i64>(&int, Value::Int(-1)).unwrap(), -1);
    assert_eq!(
        from_value::<i64>(&u32::nql_type(), u32::MAX.to_value()).unwrap(),
        i64::from(u32::MAX)
    );
    assert_eq!(
        from_value::<u64>(&u8::nql_type(), 7u8.to_value()).unwrap(),
        7
    );
    assert_eq!(
        from_value::<f64>(&i32::nql_type(), 3.to_value()).unwrap(),
        3.0
    );
    assert_eq!(
        from_value::<Decimal>(&u64::nql_type(), u64::MAX.to_value())
            .unwrap()
            .to_string(),
        u64::MAX.to_string()
    );
    assert_eq!(
        from_value::<Option<i64>>(&int, Value::Int(2)).unwrap(),
        Some(2)
    );
    // A struct by field name, with more fields than are read.
    let row = NqlType::structure(
        vec![
            field("extra", int.clone()),
            field("total", i16::nql_type()),
            field("customer", u8::nql_type()),
            field("number", int.clone()),
        ],
        false,
    );
    let read = from_value::<Order>(
        &row,
        Value::Struct(vec![
            Value::Int(0),
            Value::Int(5),
            Value::Int(6),
            Value::Int(7),
        ]),
    )
    .unwrap();
    assert_eq!(
        read,
        Order {
            number: 7,
            customer: 6,
            total: 5.to_value_decimal()
        }
    );
    // An error value fails only the read that needs it.
    let message = from_value::<i64>(&int, Value::Error("boom".into()))
        .unwrap_err()
        .0;
    assert_eq!(&*message, "the result: boom");
}

trait ToDecimal {
    fn to_value_decimal(&self) -> Decimal;
}

impl ToDecimal for i64 {
    fn to_value_decimal(&self) -> Decimal {
        Decimal::from(*self)
    }
}

impl ToDecimal for i32 {
    fn to_value_decimal(&self) -> Decimal {
        Decimal::from(i64::from(*self))
    }
}

#[test]
fn relations_and_links() {
    let customers = rows(&customers());
    let orders = rows(&orders());
    customers.relate_many("orders", &orders, &[("id", "customer")]);
    orders.relate_one("buyer", &customers, &[("customer", "id")]);
    customers
        .link_many("halves", &["id"], |ids: &[u64]| {
            ids.iter()
                .map(|id| if *id == 0 { vec![] } else { vec![id / 2, 1] })
                .collect()
        })
        .unwrap();
    #[derive(Nql)]
    struct Key {
        customer: u32,
        number: i64,
    }
    orders
        .link_one("label", &["number", "customer"], |keys: &[Key]| {
            keys.iter()
                .map(|k| (k.number > 1).then(|| format!("{}/{}", k.customer, k.number)))
                .collect()
        })
        .unwrap();

    let customer_rows = read(&customers.source()).unwrap();
    let ty = customers.source().ty;
    // The join of u64 ids with u32 ones.
    let found = follow(&ty, &customer_rows, "orders").unwrap();
    assert_eq!((found[0].len(), found[1].len()), (0, 2));
    let found = follow(&ty, &customer_rows, "halves").unwrap();
    assert_eq!((found[0].len(), found[1].len()), (2, 0));

    let order_rows = read(&orders.source()).unwrap();
    let ty = orders.source().ty;
    let found = follow(&ty, &order_rows, "buyer").unwrap();
    assert_eq!(found.iter().map(Vec::len).collect::<Vec<_>>(), [1, 0, 1]);
    let found = follow(&ty, &order_rows, "label").unwrap();
    assert_eq!(
        found,
        [
            vec![],
            vec![Value::Text("7/2".into())],
            vec![Value::Text("0/3".into())]
        ]
    );

    let wrong = customers.link_many("bad", &["name"], |_: &[u64]| Vec::<Vec<u64>>::new());
    assert_eq!(
        &*wrong.unwrap_err().0,
        "link 'bad': the result: text does not fit u64; write it::(rust.u64)"
    );
    customers
        .link_many("short", &["id"], |_: &[u64]| Vec::<Vec<u64>>::new())
        .unwrap();
    let message = follow(&customers.source().ty, &customer_rows, "short")
        .unwrap_err()
        .0;
    assert_eq!(&*message, "link 'short': 0 results for 2 keys");
}

#[test]
fn a_writer_collects_a_result() {
    let mut writer = VecWriter::<Order>::new();
    writer.begin(&list(Order::nql_type())).unwrap();
    writer
        .write(orders().iter().map(Nql::to_value).collect())
        .unwrap();
    assert_eq!(writer.finish().unwrap().rows, 3);
    assert_eq!(writer.into_vec(), orders());
    let mut writer = VecWriter::<u8>::new();
    assert!(writer.begin(&list(i64::nql_type())).is_err());
    writer.begin(&u8::nql_type()).unwrap();
    writer.write(vec![Value::Int(1)]).unwrap();
    assert_eq!(writer.into_vec(), [1]);
}

#[test]
fn the_package_declares_its_types() {
    let package = package().with_enum::<Status>();
    let names: Vec<_> = package
        .types()
        .iter()
        .map(|t| t.qualified_name().to_string())
        .collect();
    assert_eq!(names.len(), INTEGERS.len() + 2);
    assert!(names.contains(&"rust.Status".to_string()));
    assert_eq!(
        package.type_named("u32").unwrap().widest().qualified_name(),
        "rust.u64"
    );
    assert_eq!(
        package.type_named("i64").unwrap().widest().qualified_name(),
        "rust.i64"
    );
    assert!(!package.manifest().reads);
    assert!(package.open(Options::new(), &Context::none()).is_err());
    let _ = SystemTime::nql_type();
}
