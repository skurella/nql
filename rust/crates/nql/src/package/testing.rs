//! Helpers for a package's own tests: reading a source, following a link and
//! checking that what a reader gives has the type it says; and [`Tables`],
//! tables in memory that change.

mod table;

pub use table::Tables;

use super::{Request, Result, Run, Source};
use crate::types::domain::{holds, Domain};
use crate::types::element::Kind;
use crate::types::ty::{strip, struct_element, NqlType};
use crate::types::value::Value;

/// All rows of `source`, each checked against its type.
pub fn read(source: &Source) -> Result<Vec<Value>> {
    read_with(source, &Request::default())
}

/// The rows of `source` as `request` asks, each checked against its type: a
/// field the request leaves out may be null. The rows of aggregates are not
/// checked.
pub fn read_with(source: &Source, request: &Request) -> Result<Vec<Value>> {
    let rows = source
        .reader
        .read(&[Vec::new()], request, &Run::new())?
        .collect_rows()?;
    let row_type = match &source.ty.kind {
        Kind::List(list) => (*list.item).clone(),
        _ => source.ty.clone(),
    };
    for row in &rows {
        check_row(&row_type, row, request);
    }
    Ok(rows)
}

fn check_row(ty: &NqlType, row: &Value, request: &Request) {
    if request.aggregate.is_some() {
        return;
    }
    let (Kind::Struct(record), Value::Struct(values)) = (&ty.kind, row) else {
        return check(ty, row);
    };
    assert_eq!(values.len(), record.fields.len(), "values of {row:?}");
    for (field, value) in record.fields.iter().zip(values) {
        if *value == Value::Null && !request.uses(&field.name) {
            continue;
        }
        if let Err(problem) = conforms(&field.ty, value) {
            panic!(".{}{problem}", field.name);
        }
    }
}

/// The rows the link `name` gives for each of `rows`, which are of the struct
/// under `ty`'s lists. Rows whose key holds a null have none.
pub fn follow(ty: &NqlType, rows: &[Value], name: &str) -> Result<Vec<Vec<Value>>> {
    follow_with(ty, rows, name, &Request::default())
}

/// `follow`, asking `request` of the link's reader; its `by` is set here.
pub fn follow_with(
    ty: &NqlType,
    rows: &[Value],
    name: &str,
    request: &Request,
) -> Result<Vec<Vec<Value>>> {
    let record = struct_element(ty);
    let link = record
        .link(name)
        .unwrap_or_else(|| panic!("no link '{name}'"));
    let mut keys: Vec<Vec<Value>> = Vec::new();
    let mut key_of_row = Vec::new();
    for row in rows {
        let Value::Struct(values) = row else {
            panic!("{row:?} is not a struct");
        };
        let key: Vec<Value> = link
            .on
            .iter()
            .map(|on| values[record.field_index(on).expect("a stored field")].clone())
            .collect();
        if key.contains(&Value::Null) {
            key_of_row.push(None);
            continue;
        }
        let place = keys.iter().position(|k| *k == key).unwrap_or_else(|| {
            keys.push(key);
            keys.len() - 1
        });
        key_of_row.push(Some(place));
    }
    let mut request = request.clone();
    request.by = link.to.clone();
    let mut found = vec![Vec::new(); keys.len()];
    if !keys.is_empty() {
        for batch in link.reader.read(&keys, &request, &Run::new())? {
            for (key, row) in batch?.into_keyed() {
                check_row(element(&link.ty), &row, &request);
                found[key].push(row);
            }
        }
    }
    Ok(key_of_row
        .into_iter()
        .map(|place| place.map_or(Vec::new(), |place| found[place].clone()))
        .collect())
}

fn element(ty: &NqlType) -> &NqlType {
    match &ty.kind {
        Kind::List(_) => strip(ty, 1),
        _ => ty,
    }
}

/// Panics unless `value` is a value of `ty`, saying where it is not.
pub fn check(ty: &NqlType, value: &Value) {
    if let Err(problem) = conforms(ty, value) {
        panic!("{problem}");
    }
}

fn conforms(ty: &NqlType, value: &Value) -> std::result::Result<(), String> {
    match (&ty.kind, value) {
        (_, Value::Error(_)) => Ok(()),
        (_, Value::Null) if ty.optional => Ok(()),
        (Kind::List(list), Value::List(items)) => {
            for (i, item) in items.iter().enumerate() {
                conforms(&list.item, item).map_err(|e| format!("[{i}]{e}"))?;
            }
            Ok(())
        }
        (Kind::Struct(record), Value::Struct(values)) => {
            if record.fields.len() != values.len() {
                return Err(format!(
                    ": {} values for {} fields",
                    values.len(),
                    record.fields.len()
                ));
            }
            for (field, value) in record.fields.iter().zip(values) {
                conforms(&field.ty, value).map_err(|e| format!(".{}{e}", field.name))?;
            }
            Ok(())
        }
        (Kind::Primitive(p), value) if *p.domain() == Domain::Dynamic => match value {
            Value::Struct(_) | Value::Null => Err(format!(": {value:?} is not dynamic")),
            _ => Ok(()),
        },
        (Kind::Primitive(p), value) if holds(p.domain(), value) => Ok(()),
        _ => Err(format!(": {value:?} is not of its type")),
    }
}
