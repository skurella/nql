//! The result as text: Python's `json.dumps(result, indent=2, sort_keys=True)`.

use std::fmt::Write;

use crate::types::domain::{natural_domain, text_form, Domain};
use crate::types::element::Kind;
use crate::types::ty::NqlType;
use crate::types::value::{format_float, Value};

/// `value`, of type `ty`, as `json.dumps(value, indent=2, sort_keys=True)`
/// writes it: a struct is an object whose keys, its field names, are sorted
/// by code point; floats as Python's `repr`, but `Infinity`, `-Infinity`,
/// `NaN`; text escaped as `ensure_ascii` does.
pub fn format_result_json(value: &Value, ty: &NqlType) -> String {
    let mut out = String::new();
    write_value(&mut out, value, ty, 0);
    out
}

fn newline(out: &mut String, indent: usize) {
    out.push('\n');
    for _ in 0..indent {
        out.push_str("  ");
    }
}

/// Writes `value`, of type `ty`, nested `indent` levels deep.
fn write_value(out: &mut String, value: &Value, ty: &NqlType, indent: usize) {
    match (value, &ty.kind) {
        (Value::Null, _) => out.push_str("null"),
        (Value::List(items), Kind::List(list)) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                newline(out, indent + 1);
                write_value(out, item, &list.item, indent + 1);
            }
            newline(out, indent);
            out.push(']');
        }
        (Value::Struct(values), Kind::Struct(struct_type)) => {
            if values.is_empty() {
                out.push_str("{}");
                return;
            }
            let mut fields: Vec<(&str, &Value, &NqlType)> = struct_type
                .fields
                .iter()
                .zip(values)
                .map(|(field, value)| (field.name.as_str(), value, &field.ty))
                .collect();
            fields.sort_by(|a, b| a.0.cmp(b.0));
            out.push('{');
            for (index, (name, field_value, field_type)) in fields.into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                newline(out, indent + 1);
                write_text(out, name);
                out.push_str(": ");
                write_value(out, field_value, field_type, indent + 1);
            }
            newline(out, indent);
            out.push('}');
        }
        (Value::Bool(b), _) => out.push_str(if *b { "true" } else { "false" }),
        (Value::Int(n), _) => {
            let _ = write!(out, "{n}");
        }
        (Value::Float(x), _) => {
            if x.is_nan() {
                out.push_str("NaN");
            } else if x.is_infinite() {
                out.push_str(if *x < 0.0 { "-Infinity" } else { "Infinity" });
            } else {
                out.push_str(&format_float(*x));
            }
        }
        (Value::Text(text), _) => write_text(out, text),
        (Value::Type(t), _) => write_text(out, &t.to_string()),
        // Inside a `dynamic` value, which describes itself.
        (Value::List(items), _) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                newline(out, indent + 1);
                write_value(out, item, ty, indent + 1);
            }
            newline(out, indent);
            out.push(']');
        }
        (Value::Object(object), _) => {
            if object.is_empty() {
                out.push_str("{}");
                return;
            }
            let mut entries: Vec<(&str, &Value)> = object.iter().collect();
            entries.sort_by(|a, b| a.0.cmp(b.0));
            out.push('{');
            for (index, (name, entry)) in entries.into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                newline(out, indent + 1);
                write_text(out, name);
                out.push_str(": ");
                write_value(out, entry, ty, indent + 1);
            }
            newline(out, indent);
            out.push('}');
        }
        (Value::Decimal(d), _) => {
            let _ = write!(out, "{d}");
        }
        (value @ (Value::Bytes(_) | Value::Date(_) | Value::Timestamp(_)), kind) => {
            let domain = match kind {
                Kind::Primitive(p) if *p.domain() != Domain::Dynamic => p.domain().clone(),
                _ => natural_domain(value),
            };
            write_text(out, &text_form(value, &domain));
        }
        (other, _) => panic!("cannot write {other:?} as JSON"),
    }
}

/// Python's `json.dumps(text)`, `ensure_ascii` on.
fn write_text(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            ' '..='~' => out.push(c),
            c => {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    let _ = write!(out, "\\u{unit:04x}");
                }
            }
        }
    }
    out.push('"');
}
