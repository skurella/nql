//! Writing values, ids and changes as JSON.
//!
//! A value is written as its type says. What is not of the type there, and a
//! value that describes itself where JSON has no form for it, is written as an
//! object of one key that starts with `$`: `{"$date":"2026-01-31"}`. A key of
//! the data that starts with `$` is written with one more.

use std::fmt::Write;

use nql::change::{Change, Entry, Held, Key, ListChange, Rows};
use nql::package::prelude::*;
use nql::types::decimal::Decimal;
use nql::types::element::Kind;
use nql::types::time::{format_date, parse_date, Timestamp};
use nql::types::value::{format_float, TypeValue};
use nql_json::{write_base64, write_string};

use crate::types;

/// The type of what a dynamic value holds.
fn dynamic_type() -> NqlType {
    primitive(&PrimitiveType::new("dynamic"))
}

/// `items` between `open` and `close`, each written by `item`.
fn sequence<T>(
    out: &mut String,
    [open, close]: [char; 2],
    items: impl IntoIterator<Item = T>,
    mut item: impl FnMut(&mut String, T),
) {
    out.push(open);
    for (index, value) in items.into_iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        item(out, value);
    }
    out.push(close);
}

/// A key of data, in an object whose other keys could be tags.
fn data_key(out: &mut String, key: &str) {
    match key.starts_with('$') {
        true => write_string(out, &format!("${key}")),
        false => write_string(out, key),
    }
    out.push(':');
}

fn tag(out: &mut String, name: &str, value: impl FnOnce(&mut String)) {
    out.push_str("{\"$");
    out.push_str(name);
    out.push_str("\":");
    value(out);
    out.push('}');
}

fn base64(out: &mut String, bytes: &[u8]) {
    out.push('"');
    write_base64(bytes, out);
    out.push('"');
}

fn number(out: &mut String, n: impl std::fmt::Display) {
    let _ = write!(out, "{n}");
}

/// A date as its text, or as its days where the text does not read back.
fn date(out: &mut String, days: i32) {
    let text = format_date(days);
    match parse_date(&text) == Some(days) {
        true => write_string(out, &text),
        false => number(out, days),
    }
}

/// A timestamp as its text, or as `[secs, nanos]`.
fn timestamp(out: &mut String, t: &Timestamp, zoned: bool) {
    let text = t.format(zoned);
    match Timestamp::parse(&text).is_some_and(|(read, _)| read == *t) {
        true => write_string(out, &text),
        false => {
            let _ = write!(out, "[{},{}]", t.secs, t.nanos);
        }
    }
}

fn decimal_reads_back(d: &Decimal) -> bool {
    let read: Option<Decimal> = d.to_string().parse().ok();
    read.is_some_and(|read| (read.coefficient(), read.scale()) == (d.coefficient(), d.scale()))
}

fn decimal_parts(out: &mut String, d: &Decimal) {
    match decimal_reads_back(d) {
        true => write_string(out, &d.to_string()),
        false => {
            let _ = write!(out, "[\"{}\",{}]", d.coefficient(), d.scale());
        }
    }
}

fn type_value(out: &mut String, t: &TypeValue) {
    write_string(out, &types::write(&types::of_value(t)));
}

/// A value that describes itself.
pub(crate) fn dynamic(out: &mut String, value: &Value) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => number(out, b),
        Value::Int(n) => number(out, n),
        Value::Float(x) if x.is_finite() => out.push_str(&format_float(*x)),
        Value::Float(x) => tag(out, "float", |out| write_string(out, &format_float(*x))),
        Value::Decimal(d) => tag(out, "dec", |out| decimal_parts(out, d)),
        Value::Text(text) => write_string(out, text),
        Value::Bytes(bytes) => tag(out, "bytes", |out| base64(out, bytes)),
        Value::Date(days) => tag(out, "date", |out| date(out, *days)),
        Value::Timestamp(t) => tag(out, "ts", |out| timestamp(out, t, true)),
        Value::List(items) => sequence(out, ['[', ']'], items, dynamic),
        Value::Struct(fields) => tag(out, "struct", |out| {
            sequence(out, ['[', ']'], fields, dynamic)
        }),
        Value::Object(object) => sequence(out, ['{', '}'], object.iter(), |out, (key, value)| {
            data_key(out, key);
            dynamic(out, value);
        }),
        Value::Type(t) => tag(out, "type", |out| type_value(out, t)),
        Value::Error(message) => tag(out, "error", |out| write_string(out, message)),
    }
}

/// A value where one that is not of the type there must say what it is.
fn tagged(out: &mut String, value: &Value) {
    match value {
        Value::Bool(b) => tag(out, "bool", |out| number(out, b)),
        Value::Int(n) => tag(out, "int", |out| number(out, n)),
        Value::Float(x) => tag(out, "float", |out| write_string(out, &format_float(*x))),
        Value::Text(text) => tag(out, "text", |out| write_string(out, text)),
        Value::List(items) => tag(out, "list", |out| sequence(out, ['[', ']'], items, dynamic)),
        Value::Object(_) => tag(out, "object", |out| dynamic(out, value)),
        other => dynamic(out, other),
    }
}

