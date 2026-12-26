//! A value as JSON text, for the columns the writers hold nested values in.

use std::fmt::Write;

use nql::types::domain::{text_form, Domain};
use nql::types::element::Kind;
use nql::types::ty::NqlType;
use nql::types::value::Value;

/// `value`, of `ty`, as JSON. Decimals keep their digits. What JSON has no
/// form for (NaN, dates, bytes) is a string. An error value anywhere in it is
/// the error.
pub fn json_text(value: &Value, ty: &NqlType) -> Result<String, String> {
    let mut out = String::new();
    write_value(&mut out, value, Some(ty))?;
    Ok(out)
}

fn string(out: &mut String, text: &str) {
    out.push_str(&serde_json::Value::from(text).to_string());
}

fn write_value(out: &mut String, value: &Value, ty: Option<&NqlType>) -> Result<(), String> {
    let domain = ty.and_then(|ty| ty.kind.as_primitive()).map(|p| p.domain());
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => {
            let _ = write!(out, "{b}");
        }
        Value::Int(n) => {
            let _ = write!(out, "{n}");
        }
        Value::Decimal(d) => {
            let _ = write!(out, "{d}");
        }
        Value::Float(x) if x.is_finite() => {
            let _ = write!(out, "{}", serde_json::Value::from(*x));
        }
        Value::Float(x) => string(out, &x.to_string()),
        Value::Text(text) => string(out, text),
        Value::Bytes(bytes) => {
            let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
            string(out, &format!("\\x{hex}"));
        }
        Value::Date(_) => string(out, &text_form(value, &Domain::Date)),
        Value::Timestamp(_) => {
            let naive = Domain::Timestamp {
                zoned: false,
                digits: 9,
            };
            string(out, &text_form(value, domain.unwrap_or(&naive)));
        }
        Value::Type(t) => string(out, &t.to_string()),
        Value::List(items) => {
            let item = match ty.map(|ty| &ty.kind) {
                Some(Kind::List(list)) => Some(&*list.item),
                _ => None,
            };
            out.push('[');
            for (i, value) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_value(out, value, item)?;
            }
            out.push(']');
        }
        Value::Struct(values) => {
            let Some(Kind::Struct(record)) = ty.map(|ty| &ty.kind) else {
                return Err("a struct without its type".to_string());
            };
            out.push('{');
            for (i, (field, value)) in record.fields.iter().zip(values).enumerate() {
                if i > 0 {
                    out.push(',');
                }
                string(out, &field.name);
                out.push(':');
                write_value(out, value, Some(&field.ty))?;
            }
            out.push('}');
        }
        Value::Object(object) => {
            out.push('{');
            for (i, (key, value)) in object.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                string(out, key);
                out.push(':');
                write_value(out, value, None)?;
            }
            out.push('}');
        }
        Value::Error(message) => return Err(message.to_string()),
    }
    Ok(())
}
