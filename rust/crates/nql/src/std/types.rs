//! The default type catalog (`python/nql/types/default_catalog.py`): `int`,
//! `float`, `text` and `timestamp`, and besides `bytes`, `decimal`, `date` and
//! `dynamic`, with `int -> float` declared implicit, and
//! the explicit conversions `float -> int`, `int -> text` and `bool -> text`.

use crate::plan::catalog::{check_type_catalog, Conversion, TypeCatalog};
use crate::types::element::PrimitiveType;
use crate::types::ty::NqlType;
use crate::types::value::{format_float, LiteralForm, Value};

pub const INT_NAME: &str = "int";
pub const FLOAT_NAME: &str = "float";
pub const TEXT_NAME: &str = "text";
pub const TIMESTAMP_NAME: &str = "timestamp";

pub fn int() -> PrimitiveType {
    PrimitiveType::new(INT_NAME)
}

pub fn float() -> PrimitiveType {
    PrimitiveType::new(FLOAT_NAME)
}

pub fn text() -> PrimitiveType {
    PrimitiveType::new(TEXT_NAME)
}

pub fn timestamp() -> PrimitiveType {
    PrimitiveType::new(TIMESTAMP_NAME)
}

/// The nearest float (round half to even), as Python's `float(int)`.
fn int_to_float(value: &Value) -> Result<Value, String> {
    match value {
        Value::Int(n) => Ok(Value::Float(*n as f64)),
        other => panic!("int -> float of {other:?}"),
    }
}

/// The int a float without a fraction equals; infinity, NaN and a float with
/// a fraction do not convert, and an int beyond 64 bits overflows.
fn float_to_int(value: &Value) -> Result<Value, String> {
    let Value::Float(x) = value else {
        panic!("float -> int of {value:?}");
    };
    if !x.is_finite() || x.fract() != 0.0 {
        return Err(format!("cannot cast {} to int", format_float(*x)));
    }
    // -2^63 and 2^63 are exact floats.
    if *x < -9_223_372_036_854_775_808.0 || *x >= 9_223_372_036_854_775_808.0 {
        return Err("integer overflow".to_string());
    }
    Ok(Value::Int(*x as i64))
}

fn int_to_text(value: &Value) -> Result<Value, String> {
    match value {
        Value::Int(n) => Ok(Value::Text(n.to_string().into())),
        other => panic!("int -> text of {other:?}"),
    }
}

fn bool_to_text(value: &Value) -> Result<Value, String> {
    match value {
        Value::Bool(b) => Ok(Value::Text(if *b { "true" } else { "false" }.into())),
        other => panic!("bool -> text of {other:?}"),
    }
}

/// `3` is an `int`, `3.0` a `float` and `"three"` a `text`, each with the
/// value the parser read.
#[derive(Clone, Debug)]
pub struct DefaultTypeCatalog {
    primitives: Vec<PrimitiveType>,
    conversions: Vec<Conversion>,
}

impl DefaultTypeCatalog {
    pub fn new() -> DefaultTypeCatalog {
        let catalog = DefaultTypeCatalog {
            primitives: vec![
                int(),
                float(),
                text(),
                timestamp(),
                PrimitiveType::new("bytes"),
                PrimitiveType::new("decimal"),
                PrimitiveType::new("date"),
                PrimitiveType::new("dynamic"),
            ],
            // Declared implicit although it loses precision above 2^53.
            conversions: vec![
                Conversion::new(int(), float(), true, int_to_float),
                Conversion::new(float(), int(), false, float_to_int),
                Conversion::new(int(), text(), false, int_to_text),
                Conversion::new(PrimitiveType::bool(), text(), false, bool_to_text),
            ],
        };
        check_type_catalog(&catalog);
        catalog
    }
}

impl Default for DefaultTypeCatalog {
    fn default() -> DefaultTypeCatalog {
        DefaultTypeCatalog::new()
    }
}

impl TypeCatalog for DefaultTypeCatalog {
    fn primitives(&self) -> &[PrimitiveType] {
        &self.primitives
    }

    fn conversions(&self) -> &[Conversion] {
        &self.conversions
    }

    fn literal(&self, form: LiteralForm, value: &Value) -> (NqlType, Value) {
        let primitive = match form {
            LiteralForm::Int => int(),
            LiteralForm::Float => float(),
            LiteralForm::Text => text(),
            LiteralForm::Bool => panic!("a bool literal is the language's, not the catalog's"),
        };
        (NqlType::new(primitive, false), value.clone())
    }
}

/// The default type catalog.
pub fn type_catalog() -> DefaultTypeCatalog {
    DefaultTypeCatalog::new()
}