fn scalar(out: &mut String, domain: &Domain, value: &Value) {
    match (domain, value) {
        (Domain::Dynamic, value) => dynamic(out, value),
        (Domain::Bool, Value::Bool(b)) => number(out, b),
        (Domain::Integer { .. }, Value::Int(n)) => number(out, n),
        (Domain::Float { .. }, Value::Float(x)) => match x.is_finite() {
            true => out.push_str(&format_float(*x)),
            false if x.is_nan() => out.push_str("\"NaN\""),
            false if *x > 0.0 => out.push_str("\"Infinity\""),
            false => out.push_str("\"-Infinity\""),
        },
        (Domain::Decimal { .. }, Value::Decimal(d)) if decimal_reads_back(d) => number(out, d),
        (Domain::Text { .. } | Domain::OneOf(_) | Domain::Opaque(_), Value::Text(text)) => {
            write_string(out, text)
        }
        (Domain::Bytes { .. }, Value::Bytes(bytes)) => base64(out, bytes),
        (Domain::Date, Value::Date(days)) => date(out, *days),
        (Domain::Timestamp { zoned, .. }, Value::Timestamp(t)) => timestamp(out, t, *zoned),
        (Domain::Type, Value::Type(t)) => type_value(out, t),
        (_, other) => tagged(out, other),
    }
}

/// A plain value of `ty`; a list's ids are its indexes.
pub(crate) fn value(out: &mut String, ty: &NqlType, v: &Value) {
    match (&ty.kind, v) {
        (_, Value::Null) => out.push_str("null"),
        (_, Value::Error(_)) => dynamic(out, v),
        (Kind::Primitive(p), v) => scalar(out, p.domain(), v),
        (Kind::List(list), Value::List(items)) => sequence(out, ['[', ']'], items, |out, item| {
            value(out, &list.item, item)
        }),
        (Kind::Struct(record), Value::Struct(values)) => {
            let fields = record.fields.iter().zip(values);
            sequence(out, ['{', '}'], fields, |out, (field, v)| {
                data_key(out, &field.name);
                value(out, &field.ty, v);
            })
        }
        (_, other) => tagged(out, other),
    }
}

/// A value with ids, of `ty`.
pub(crate) fn held(out: &mut String, ty: &NqlType, h: &Held) {
    match (&ty.kind, h) {
        (_, Held::Value(v)) => value(out, ty, v),
        (Kind::List(list), Held::List(rows)) => self::rows(out, &list.item, rows),
        (Kind::Struct(record), Held::Struct(values)) => {
            let fields = record.fields.iter().zip(values.iter());
            sequence(out, ['{', '}'], fields, |out, (field, h)| {
                data_key(out, &field.name);
                held(out, &field.ty, h);
            })
        }
        (_, other) => tagged(out, &other.to_value()),
    }
}

/// The id after `id` where ids are consecutive: the next integer, or the next
/// offset of the same partition.
pub(crate) fn after(id: &[Value]) -> Option<Vec<Value>> {
    match id {
        [Value::Int(n)] => Some(vec![Value::Int(n.checked_add(1)?)]),
        [part @ Value::Int(_), Value::Int(n)] => {
            Some(vec![part.clone(), Value::Int(n.checked_add(1)?)])
        }
        _ => None,
    }
}

/// The first id of `ids`, where there are some and they are consecutive.
fn dense<'a>(mut ids: impl Iterator<Item = &'a Key>) -> Option<&'a Key> {
    let first = ids.next()?;
    let mut last = first.decode();
    for id in ids {
        let next = after(&last)?;
        if *id != Key::of(&next.iter().collect::<Vec<_>>()) {
            return None;
        }
        last = next;
    }
    after(&first.decode()).map(|_| first)
}

/// A list with ids: an array where the ids are the indexes, `{"from": …}`
/// where they are consecutive, else `{"rows": …}`.
fn rows(out: &mut String, item: &NqlType, rows: &Rows) {
    let all: Vec<(Key, Key, &Held)> = rows.iter().collect();
    let in_place = all.iter().all(|(id, place, _)| id == place);
    let indexes = all
        .iter()
        .enumerate()
        .all(|(index, (id, _, _))| id.as_index() == Some(index));
    let values = all.iter().map(|(_, _, value)| *value);
    let array =
        |out: &mut String| sequence(out, ['[', ']'], values.clone(), |out, h| held(out, item, h));
    if in_place && indexes {
        return array(out);
    }
    if let Some(first) = in_place
        .then(|| dense(all.iter().map(|(id, _, _)| id)))
        .flatten()
    {
        out.push_str("{\"from\":[");
        key(out, first);
        out.push(',');
        array(out);
        out.push_str("]}");
        return;
    }
    out.push_str("{\"rows\":");
    sequence(out, ['[', ']'], &all, |out, (id, place, h)| {
        out.push('[');
        key(out, id);
        out.push(',');
        held(out, item, h);
        if id != place {
            out.push(',');
            key(out, place);
        }
        out.push(']');
    });
    out.push('}');
}

