//! The lines of a log: a header, then messages. Positions are written only
//! where they moved.

use std::hash::{BuildHasher, Hasher, RandomState};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use nql::package::prelude::*;
use nql::package::Result;
use nql::types::value::Object;
use nql_json::raw::{self, Raw};
use nql_json::write_string;

use crate::{decode, encode};

/// The rows of one part of a large list.
pub(crate) const PART_ROWS: usize = 1000;

pub(crate) enum Line {
    Header {
        stream: String,
        ty: String,
    },
    Message {
        n: u64,
        /// The positions that moved.
        moved: Option<Value>,
        body: Body,
    },
}

pub(crate) enum Body {
    /// The value, or a part of it, more to come.
    Set {
        value: Raw,
        more: bool,
    },
    Change(Raw),
    /// Only the positions moved.
    Progress,
}

impl Line {
    /// Line `number` of the log `name`.
    pub fn parse(text: &[u8], name: &str, number: u64) -> Result<Line> {
        let fail = |what: &str| PackageError::new(format!("{name}:{number}: {what}"));
        let text = std::str::from_utf8(text).map_err(|_| fail("is not UTF-8"))?;
        let Raw::Object(entries) = raw::parse(text, name, number).map_err(PackageError)? else {
            return Err(fail("not a line of a log of changes"));
        };
        let (mut header, mut stream, mut ty, mut n) = (false, None, None, None);
        let (mut moved, mut set, mut change, mut more) = (None, None, None, false);
        for (key, value) in entries {
            match key.as_str() {
                "nql" if value == Raw::Number("1".to_string()) => header = true,
                "nql" => return Err(fail("a log of a version this does not read")),
                "stream" => stream = Some(decode::text(&value)?.to_string()),
                "type" => ty = Some(decode::text(&value)?.to_string()),
                "n" => match value {
                    Raw::Number(digits) => n = digits.parse().ok(),
                    _ => return Err(fail("'n' is not a number")),
                },
                "at" => moved = Some(decode::dynamic(&value)?),
                "set" => set = Some(value),
                "change" => change = Some(value),
                "more" => more = value == Raw::Bool(true),
                _ => return Err(fail(&format!("an unknown key '{key}'"))),
            }
        }
        if header {
            return match (stream, ty) {
                (Some(stream), Some(ty)) => Ok(Line::Header { stream, ty }),
                _ => Err(fail("a header without 'stream' and 'type'")),
            };
        }
        let n = n.ok_or_else(|| fail("a message without 'n'"))?;
        let body = match (set, change) {
            (Some(value), None) => Body::Set { value, more },
            (None, Some(change)) => Body::Change(change),
            (None, None) => Body::Progress,
            _ => return Err(fail("both 'set' and 'change'")),
        };
        Ok(Line::Message { n, moved, body })
    }
}

pub(crate) fn header(stream: &str, ty: &str) -> String {
    let mut out = String::from("{\"nql\":1,\"stream\":");
    write_string(&mut out, stream);
    out.push_str(",\"type\":");
    write_string(&mut out, ty);
    out.push_str("}\n");
    out
}

/// A message line: `body` writes what follows the positions.
pub(crate) fn message(n: u64, moved: Option<&Value>, body: impl FnOnce(&mut String)) -> String {
    let mut out = format!("{{\"n\":{n}");
    if let Some(moved) = moved {
        out.push_str(",\"at\":");
        encode::dynamic(&mut out, moved);
    }
    body(&mut out);
    out.push_str("}\n");
    out
}

/// What names a new stream: unlike any other writer's.
pub(crate) fn stream_id() -> String {
    let mut hasher = RandomState::new().build_hasher();
    let time = SystemTime::now().duration_since(UNIX_EPOCH);
    hasher.write_u128(time.map_or(0, |t| t.as_nanos()));
    hasher.write_u32(std::process::id());
    format!("{:016x}", hasher.finish())
}

pub(crate) fn no_positions() -> Value {
    Value::Object(Arc::new(Object::default()))
}

/// What of `new` is not as in `old`: in an object, key by key, a key that is
/// gone as null. None: nothing moved.
pub(crate) fn moved(old: &Value, new: &Value) -> Option<Value> {
    let (Value::Object(old), Value::Object(new)) = (old, new) else {
        return (old != new).then(|| new.clone());
    };
    let changed = new.iter().filter_map(|(key, value)| {
        let value = match old.get(key) {
            Some(before) => moved(before, value)?,
            None => value.clone(),
        };
        Some((Arc::<str>::from(key), value))
    });
    let gone = old
        .iter()
        .filter(|(key, _)| new.get(key).is_none())
        .map(|(key, _)| (Arc::from(key), Value::Null));
    let entries: Vec<_> = changed.chain(gone).collect();
    (!entries.is_empty()).then(|| Value::Object(Arc::new(Object::from_pairs(entries))))
}

/// `old` with what `moved` says moved.
pub(crate) fn merge(old: &Value, moved: &Value) -> Result<Value> {
    let Value::Object(moved) = moved else {
        return Err(PackageError::new("'at' is not an object"));
    };
    Ok(merge_into(old, moved))
}

fn merge_into(old: &Value, moved: &Object) -> Value {
    let empty = Object::default();
    let old = match old {
        Value::Object(object) => &**object,
        _ => &empty,
    };
    let merged = |key: &str, value: &Value| match value {
        Value::Object(inner) => match old.get(key) {
            Some(before @ Value::Object(_)) => merge_into(before, inner),
            _ => value.clone(),
        },
        other => other.clone(),
    };
    let kept = old.iter().filter_map(|(key, before)| {
        let value = match moved.get(key) {
            Some(Value::Null) => return None,
            Some(value) => merged(key, value),
            None => before.clone(),
        };
        Some((Arc::<str>::from(key), value))
    });
    let added = moved
        .iter()
        .filter(|(key, value)| old.get(key).is_none() && **value != Value::Null)
        .map(|(key, value)| (Arc::from(key), value.clone()));
    Value::Object(Arc::new(Object::from_pairs(kept.chain(added))))
}
