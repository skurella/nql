//! Reading what `encode` writes.

use std::sync::Arc;

use nql::change::{Change, Entry, Held, Key, ListChange, Rows};
use nql::package::prelude::*;
use nql::package::Result;
use nql::types::decimal::Decimal;
use nql::types::element::Kind;
use nql::types::time::{parse_date, Timestamp};
use nql::types::value::Object;
use nql_json::raw::Raw;

use crate::encode::after;
use crate::types;

/// `raw` as it was written, cut short.
fn shown(raw: &Raw) -> String {
    let mut out = String::new();
    write_raw(&mut out, raw);
    match out.chars().count() > 60 {
        true => out.chars().take(59).collect::<String>() + "…",
        false => out,
    }
}

fn write_raw(out: &mut String, raw: &Raw) {
    match raw {
        Raw::Null => out.push_str("null"),
        Raw::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Raw::Number(digits) => out.push_str(digits),
        Raw::String(text) => nql_json::write_string(out, text),
        Raw::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                out.push_str(if i == 0 { "" } else { "," });
                write_raw(out, item);
            }
            out.push(']');
        }
        Raw::Object(entries) => {
            out.push('{');
            for (i, (key, value)) in entries.iter().enumerate() {
                out.push_str(if i == 0 { "" } else { "," });
                nql_json::write_string(out, key);
                out.push(':');
                write_raw(out, value);
            }
            out.push('}');
        }
    }
}

fn wrong<T>(what: &str, found: &Raw) -> Result<T> {
    let found = shown(found);
    Err(PackageError::new(format!("expected {what}, found {found}")))
}

pub(crate) fn text(raw: &Raw) -> Result<&str> {
    match raw {
        Raw::String(text) => Ok(text),
        other => wrong("a string", other),
    }
}

pub(crate) fn items(raw: &Raw) -> Result<&[Raw]> {
    match raw {
        Raw::Array(items) => Ok(items),
        other => wrong("an array", other),
    }
}

pub(crate) fn entries(raw: &Raw) -> Result<&[(String, Raw)]> {
    match raw {
        Raw::Object(entries) => Ok(entries),
        other => wrong("an object", other),
    }
}

/// The tag an object is, and what it holds.
fn tag_of(raw: &Raw) -> Option<(&str, &Raw)> {
    let Raw::Object(entries) = raw else {
        return None;
    };
    let [(key, value)] = entries.as_slice() else {
        return None;
    };
    let name = key.strip_prefix('$')?;
    (!name.starts_with('$')).then_some((name, value))
}

fn data_key(key: &str) -> &str {
    match key.starts_with("$$") {
        true => &key[1..],
        false => key,
    }
}

fn number(digits: &str) -> Result<Value> {
    let exact = !digits.bytes().any(|b| matches!(b, b'.' | b'e' | b'E'));
    if exact {
        if let Ok(n) = digits.parse::<i64>() {
            return Ok(Value::Int(n));
        }
        if let Ok(d) = digits.parse::<Decimal>() {
            return Ok(Value::Decimal(d));
        }
    }
    float(digits).map(Value::Float)
}

fn float(text: &str) -> Result<f64> {
    text.parse()
        .map_err(|_| PackageError::new(format!("{text:?} is not a float")))
}

fn integer<T: std::str::FromStr>(raw: &Raw) -> Result<T> {
    match raw {
        Raw::Number(digits) => digits
            .parse()
            .map_err(|_| PackageError::new(format!("{digits} is out of range"))),
        other => wrong("a number", other),
    }
}

fn bytes(raw: &Raw) -> Result<Arc<[u8]>> {
    let text = text(raw)?;
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut count) = (0u32, 0);
    for byte in text.bytes().filter(|b| *b != b'=') {
        let six = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return Err(PackageError::new(format!("{text:?} is not base64"))),
        };
        bits = bits << 6 | u32::from(six);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    Ok(out.into())
}

fn date(raw: &Raw) -> Result<i32> {
    match raw {
        Raw::Number(_) => integer(raw),
        other => parse_date(text(other)?).map_or_else(|| wrong("a date", other), Ok),
    }
}

