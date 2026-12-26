//! Running a `Match`: the target's rows are indexed by their keys, once per
//! row of the paired axes, and each donor row looks its own up.

use std::collections::HashMap;
use std::sync::Arc;

use super::{apply_per_row, read::missing};
use crate::package::LinkDef;
use crate::plan::keys;
use crate::plan::node::{MatchRows, NodeId, Plan};
use crate::types::ty::element_kind;
use crate::types::value::{Value, ValueKey};

/// One key of one row.
enum Part {
    /// A value that rows can be matched by.
    Is(ValueKey),
    /// A null or NaN, which equals nothing.
    Nothing,
    Error(Arc<str>),
}

/// `value` as a key, compared as a float where `float`: as a link and `=`
/// match (`plan::keys`).
fn part(value: &Value, float: bool) -> Part {
    match value {
        Value::Error(message) => Part::Error(message.clone()),
        value => keys::matched(value, float).map_or(Part::Nothing, Part::Is),
    }
}

/// The target's rows of one row of the paired axes, by their keys.
struct Index {
    /// The rows whose every key is a value, in their order.
    rows: HashMap<Vec<ValueKey>, Vec<usize>>,
    /// The keys of each row.
    keys: Vec<Vec<Part>>,
    /// The rows with an error value in a key, in their order.
    errors: Vec<usize>,
}

impl Index {
    /// The rows of `keys`, one list of `length` per key column.
    fn new(length: usize, keys: &[&Value], floats: &[bool]) -> Index {
        let columns: Vec<&[Value]> = keys
            .iter()
            .map(|column| match column {
                Value::List(items) => items.as_slice(),
                other => panic!("the keys of a match's target are {other:?}"),
            })
            .collect();
        let mut index = Index {
            rows: HashMap::new(),
            keys: Vec::with_capacity(length),
            errors: Vec::new(),
        };
        for row in 0..length {
            let parts: Vec<Part> = columns
                .iter()
                .zip(floats)
                .map(|(column, &float)| part(&column[row], float))
                .collect();
            let values = parts.iter().map(|part| match part {
                Part::Is(key) => Some(key.clone()),
                Part::Nothing | Part::Error(_) => None,
            });
            if let Some(key) = values.collect::<Option<Vec<_>>>() {
                index.rows.entry(key).or_default().push(row);
            } else if parts.iter().any(|part| matches!(part, Part::Error(_))) {
                index.errors.push(row);
            }
            index.keys.push(parts);
        }
        index
    }

    /// The rows the donor keys `wanted` equal, as a filter keeps them: a pair
    /// of rows is kept where every key is equal, dropped where one differs,
    /// and otherwise, holding an error value, is the list's error.
    fn filtered(&self, wanted: &[Part]) -> Result<&[usize], Arc<str>> {
        let values = wanted.iter().map(|part| match part {
            Part::Is(key) => Some(key.clone()),
            Part::Nothing | Part::Error(_) => None,
        });
        let key = values.collect::<Option<Vec<_>>>();
        // A donor key that is an error value may meet any target row, a clean
        // one only those with an error value.
        let suspects: Box<dyn Iterator<Item = usize>> = match &key {
            Some(_) => Box::new(self.errors.iter().copied()),
            None => Box::new(0..self.keys.len()),
        };
        for row in suspects {
            if let Some(message) = pair_error(&self.keys[row], wanted) {
                return Err(message);
            }
        }
        Ok(key
            .and_then(|key| self.rows.get(&key))
            .map_or(&[], Vec::as_slice))
    }
}

/// The error value the equality of one pair of rows is, if it is one.
fn pair_error(target: &[Part], donor: &[Part]) -> Option<Arc<str>> {
    let mut error = None;
    for (target, donor) in target.iter().zip(donor) {
        match (target, donor) {
            (Part::Error(message), _) | (_, Part::Error(message)) => {
                error.get_or_insert_with(|| message.clone());
            }
            (Part::Is(a), Part::Is(b)) if a == b => {}
            _ => return None,
        }
    }
    error
}

