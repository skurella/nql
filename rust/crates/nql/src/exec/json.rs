//! The result as text: Python's `json.dumps(result, indent=2, sort_keys=True)`.

use std::fmt::Write;

use crate::types::element::Element;
use crate::types::ty::NqlType;
use crate::types::value::{format_float, Value};

/// `value`, of type `ty`, as `json.dumps(value, indent=2, sort_keys=True)`
/// writes it: a struct is an object whose keys, its field names, are sorted
/// by code point; floats as Python's `repr`, but `Infinity`, `-Infinity`,
/// `NaN`; text escaped as `ensure_ascii` does.
pub fn format_result_json(value: &Value, ty: &NqlType) -> String {
    let mut out = String::new();
    write_value(&mut out, value, ty, 0, 0);
    out
}

fn newline(out: &mut String, indent: usize) {
    out.push('\n');
    for _ in 0..indent {
        out.push_str("  ");
    }
}

/// Writes `value` at list level `level` of `ty`'s cardinality, nested
/// `indent` levels deep.
fn write_value(out: &mut String, value: &Value, ty: &NqlType, level: usize, indent: usize) {
    if level < ty.cardinality.len() {
        match value {
            Value::Null => out.push_str("null"),
            Value::List(items) => {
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
                    write_value(out, item, ty, level + 1, indent + 1);
                }
                newline(out, indent);
                out.push(']');
            }
            other => panic!("expected a list at level {level}, got {other:?}"),
        }
        return;
    }
    match (value, &ty.element) {
        (Value::Null, _) => out.push_str("null"),
        (Value::Struct(values), Element::Struct(struct_type)) => {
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
                write_value(out, field_value, field_type, 0, indent + 1);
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
