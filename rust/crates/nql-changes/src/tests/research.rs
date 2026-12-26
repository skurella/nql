//! The five changes of the research notes, as written: the format by example.

use nql::change::{diff, Change, Held, Key, Rows};
use nql::package::prelude::*;

use super::object;
use crate::{encode, types};

fn text(value: &str) -> Value {
    Value::Text(value.into())
}

fn named(name: &str) -> nql::package::Result<NqlType> {
    Ok(primitive(&PrimitiveType::new(name)))
}

fn line(ty: &NqlType, n: u64, at: Value, change: &Change) -> String {
    crate::message::message(n, Some(&at), None, |out| {
        out.push_str(",\"change\":");
        encode::change(out, ty, change);
    })
}

fn keyed(ids: &[Value], values: Vec<Held>) -> Held {
    let rows = ids.iter().zip(values).map(|(id, value)| {
        let id = Key::of_value(id);
        (id.clone(), id, value)
    });
    Held::List(Rows::from_keyed(rows))
}

#[test]
fn the_five_changes() {
    let ty = types::read(
        "list(struct(id: int, customer: text, total: float, note: text?, \
         lines: list(struct(sku: text, qty: int, price: float)), meta: dynamic))",
        &named,
    )
    .unwrap();
    let item = ty.kind.as_list().unwrap().item.clone();
    let line_ty = item.kind.as_struct().unwrap().fields[4].ty.clone();
    let line_item = line_ty.kind.as_list().unwrap().item.clone();

    let meta = |src: Option<&str>, campaign: &str, flags: &[&str]| {
        let utm = object(&[("campaign", text(campaign)), ("medium", text("mail"))]);
        let flags = Value::List(flags.iter().map(|f| text(f)).collect());
        let mut pairs = vec![("utm", utm), ("flags", flags)];
        if let Some(src) = src {
            pairs.insert(0, ("src", text(src)));
        }
        Held::Value(object(&pairs))
    };
    let order = |total: f64, qty: i64, meta: Held| {
        let lines = [("a1", 2, 10.0), ("b7", qty, 12.5)].map(|(sku, qty, price)| {
            let row = vec![text(sku), Value::Int(qty), Value::Float(price)];
            Held::new(Value::Struct(row), &line_item)
        });
        let lines = keyed(&[text("a1"), text("b7")], lines.into());
        let fields = [
            Held::Value(Value::Int(7)),
            Held::Value(text("ann")),
            Held::Value(Value::Float(total)),
            Held::Value(text("leave at the door")),
            lines,
            meta,
        ];
        Held::Struct(fields.into_iter().collect())
    };
    let orders = |orders: Vec<Held>| keyed(&[Value::Int(7)][..orders.len()], orders);

    let before = orders(vec![order(32.5, 1, meta(Some("web"), "xmas", &["gift"]))]);
    let deep = orders(vec![order(32.5, 3, meta(Some("web"), "xmas", &["gift"]))]);
    let moved = orders(vec![order(41.0, 3, meta(Some("web"), "xmas", &["gift"]))]);
    let dynamic = orders(vec![order(41.0, 3, meta(None, "ny", &["gift", "rush"]))]);
    let gone = orders(Vec::new());

    // 1: three clicks appended.
    let clicks = types::read(
        "list(struct(id: int, customer: text, total: float))",
        &named,
    );
    let clicks = clicks.unwrap();
    let click = clicks.kind.as_list().unwrap().item.clone();
    let inserts = (1235..1238).map(|id| {
        let row = vec![
            Value::Int(id),
            text("ann"),
            Value::Float((id - 1225) as f64),
        ];
        let entry = nql::change::Entry::Insert {
            place: None,
            value: Held::new(Value::Struct(row), &click),
        };
        (Key::of_value(&Value::Int(id)), entry)
    });
    let append = nql::change::ListChange::build(inserts.collect()).unwrap();

    let at = |name: &str, value: Value| object(&[(name, value)]);
    let lsn = |lsn: &str| at("orders", text(lsn));
    let lines = [
        line(
            &clicks,
            41,
            at("clicks", object(&[("0", Value::Int(1238))])),
            &append,
        ),
        line(&ty, 42, lsn("0/16E9A18"), &diff(&before, &deep).unwrap()),
        line(&ty, 43, lsn("0/16E9A40"), &diff(&deep, &moved).unwrap()),
        line(&ty, 44, lsn("0/16E9A68"), &diff(&moved, &gone).unwrap()),
        line(&ty, 45, lsn("0/16E9A90"), &diff(&moved, &dynamic).unwrap()),
    ];
    let expected = [
        r#"{"n":41,"at":{"clicks":{"0":1238}},"change":{"append":[1235,[{"id":1235,"customer":"ann","total":10.0},{"id":1236,"customer":"ann","total":11.0},{"id":1237,"customer":"ann","total":12.0}]]}}"#,
        r#"{"n":42,"at":{"orders":"0/16E9A18"},"change":{"each":[[7,{"in":{"lines":{"each":[["b7",{"in":{"qty":{"set":3}}}]]}}}]]}}"#,
        r#"{"n":43,"at":{"orders":"0/16E9A40"},"change":{"each":[[7,{"in":{"total":{"set":41.0}}}]]}}"#,
        r#"{"n":44,"at":{"orders":"0/16E9A68"},"change":{"each":[[7,{"del":true}]]}}"#,
        r#"{"n":45,"at":{"orders":"0/16E9A90"},"change":{"each":[[7,{"in":{"meta":{"in":{"flags":{"set":["gift","rush"]},"src":{"del":true},"utm":{"in":{"campaign":{"set":"ny"}}}}}}}]]}}"#,
    ];
    for (line, expected) in lines.iter().zip(expected) {
        assert_eq!(line.trim_end(), expected);
    }
    let sizes: Vec<usize> = lines.iter().map(|l| l.len()).collect();
    println!("bytes of the five changes: {sizes:?}");

    // Case 2 on 1,000 orders, in one message.
    let many = |qty: i64| {
        let ids: Vec<Value> = (0..1000).map(Value::Int).collect();
        let rows = ids
            .iter()
            .map(|_| order(32.5, qty, meta(Some("web"), "xmas", &["gift"])));
        keyed(&ids, rows.collect())
    };
    let thousand = line(
        &ty,
        46,
        lsn("0/16E9AB8"),
        &diff(&many(1), &many(3)).unwrap(),
    );
    let packed = zstd::encode_all(thousand.as_bytes(), 0).unwrap();
    println!(
        "1,000 × case 2: {} bytes, zstd {}",
        thousand.len(),
        packed.len()
    );
}