fn timestamp(raw: &Raw) -> Result<Timestamp> {
    match raw {
        Raw::Array(parts) if parts.len() == 2 => Ok(Timestamp {
            secs: integer(&parts[0])?,
            nanos: integer(&parts[1])?,
        }),
        other => match Timestamp::parse(text(other)?) {
            Some((t, _)) => Ok(t),
            None => wrong("a timestamp", other),
        },
    }
}

fn decimal(raw: &Raw) -> Result<Decimal> {
    let parsed = match raw {
        Raw::Array(parts) if parts.len() == 2 => {
            let coefficient = text(&parts[0])?.parse().ok();
            let scale = integer(&parts[1])?;
            coefficient.and_then(|c| Decimal::from_parts(c, scale))
        }
        Raw::Number(digits) => digits.parse().ok(),
        other => text(other)?.parse().ok(),
    };
    parsed.map_or_else(|| wrong("a decimal", raw), Ok)
}

fn type_value(raw: &Raw) -> Result<Value> {
    // The types a value can name without its session.
    let named = |name: &str| Ok(primitive(&PrimitiveType::new(name)));
    let ty = types::read(text(raw)?, &named)?;
    Ok(Value::Type(Arc::new(types::type_value(&ty))))
}

/// The value of a tag.
fn untagged(name: &str, raw: &Raw) -> Result<Value> {
    Ok(match name {
        "bool" => match raw {
            Raw::Bool(b) => Value::Bool(*b),
            other => return wrong("true or false", other),
        },
        "int" => Value::Int(integer(raw)?),
        "float" => Value::Float(float(text(raw)?)?),
        "dec" => Value::Decimal(decimal(raw)?),
        "text" => Value::Text(text(raw)?.into()),
        "bytes" => Value::Bytes(bytes(raw)?),
        "date" => Value::Date(date(raw)?),
        "ts" => Value::Timestamp(timestamp(raw)?),
        "list" => Value::List(items(raw)?.iter().map(dynamic).collect::<Result<_>>()?),
        "struct" => Value::Struct(items(raw)?.iter().map(dynamic).collect::<Result<_>>()?),
        "object" => dynamic(raw)?,
        "type" => type_value(raw)?,
        "error" => Value::Error(text(raw)?.into()),
        other => return Err(PackageError::new(format!("no tag ${other}"))),
    })
}

/// A value that describes itself.
pub(crate) fn dynamic(raw: &Raw) -> Result<Value> {
    if let Some((name, value)) = tag_of(raw) {
        return untagged(name, value);
    }
    Ok(match raw {
        Raw::Null => Value::Null,
        Raw::Bool(b) => Value::Bool(*b),
        Raw::Number(digits) => number(digits)?,
        Raw::String(text) => Value::Text(text.as_str().into()),
        Raw::Array(items) => Value::List(items.iter().map(dynamic).collect::<Result<_>>()?),
        Raw::Object(entries) => {
            let pairs = entries
                .iter()
                .map(|(key, value)| Ok((data_key(key), dynamic(value)?)))
                .collect::<Result<Vec<_>>>()?;
            Value::Object(Arc::new(Object::from_pairs(pairs)))
        }
    })
}

fn scalar(ty: &PrimitiveType, raw: &Raw) -> Result<Value> {
    Ok(match (ty.domain(), raw) {
        (Domain::Dynamic, raw) => dynamic(raw)?,
        (Domain::Bool, Raw::Bool(b)) => Value::Bool(*b),
        (Domain::Integer { .. }, Raw::Number(_)) => Value::Int(integer(raw)?),
        (Domain::Float { .. }, Raw::Number(digits) | Raw::String(digits)) => {
            Value::Float(float(digits)?)
        }
        (Domain::Decimal { .. }, Raw::Number(_)) => Value::Decimal(decimal(raw)?),
        (Domain::Text { .. } | Domain::OneOf(_) | Domain::Opaque(_), Raw::String(text)) => {
            Value::Text(text.as_str().into())
        }
        (Domain::Bytes { .. }, Raw::String(_)) => Value::Bytes(bytes(raw)?),
        (Domain::Date, Raw::String(_) | Raw::Number(_)) => Value::Date(date(raw)?),
        (Domain::Timestamp { .. }, Raw::String(_) | Raw::Array(_)) => {
            Value::Timestamp(timestamp(raw)?)
        }
        (Domain::Type, Raw::String(_)) => type_value(raw)?,
        (_, other) => return wrong(&format!("{} {}", article(ty.name()), ty.name()), other),
    })
}

