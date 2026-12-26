//! Where a view's state is kept: a flat keyed list, in any place that can
//! keep one and be read back.
//!
//! The list is `list(struct(node: text, key: bytes, value: bytes))`, keyed by
//! `node` and `key`.

use std::collections::HashSet;
use std::sync::Arc;

use super::{field, list, primitive, record, PackageError, Positions, Replica, Result, Shape};
use crate::change::{Change, Entry, Held, Key, ListChange, Rows};
use crate::maintain;
use crate::types::element::PrimitiveType;
use crate::types::value::{Object, Value};

/// The state of one view.
pub trait StateStore: Send {
    /// Every entry there is: its node, key and value.
    fn load(&mut self) -> Result<Vec<(String, Vec<u8>, Vec<u8>)>>;

    /// Writes the entries that differ, after [`load`](StateStore::load): all of
    /// them or none. Fails where another writer has moved the state on since.
    fn commit(&mut self, changes: Vec<maintain::Entry>) -> Result<()>;
}

/// The shape a [`Replica`] that holds a state is given.
pub fn state_shape() -> Shape {
    let text = |name: &str, ty: &str| field(name, primitive(&PrimitiveType::new(ty)));
    let fields = vec![
        text("node", "text"),
        text("key", "bytes"),
        text("value", "bytes"),
    ];
    Shape {
        ty: list(record("entry", fields).ty()),
        key: Some(vec!["node".to_string(), "key".to_string()]),
        grows: false,
    }
}

fn id(node: &str, key: &[u8]) -> Key {
    Key::of(&[&Value::Text(node.into()), &Value::Bytes(key.into())])
}

fn row(node: &str, key: &[u8], value: Vec<u8>) -> Held {
    let fields = [
        Value::Text(node.into()),
        Value::Bytes(key.into()),
        Value::Bytes(value.into()),
    ];
    Held::Struct(fields.into_iter().map(Held::Value).collect())
}

type Read = dyn FnMut() -> Result<Vec<Value>> + Send;

/// A state in a place that a [`Replica`] writes, read back by `read`, which
/// gives the rows with the fields in the order of [`state_shape`].
pub struct Replicated {
    replica: Box<dyn Replica>,
    read: Box<Read>,
    /// The ids of the entries that are there.
    known: HashSet<Key>,
    /// The commits made, which the replica is given as its position.
    commits: i64,
    /// Whether the replica holds a value that changes apply to.
    whole: bool,
}

impl Replicated {
    pub fn new(
        replica: Box<dyn Replica>,
        read: impl FnMut() -> Result<Vec<Value>> + Send + 'static,
    ) -> Replicated {
        Replicated {
            replica,
            read: Box::new(read),
            known: HashSet::new(),
            commits: 0,
            whole: false,
        }
    }
}

fn not_a_state() -> PackageError {
    PackageError::new("what is there is no state of a view")
}

impl StateStore for Replicated {
    fn load(&mut self) -> Result<Vec<(String, Vec<u8>, Vec<u8>)>> {
        self.known.clear();
        let at = self.replica.begin(&state_shape())?;
        self.whole = at.is_some();
        let Some(at) = at else {
            return Ok(Vec::new());
        };
        let commits = match &at {
            Value::Object(at) => at.get("commits"),
            _ => None,
        };
        let Some(&Value::Int(commits)) = commits else {
            return Err(not_a_state());
        };
        self.commits = commits;

        let mut entries = Vec::new();
        for row in (self.read)()? {
            let Value::Struct(fields) = row else {
                return Err(not_a_state());
            };
            let [Value::Text(node), Value::Bytes(key), Value::Bytes(value)] = fields.as_slice()
            else {
                return Err(not_a_state());
            };
            self.known.insert(id(node, key));
            entries.push((node.to_string(), key.to_vec(), value.to_vec()));
        }
        Ok(entries)
    }

    fn commit(&mut self, changes: Vec<maintain::Entry>) -> Result<()> {
        if changes.is_empty() {
            return Ok(());
        }
        let mut entries = Vec::with_capacity(changes.len());
        let mut known = Vec::with_capacity(changes.len());
        for change in changes {
            let at = id(&change.node, &change.key);
            let there = self.known.contains(&at);
            let entry = match change.value {
                Some(value) if there => Entry::Update {
                    place: None,
                    change: Some(Change::Struct(vec![(
                        2,
                        Change::Set(Held::Value(Value::Bytes(value.into()))),
                    )])),
                },
                Some(value) => Entry::Insert {
                    place: None,
                    value: row(&change.node, &change.key, value),
                },
                None if there => Entry::Remove,
                None => continue,
            };
            known.push((at.clone(), !matches!(entry, Entry::Remove)));
            entries.push((at, entry));
        }

        let commits = self.commits + 1;
        let at: Positions = Value::Object(Arc::new(Object::from_pairs([(
            "commits",
            Value::Int(commits),
        )])));
        if self.whole {
            let change = ListChange::build(entries);
            self.replica.apply(change.as_ref(), &at)?;
        } else {
            let rows = entries.into_iter().filter_map(|(id, entry)| match entry {
                Entry::Insert { value, .. } => Some((id.clone(), id, value)),
                _ => None,
            });
            self.replica
                .reset(&Held::List(Rows::from_keyed(rows)), &at)?;
        }
        (self.commits, self.whole) = (commits, true);
        for (at, there) in known {
            match there {
                true => self.known.insert(at),
                false => self.known.remove(&at),
            };
        }
        Ok(())
    }
}
