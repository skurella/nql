//! A result as text: Python's `json.dumps(to_json_value(result), indent=2,
//! sort_keys=True)`.

use std::fmt::Write;

use crate::syntax::literal_text::format_float;
use crate::types::nql_type::{Kind, NqlType};
use crate::types::value::{Scalar, Value};

/// `value`, of type `nql_type`, as JSON: a struct is an object whose keys, its
/// field names, are sorted by code point; a type is its text; floats are
/// written as Python's `repr` writes them, but `Infinity`, `-Infinity`, `NaN`;
/// text is escaped to ASCII. An error value has no JSON form and panics.
pub fn format_result_json(value: &Value, nql_type: &NqlType) -> String {
    let mut out = String::new();
    write_value(&mut out, value, nql_type, 0);
    out
}

fn newline(out: &mut String, indent: usize) {
    out.push('\n');
    for _ in 0..indent {
        out.push_str("  ");
    }
}

/// Writes `value`, nested `indent` levels deep.
fn write_value(out: &mut String, value: &Value, nql_type: &NqlType, indent: usize) {
    match (value, &nql_type.kind) {
        (Value::Null, _) => out.push_str("null"),
        (Value::Scalar(scalar), _) => write_scalar(out, scalar),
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
            assert_eq!(
                values.len(),
                struct_type.fields.len(),
                "a struct of type {nql_type:?} is {value:?}"
            );
            if values.is_empty() {
                out.push_str("{}");
                return;
            }
            // A `str` orders by code point, as Python's does.
            let mut fields: Vec<_> = struct_type.fields.iter().zip(values.iter()).collect();
            fields.sort_by(|(a, _), (b, _)| a.name.cmp(&b.name));
            out.push('{');
            for (index, (field, field_value)) in fields.into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                newline(out, indent + 1);
                write_text(out, &field.name);
                out.push_str(": ");
                write_value(out, field_value, &field.field_type, indent + 1);
            }
            newline(out, indent);
            out.push('}');
        }
        (other, _) => panic!("no JSON form for {other:?} of type {nql_type:?}"),
    }
}

fn write_scalar(out: &mut String, scalar: &Scalar) {
    match scalar {
        Scalar::Bool(value) => out.push_str(if *value { "true" } else { "false" }),
        Scalar::Int(value) => {
            let _ = write!(out, "{value}");
        }
        Scalar::Float(value) if value.is_nan() => out.push_str("NaN"),
        Scalar::Float(value) if value.is_infinite() => {
            out.push_str(if *value < 0.0 {
                "-Infinity"
            } else {
                "Infinity"
            });
        }
        Scalar::Float(value) => out.push_str(&format_float(*value)),
        Scalar::Text(value) => write_text(out, value),
        Scalar::Type(value) => write_text(out, &value.to_string()),
    }
}

/// Python's `json.dumps(text)`, with `ensure_ascii`.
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