fn article(name: &str) -> &'static str {
    match name.starts_with(['a', 'e', 'i', 'o']) {
        true => "an",
        false => "a",
    }
}

/// A value with ids, of `ty`.
pub(crate) fn held(ty: &NqlType, raw: &Raw) -> Result<Held> {
    if *raw == Raw::Null {
        return Ok(Held::Value(Value::Null));
    }
    if let Some((name, value)) = tag_of(raw) {
        return Ok(Held::Value(untagged(name, value)?));
    }
    Ok(match &ty.kind {
        Kind::Primitive(p) => Held::Value(scalar(p, raw)?),
        Kind::Struct(record) => {
            let found = entries(raw)?;
            if found.len() != record.fields.len() {
                return wrong("every field of the struct", raw);
            }
            let fields = record
                .fields
                .iter()
                .zip(found)
                .map(|(field, (key, value))| {
                    if data_key(key) != field.name {
                        return wrong(&format!("the field '{}'", field.name), raw);
                    }
                    held(&field.ty, value).map_err(|e| in_field(&field.name, e))
                });
            Held::Struct(fields.collect::<Result<_>>()?)
        }
        Kind::List(list) => Held::List(rows(&list.item, raw)?),
    })
}

fn in_field(name: &str, error: PackageError) -> PackageError {
    error.while_(format!("field '{name}'"))
}

fn rows(item: &NqlType, raw: &Raw) -> Result<Rows> {
    let values = |raw| -> Result<Vec<Held>> { items(raw)?.iter().map(|r| held(item, r)).collect() };
    if let Raw::Array(_) = raw {
        return Ok(Rows::from_items(values(raw)?));
    }
    let mut out = Rows::from_keyed([]);
    let mut add = |id: Key, place: Key, value: Held| {
        let taken = out.get(&id).is_some() || out.occupant(&place).is_some();
        if taken {
            return Err(PackageError::new(format!("two elements at {id}")));
        }
        out.insert(id, place, value);
        Ok(())
    };
    match entries(raw)? {
        [(name, from)] if name == "from" => {
            let [first, list] = items(from)? else {
                return wrong("[first, values]", from);
            };
            for (id, value) in consecutive(&key(first)?, values(list)?)? {
                add(id.clone(), id, value)?;
            }
        }
        [(name, list)] if name == "rows" => {
            for row in items(list)? {
                let (id, value, place) = match items(row)? {
                    [id, value] => (key(id)?, value, None),
                    [id, value, place] => (key(id)?, value, Some(key(place)?)),
                    _ => return wrong("[id, value, place?]", row),
                };
                let place = place.unwrap_or_else(|| id.clone());
                add(id, place, held(item, value)?)?;
            }
        }
        _ => return wrong("a list", raw),
    }
    Ok(out)
}

/// Each of `values` with its id, the ids consecutive from `first`.
fn consecutive<T>(first: &Key, values: Vec<T>) -> Result<Vec<(Key, T)>> {
    let mut next = Some(first.decode());
    let with_ids = values.into_iter().map(|value| {
        let id = next
            .take()
            .ok_or_else(|| PackageError::new(format!("no ids after {first}")))?;
        next = after(&id);
        Ok((Key::of(&id.iter().collect::<Vec<_>>()), value))
    });
    with_ids.collect()
}

fn component(raw: &Raw) -> Result<Key> {
    match tag_of(raw) {
        Some(("key", value)) => {
            Key::from_bytes(&bytes(value)?).map_or_else(|| wrong("a key", value), Ok)
        }
        _ => Ok(Key::of(&[&dynamic(raw)?])),
    }
}

