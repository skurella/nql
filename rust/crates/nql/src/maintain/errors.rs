//! The error values the result holds, kept up to date from its changes, so
//! that a step knows whether its result is one without reading all of it.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::change::{Change, Entry, Held, Key};
use crate::exec::first_error;
use crate::types::value::Value;

/// Each error's message by its path: fields, ids and dynamic keys.
#[derive(Default)]
pub(super) struct Errors(BTreeMap<Vec<Key>, Arc<str>>);

impl Errors {
    /// One of the errors, if there is any.
    pub fn first(&self) -> Option<&Arc<str>> {
        self.0.values().next()
    }

    /// The path of the one [`first`](Errors::first) gives.
    pub fn first_path(&self) -> Option<&[Key]> {
        self.0.keys().next().map(Vec::as_slice)
    }

    /// The errors as a value, to be saved; None: there is none.
    pub fn to_value(&self) -> Option<Value> {
        let errors = self.0.iter().map(|(path, message)| {
            let path = path.iter().map(|k| Value::Bytes(k.as_bytes().into()));
            Value::Struct(vec![
                Value::List(path.collect()),
                Value::Text(message.clone()),
            ])
        });
        (!self.0.is_empty()).then(|| Value::List(errors.collect()))
    }

    /// Takes in what `to_value` wrote; None for another value.
    pub fn load(&mut self, value: &Value) -> Option<()> {
        let Value::List(errors) = value else {
            return None;
        };
        for error in errors {
            let Value::Struct(fields) = error else {
                return None;
            };
            let [Value::List(path), Value::Text(message)] = fields.as_slice() else {
                return None;
            };
            let path = path.iter().map(|key| match key {
                Value::Bytes(bytes) => Some(Key::stored(bytes)),
                _ => None,
            });
            self.0.insert(path.collect::<Option<_>>()?, message.clone());
        }
        Some(())
    }

    pub fn apply(&mut self, change: &Change) {
        self.change(&mut Vec::new(), change);
    }

    fn drop_under(&mut self, path: &[Key]) {
        let under: Vec<Vec<Key>> = self
            .0
            .range(path.to_vec()..)
            .map(|(found, _)| found)
            .take_while(|found| found.starts_with(path))
            .cloned()
            .collect();
        for found in under {
            self.0.remove(&found);
        }
    }

    fn change(&mut self, path: &mut Vec<Key>, change: &Change) {
        match change {
            Change::Set(value) => {
                self.drop_under(path);
                self.scan(path, value);
            }
            Change::Struct(fields) => {
                for (field, change) in fields {
                    path.push(Key::index(*field as usize));
                    self.change(path, change);
                    path.pop();
                }
            }
            Change::Object(entries) => {
                for (key, change) in entries {
                    path.push(Key::of_value(&Value::Text(key.clone())));
                    match change {
                        Some(change) => self.change(path, change),
                        None => self.drop_under(path),
                    }
                    path.pop();
                }
            }
            Change::List(list) => {
                for (id, entry) in list.entries() {
                    path.push(id.clone());
                    match entry {
                        Entry::Insert { value, .. } => self.scan(path, value),
                        Entry::Update {
                            change: Some(change),
                            ..
                        } => self.change(path, change),
                        Entry::Update { change: None, .. } => {}
                        Entry::Remove => self.drop_under(path),
                    }
                    path.pop();
                }
            }
        }
    }

    fn scan(&mut self, path: &mut Vec<Key>, value: &Held) {
        match value {
            Held::Value(Value::Object(object)) => {
                for (key, value) in object.iter() {
                    path.push(Key::of_value(&Value::Text(key.into())));
                    self.scan(path, &Held::Value(value.clone()));
                    path.pop();
                }
            }
            Held::Value(value) => {
                if let Some(message) = first_error(value) {
                    self.0.insert(path.clone(), message.clone());
                }
            }
            Held::Struct(fields) => {
                for (field, value) in fields.iter().enumerate() {
                    path.push(Key::index(field));
                    self.scan(path, value);
                    path.pop();
                }
            }
            Held::List(rows) => {
                for (id, _, value) in rows.iter() {
                    path.push(id);
                    self.scan(path, value);
                    path.pop();
                }
            }
        }
    }
}
