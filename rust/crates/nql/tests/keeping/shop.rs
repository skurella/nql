//! Tables of a shop that change at random, as in `following.rs`.

use nql::package::testing::Tables;
use nql::package::{field, primitive, RowChange};
use nql::session::Session;
use nql::types::element::PrimitiveType;
use nql::types::ty::NqlType;
use nql::types::value::Value;

/// A generator that says the same for one seed.
pub struct Rng(pub u64);

impl Rng {
    pub fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }
}

fn int(n: i64) -> Value {
    Value::Int(n)
}

fn text(text: &str) -> Value {
    Value::Text(text.into())
}

fn row_type(fields: &[(&str, &str)]) -> NqlType {
    let fields = fields
        .iter()
        .map(|(name, ty)| field(name, primitive(&PrimitiveType::new(ty))));
    NqlType::structure(fields.collect(), false)
}

fn customer(id: i64, rng: &mut Rng) -> Value {
    Value::Struct(vec![int(id), text(["ann", "bo", "cy"][rng.below(3)])])
}

fn order(id: i64, rng: &mut Rng) -> Value {
    let customer = int(rng.below(6) as i64);
    Value::Struct(vec![int(id), customer, int(rng.below(50) as i64)])
}

/// A tag has no key: equal rows are told apart by number only.
fn tag(rng: &mut Rng) -> Value {
    Value::Struct(vec![text(["x", "y"][rng.below(2)])])
}

pub fn shop() -> (Tables, Session) {
    let db = Tables::new();
    let mut session = Session::new();
    let customers = row_type(&[("id", "int"), ("name", "text")]);
    session.bind(
        "customers",
        db.table("customers", customers, &["id"], vec![]),
    );
    let orders = row_type(&[("id", "int"), ("customer", "int"), ("total", "int")]);
    session.bind("orders", db.table("orders", orders, &["id"], vec![]));
    session.bind(
        "tags",
        db.table("tags", row_type(&[("tag", "text")]), &[], vec![]),
    );
    (db, session)
}

/// One transaction of a few random changes.
pub fn commit(db: &Tables, next: &mut i64, rng: &mut Rng) {
    let mut changes = Vec::new();
    let mut touched = Vec::new();
    for _ in 0..1 + rng.below(3) {
        let table = ["customers", "orders", "tags"][rng.below(3)];
        let rows = db.rows(table);
        let old = (!rows.is_empty()).then(|| rows[rng.below(rows.len())].clone());
        // Each row is touched once, so that the changes hold together.
        let free = old.filter(|row| !touched.contains(&(table, row.clone())));
        *next += 1;
        let fresh = match table {
            "customers" => customer(*next, rng),
            "orders" => order(*next, rng),
            _ => tag(rng),
        };
        let change = match (rng.below(4), free) {
            (0, Some(row)) => {
                touched.push((table, row.clone()));
                RowChange::Delete(row)
            }
            (1, Some(row)) => {
                touched.push((table, row.clone()));
                let mut after = fresh;
                // The key stays.
                if let (Value::Struct(after), Value::Struct(row)) = (&mut after, &row) {
                    if table != "tags" {
                        after[0] = row[0].clone();
                    }
                }
                let before = (table == "tags").then(|| row.clone());
                RowChange::Update {
                    before,
                    after,
                    unchanged: Vec::new(),
                }
            }
            _ => RowChange::Insert(fresh),
        };
        changes.push((table, change));
    }
    db.commit(changes);
}