/// The value of a `Match` of `target` and `donor`, with `on` the values of
/// each pair of keys.
pub(super) fn eval(
    (target, donor): (&Value, &Value),
    (zip_depth, depth): (usize, usize),
    on: &[(&Value, &Value)],
    floats: &[bool],
    rows: &MatchRows,
) -> Value {
    let mut paired = vec![target, donor];
    paired.extend(on.iter().map(|&(target_key, _)| target_key));
    paired.extend(on.iter().map(|&(_, donor_key)| donor_key));

    apply_per_row(zip_depth, &paired, false, &mut |row| {
        let (target, donor) = (row[0], row[1]);
        let (target_keys, donor_keys) = row[2..].split_at(on.len());
        let index = match target {
            Value::List(items) => Some(Index::new(items.len(), target_keys, floats)),
            _ => None,
        };
        let mut donor_rows = vec![donor];
        donor_rows.extend_from_slice(donor_keys);
        apply_per_row(depth - zip_depth, &donor_rows, false, &mut |row| {
            // A link reads each donor struct, and only where it is one.
            let link = match rows {
                MatchRows::All => None,
                MatchRows::Linked(link) | MatchRows::First(link) => Some(link),
            };
            if link.is_some() && matches!(row[0], Value::Null | Value::Error(_)) {
                return row[0].clone();
            }
            // A target list that is null or an error value stays so.
            let (Some(index), Value::List(items)) = (&index, target) else {
                return target.clone();
            };
            let wanted: Vec<Part> = row[1..]
                .iter()
                .zip(floats)
                .map(|(value, &float)| part(value, float))
                .collect();
            match rows {
                MatchRows::All => match index.filtered(&wanted) {
                    Ok(found) => taken(items, found),
                    Err(message) => Value::Error(message),
                },
                MatchRows::Linked(_) => match linked(index, &wanted) {
                    Ok(found) => taken(items, found),
                    Err(message) => Value::Error(message),
                },
                MatchRows::First(link) => match linked(index, &wanted) {
                    Ok(found) => first(link, items, found, &row[1..]),
                    Err(message) => Value::Error(message),
                },
            }
        })
    })
}

/// For each pair of keys, whether the two are compared as floats.
pub(super) fn as_floats(plan: &Plan, on: &[(NodeId, NodeId)]) -> Vec<bool> {
    let primitive = |node: NodeId| {
        let element = element_kind(plan.ty(node)).as_primitive();
        element.expect("a match's key is a scalar")
    };
    on.iter()
        .map(|&(target, donor)| keys::as_floats(primitive(target), primitive(donor)))
        .collect()
}

fn taken(items: &[Value], found: &[usize]) -> Value {
    Value::List(found.iter().map(|&row| items[row].clone()).collect())
}

/// The rows a link reads for the key `wanted`: its first error value is the
/// donor row's, and a null has none.
fn linked<'i>(index: &'i Index, wanted: &[Part]) -> Result<&'i [usize], Arc<str>> {
    let mut key = Vec::with_capacity(wanted.len());
    let mut present = true;
    for part in wanted {
        match part {
            Part::Is(value) => key.push(value.clone()),
            Part::Nothing => present = false,
            Part::Error(message) => return Err(message.clone()),
        }
    }
    let found = present.then(|| index.rows.get(&key)).flatten();
    Ok(found.map_or(&[], Vec::as_slice))
}

/// What a link to one row gives of the rows `found`.
fn first(link: &LinkDef, items: &[Value], found: &[usize], key: &[&Value]) -> Value {
    if let Some(&row) = found.first() {
        return items[row].clone();
    }
    // A null in the key has no row to miss.
    if key.iter().any(|value| matches!(value, Value::Null)) || link.ty.optional {
        return Value::Null;
    }
    let key: Vec<Value> = key.iter().map(|&value| value.clone()).collect();
    Value::Error(Arc::from(missing(link, &key)))
}
