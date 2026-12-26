//! `nq why`: the source rows and fields a value of the result came from.

use nql::exec::format_result_json;
use nql::maintain::{id_text, Chosen, Used, Why};
use nql::session::Prepared;
use nql::types::element::Kind;
use nql::types::ty::NqlType;
use nql::types::value::Value;
use serde_json::{json, Value as Json};

use crate::args::Format;
use crate::explain::text;
use crate::failure::{Failure, Result};
use crate::layout::Paint;

/// The rows shown of one source, and the characters of one line.
const SHOWN: usize = 8;
const WIDE: usize = 120;

pub fn why(
    prepared: &Prepared,
    query: &str,
    path: &str,
    format: Option<Format>,
    paint: Paint,
) -> Result<String> {
    let why = prepared.why(path)?;
    match format {
        Some(Format::Json | Format::Ndjson) => Ok(format!("{}\n", as_json(&why, path))),
        None => Ok(as_text(&why, prepared, query, paint)),
        Some(_) => Err(Failure::wrong("nq why writes text, or -t json")),
    }
}

/// `value`, of `ty`, as JSON, a struct's fields in their order.
fn json_of(value: &Value, ty: &NqlType) -> Json {
    match (value, &ty.kind) {
        (Value::Struct(values), Kind::Struct(record)) => {
            let fields = record.fields.iter().zip(values);
            let fields = fields.map(|(f, v)| (f.name.clone(), json_of(v, &f.ty)));
            Json::Object(fields.collect())
        }
        (Value::List(items), Kind::List(list)) => {
            Json::Array(items.iter().map(|v| json_of(v, &list.item)).collect())
        }
        _ => {
            let written = format_result_json(value, ty);
            serde_json::from_str(&written).unwrap_or(Json::String(written))
        }
    }
}

fn cut(line: String) -> String {
    match line.chars().count() > WIDE {
        true => line.chars().take(WIDE - 1).collect::<String>() + "…",
        false => line,
    }
}

fn plural(count: usize, word: &str) -> String {
    let s = if count == 1 { "" } else { "s" };
    format!("{count} {word}{s}")
}

fn fields(fields: &[String]) -> String {
    match fields {
        [all] if all == "*" => "every field".to_string(),
        fields => fields.join(", "),
    }
}

/// The fields read of any of the rows.
fn read(used: &Used) -> Vec<String> {
    let mut read: Vec<String> = used
        .rows
        .iter()
        .flat_map(|row| row.fields.iter().cloned())
        .collect();
    read.sort();
    read.dedup();
    if read.iter().any(|field| field == "*") {
        return vec!["*".to_string()];
    }
    read
}

fn as_text(why: &Why, prepared: &Prepared, query: &str, paint: Paint) -> String {
    let value = json_of(&why.value.to_value(), &why.ty).to_string();
    let written = text(query, prepared.field_span(&why.fields.join(".")));
    // A step, as `.{…}`, does not read on its own.
    let written = match written.starts_with('.') {
        true => String::new(),
        false => written,
    };
    let name = why.fields.last().map(|field| {
        // A field written as `spent: …` shows its name already.
        match written.starts_with(&format!("{field}:")) || written == *field {
            true => written.clone(),
            false if written.is_empty() => field.clone(),
            false => format!("{field}: {written}"),
        }
    });
    let mut out = cut(format!("{value}   {}", name.unwrap_or_default()))
        .trim_end()
        .to_string();
    out.push('\n');

    // The rows of each source, under one line each.
    let width = |names: &mut dyn Iterator<Item = &str>| {
        names.map(|name| name.chars().count()).max().unwrap_or(0)
    };
    let made = width(&mut why.made_of.iter().map(|used| used.name.as_str()));
    let chosen = width(&mut why.chosen_by.iter().map(|used| used.name.as_str()));
    if !why.made_of.is_empty() {
        out.push_str(&format!("{}\n", paint.bold("made of")));
    }
    for used in &why.made_of {
        let count = plural(used.rows.len(), "row");
        let line = format!("  {:made$}  {count}  {}", used.name, fields(&read(used)));
        out.push_str(line.trim_end());
        out.push('\n');
        for row in used.rows.iter().take(SHOWN) {
            let shown = json_of(&row.value.to_value(), &used.row).to_string();
            // A position in the source says nothing the row does not.
            let id = row.id.as_ref().filter(|_| used.named);
            let id = id
                .map(|id| format!("{}  ", id_text(id)))
                .unwrap_or_default();
            out.push_str(&cut(format!("  {:made$}  {id}{shown}", "")));
            out.push('\n');
        }
        if let Some(more) = used.rows.len().checked_sub(SHOWN + 1) {
            out.push_str(&format!("  {:made$}  … {} more\n", "", more + 1));
        }
    }
    if !why.chosen_by.is_empty() {
        out.push_str(&format!("{}\n", paint.bold("chosen by")));
    }
    for Chosen {
        name,
        fields: named,
        ..
    } in &why.chosen_by
    {
        out.push_str(&format!("  {name:chosen$}  {}\n", fields(named)));
    }
    out
}

fn as_json(why: &Why, path: &str) -> Json {
    let made_of: Vec<Json> = why
        .made_of
        .iter()
        .map(|used| {
            let rows: Vec<Json> = used
                .rows
                .iter()
                .map(|row| {
                    json!({
                        "id": row.id.as_ref().filter(|_| used.named).map(id_text),
                        "fields": row.fields,
                        "row": json_of(&row.value.to_value(), &used.row),
                    })
                })
                .collect();
            json!({"source": used.name, "rows": rows})
        })
        .collect();
    let chosen_by: Vec<Json> = why
        .chosen_by
        .iter()
        .map(|chosen| json!({"source": chosen.name, "fields": chosen.fields}))
        .collect();
    json!({
        "path": path,
        "value": json_of(&why.value.to_value(), &why.ty),
        "madeOf": made_of,
        "chosenBy": chosen_by,
    })
}