/// One component of a key: its value, or its bytes where the value does not
/// give them back, as of a descending one.
fn component(out: &mut String, part: &Key, value: &Value) {
    match Key::of(&[value]) == *part {
        true => dynamic(out, value),
        false => tag(out, "key", |out| base64(out, part.as_bytes())),
    }
}

/// Whether `part` is an ascending tuple of one part: a struct key of one field.
fn is_single(part: &Key, value: &Value) -> bool {
    matches!(value, Value::Struct(fields) if fields.len() == 1) && Key::of(&[value]) == *part
}

/// An id or a place: the value of a key of one component, else an array of the
/// components' values. A struct key of one field is the array of that field's
/// value, `["a"]`, which no key of several components is; one of more fields is
/// `{"$struct": …}`, so as not to be read as several components.
pub(crate) fn key(out: &mut String, id: &Key) {
    let parts = id.components();
    let values: Vec<Value> = parts.iter().flat_map(Key::decode).collect();
    match (parts.as_slice(), values.as_slice()) {
        ([part], [Value::List(items)]) if Key::of(&[&values[0]]) == *part => {
            tag(out, "list", |out| sequence(out, ['[', ']'], items, dynamic))
        }
        ([part], [value]) if is_single(part, value) => {
            let inner = &part.parts()[0];
            let values = inner.decode();
            out.push('[');
            component(out, inner, &values[0]);
            out.push(']');
        }
        ([part], [value]) => component(out, part, value),
        _ => sequence(
            out,
            ['[', ']'],
            parts.iter().zip(&values),
            |out, (part, v)| component(out, part, v),
        ),
    }
}

/// A change of a value of `ty`.
pub(crate) fn change(out: &mut String, ty: &NqlType, c: &Change) {
    match c {
        Change::Set(h) => {
            out.push_str("{\"set\":");
            held(out, ty, h);
        }
        Change::Struct(changes) => {
            let record = ty.kind.as_struct().expect("a struct change of a struct");
            out.push_str("{\"in\":");
            sequence(out, ['{', '}'], changes, |out, (index, c)| {
                let field = &record.fields[*index as usize];
                write_string(out, &field.name);
                out.push(':');
                change(out, &field.ty, c);
            });
        }
        Change::Object(entries) => {
            out.push_str("{\"in\":");
            let inner = dynamic_type();
            sequence(out, ['{', '}'], entries, |out, (name, c)| {
                write_string(out, name);
                out.push(':');
                match c {
                    Some(c) => change(out, &inner, c),
                    None => out.push_str("{\"del\":true}"),
                }
            });
        }
        Change::List(list) => {
            let item = &ty.kind.as_list().expect("a list change of a list").item;
            list_change(out, item, list);
        }
    }
    out.push('}');
}

/// The rows of a change that only inserts, at consecutive ids, and the first.
fn appended(list: &ListChange) -> Option<(&Key, Vec<&Held>)> {
    let values = list.entries().iter().map(|(_, entry)| match entry {
        Entry::Insert { place: None, value } => Some(value),
        _ => None,
    });
    let values = values.collect::<Option<Vec<_>>>()?;
    let first = dense(list.entries().iter().map(|(id, _)| id))?;
    Some((first, values))
}

/// `{"append": …` or `{"each": …`, without the closing brace.
fn list_change(out: &mut String, item: &NqlType, list: &ListChange) {
    if let Some((first, values)) = appended(list) {
        out.push_str("{\"append\":[");
        key(out, first);
        out.push(',');
        sequence(out, ['[', ']'], values, |out, h| held(out, item, h));
        out.push(']');
        return;
    }
    out.push_str("{\"each\":");
    sequence(out, ['[', ']'], list.entries(), |out, (id, entry)| {
        out.push('[');
        key(out, id);
        out.push(',');
        let place = match entry {
            Entry::Insert { place, value } => {
                out.push_str("{\"add\":");
                held(out, item, value);
                out.push('}');
                place
            }
            Entry::Update { place, change: c } => {
                match c {
                    Some(c) => change(out, item, c),
                    None => out.push_str("null"),
                }
                place
            }
            Entry::Remove => {
                out.push_str("{\"del\":true}");
                &None
            }
        };
        if let Some(place) = place {
            out.push(',');
            key(out, place);
        }
        out.push(']');
    });
}