pub(crate) fn key(raw: &Raw) -> Result<Key> {
    match raw {
        // A struct key of one field.
        Raw::Array(parts) if parts.len() == 1 => Ok(Key::tuple(&[component(&parts[0])?])),
        Raw::Array(parts) => parts
            .iter()
            .try_fold(Key::empty(), |all, part| Ok(all.join(&component(part)?))),
        one => component(one),
    }
}

/// A change of a value of `ty`; None: an empty one.
pub(crate) fn change(ty: &NqlType, raw: &Raw) -> Result<Option<Change>> {
    let [(kind, body)] = entries(raw)? else {
        return wrong("a change", raw);
    };
    Ok(match (kind.as_str(), &ty.kind) {
        ("set", _) => Some(Change::Set(held(ty, body)?)),
        ("in", Kind::Struct(record)) => {
            let mut changes = Vec::new();
            for (name, inner) in entries(body)? {
                let Some(index) = record.field_index(name) else {
                    return Err(PackageError::new(format!("no field '{name}'")));
                };
                if changes.iter().any(|(other, _)| *other == index as u32) {
                    return wrong("each field once", body);
                }
                let inner = change(&record.fields[index].ty, inner);
                let inner = inner.map_err(|e| in_field(name, e))?;
                changes.extend(inner.map(|c| (index as u32, c)));
            }
            Change::fields(changes)
        }
        ("in", Kind::Primitive(p)) if *p.domain() == Domain::Dynamic => {
            let mut changes: Vec<(Arc<str>, Option<Change>)> = Vec::new();
            for (name, inner) in entries(body)? {
                let removed = matches!(entries(inner)?, [(k, _)] if k == "del");
                let inner = match removed {
                    true => None,
                    false => change(ty, inner)?,
                };
                if removed || inner.is_some() {
                    changes.push((name.as_str().into(), inner));
                }
            }
            let mut names: Vec<&str> = changes.iter().map(|(name, _)| &**name).collect();
            names.sort_unstable();
            if names.windows(2).any(|pair| pair[0] == pair[1]) {
                return wrong("each key once", body);
            }
            Change::object(changes)
        }
        ("each", Kind::List(list)) => {
            let each = items(body)?.iter().map(|row| entry(&list.item, row));
            build(each.collect::<Result<_>>()?)?
        }
        ("append", Kind::List(list)) => {
            let [first, values] = items(body)? else {
                return wrong("[first, values]", body);
            };
            let values = items(values)?.iter().map(|v| held(&list.item, v));
            let values = values.collect::<Result<Vec<_>>>()?;
            let inserts = consecutive(&key(first)?, values)?;
            let inserts = inserts
                .into_iter()
                .map(|(id, value)| (id, Entry::Insert { place: None, value }));
            build(inserts.collect())?
        }
        _ => return wrong("a change of this type", raw),
    })
}

fn entry(item: &NqlType, row: &Raw) -> Result<(Key, Entry)> {
    let (id, what, place) = match items(row)? {
        [id, what] => (key(id)?, what, None),
        [id, what, place] => (key(id)?, what, Some(key(place)?)),
        _ => return wrong("[id, change, place?]", row),
    };
    let entry = match what {
        Raw::Null => Entry::Update {
            place,
            change: None,
        },
        Raw::Object(found) => match found.as_slice() {
            [(kind, value)] if kind == "add" => Entry::Insert {
                place,
                value: held(item, value)?,
            },
            [(kind, _)] if kind == "del" => Entry::Remove,
            _ => Entry::Update {
                place,
                change: change(item, what)?,
            },
        },
        other => return wrong("a change", other),
    };
    Ok((id, entry))
}

fn build(entries: Vec<(Key, Entry)>) -> Result<Option<Change>> {
    let mut ids: Vec<&Key> = entries.iter().map(|(id, _)| id).collect();
    ids.sort_unstable();
    if let Some(pair) = ids.windows(2).find(|pair| pair[0] == pair[1]) {
        return Err(PackageError::new(format!("the id {} twice", pair[0])));
    }
    Ok(ListChange::build(entries))
}
