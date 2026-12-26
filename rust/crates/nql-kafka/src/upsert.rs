//! The rows an upsert topic holds: which record each is, and what a change
//! writes.

use std::collections::{HashMap, HashSet};

use nql::change::{apply, Change, Entry, Held, Key as Id};
use nql::package::prelude::*;
use nql::package::Result;
use nql_json::{to_json, Style};

use crate::decode::Format;
use crate::progress::contents;
use crate::replica::{dynamic, Mode, TopicReplica};

impl TopicReplica {
    /// Takes `key` for the row `id`; an error where another row has it.
    fn take(taken: &mut HashMap<Vec<u8>, Id>, key: &[u8], id: &Id) -> Result<()> {
        match taken.insert(key.to_vec(), id.clone()) {
            Some(other) if other != *id => Err(PackageError::new(format!(
                "two rows have the record key {}",
                String::from_utf8_lossy(key)
            ))),
            _ => Ok(()),
        }
    }

    /// The rows of `value` by record key, and the value noted as held.
    pub(crate) fn index(&mut self, value: &Held) -> Result<Vec<(Vec<u8>, Value)>> {
        let open = self.open();
        let rows: Vec<(Vec<u8>, Id, Value)> = match value {
            Held::List(rows) if open.list => rows
                .iter()
                .map(|(id, _, row)| {
                    let row = row.to_value();
                    (Self::key_of(open, &id, &row), id, row)
                })
                .collect(),
            // A value that is no list is one record, under the replica's name.
            one => {
                let key = to_json(
                    &dynamic(),
                    &Value::Text(self.name.as_str().into()),
                    Style::Compact,
                );
                vec![(key.into_bytes(), Id::empty(), one.to_value())]
            }
        };
        let mut taken = HashMap::new();
        for (key, id, _) in &rows {
            Self::take(&mut taken, key, id)?;
        }
        let Mode::Upsert(upsert) = &mut self.open().mode else {
            unreachable!("only an upsert topic is indexed");
        };
        upsert.value = Some(value.clone());
        upsert.taken = taken;
        Ok(rows.into_iter().map(|(key, _, row)| (key, row)).collect())
    }

    /// Makes an upsert topic hold `value`: the records that differ, and a
    /// tombstone for each key that is gone.
    pub(crate) fn replace(&mut self, value: &Held) -> Result<()> {
        let mut old = contents(&self.cluster, &self.topic)?;
        for (key, row) in self.index(value)? {
            let held = old.remove(&key);
            let json = to_json(&self.open().row, &row, Style::Compact);
            let same = held.is_some_and(|held| match self.format {
                Format::Debezium => {
                    let after = format!("\"after\":{json},\"op\":");
                    String::from_utf8_lossy(&held).contains(&after)
                }
                _ => held == json.as_bytes(),
            });
            if !same {
                self.record(Some(&key), None, Some(&row), true)?;
            }
        }
        let topic = self.topic.clone();
        for key in old.into_keys() {
            self.open().sender.send(&topic, None, Some(&key), None)?;
            self.records += 1;
        }
        Ok(())
    }

    /// Writes the records of a change of the held rows.
    pub(crate) fn upsert(&mut self, change: &Change) -> Result<()> {
        let open = self.open();
        let Mode::Upsert(upsert) = &mut open.mode else {
            unreachable!("asked in this mode");
        };
        let old = upsert
            .value
            .take()
            .ok_or_else(|| PackageError::new("kafka: a change before the value"))?;
        let new = apply(&old, change).map_err(|e| PackageError::new(e.to_string()))?;
        let entries = match change {
            Change::List(list) if open.list => list.entries(),
            // The whole value was set, or is not a list.
            _ => return self.replace(&new),
        };
        let (Held::List(before), Held::List(after)) = (&old, &new) else {
            unreachable!("a list change of a list");
        };

        let mut gone = Vec::new();
        let mut put = Vec::new();
        for (id, entry) in entries {
            let was = before.get(id).map(|row| {
                let row = row.to_value();
                (Self::key_of(self.open(), id, &row), row)
            });
            let is = match entry {
                Entry::Remove => None,
                // Moved only: a topic has no order.
                Entry::Update { change: None, .. } => continue,
                _ => after.get(id).map(|row| {
                    let row = row.to_value();
                    (Self::key_of(self.open(), id, &row), row)
                }),
            };
            if let Some((old_key, row)) = &was {
                if is.as_ref().is_none_or(|(key, _)| key != old_key) {
                    gone.push((old_key.clone(), row.clone()));
                }
            }
            if let Some((key, row)) = is {
                let was = was.filter(|(old_key, _)| *old_key == key);
                put.push((id.clone(), key, was.map(|(_, row)| row), row));
            }
        }

        let Mode::Upsert(upsert) = &mut self.open().mode else {
            unreachable!("as above");
        };
        for (key, _) in &gone {
            upsert.taken.remove(key);
        }
        for (id, key, _, _) in &put {
            Self::take(&mut upsert.taken, key, id)?;
        }
        upsert.value = Some(new);
        // A key that another row takes over is not removed.
        let kept: HashSet<&[u8]> = put.iter().map(|(_, key, _, _)| key.as_slice()).collect();
        for (key, row) in &gone {
            if !kept.contains(key.as_slice()) {
                self.record(Some(key), Some(row), None, false)?;
            }
        }
        for (_, key, was, row) in &put {
            self.record(Some(key), was.as_ref(), Some(row), false)?;
        }
        Ok(())
    }
}
