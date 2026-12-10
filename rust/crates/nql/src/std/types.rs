//! The default type catalog (`python/nql/types/default_catalog.py`): `int`,
//! `float`, `text` and `timestamp`, and `int -> float` declared implicit.

use crate::plan::catalog::{check_type_catalog, Conversion, TypeCatalog};
use crate::types::element::{Element, PrimitiveType};
use crate::types::ty::NqlType;
use crate::types::value::{LiteralForm, Value};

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
            primitives: vec![int(), float(), text(), timestamp()],
            // Declared implicit although it loses precision above 2^53.
            conversions: vec![Conversion::new(int(), float(), true, int_to_float)],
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
        (
            NqlType::new(Element::Primitive(primitive), Vec::new(), false),
            value.clone(),
        )
    }
}

/// The default type catalog.
pub fn type_catalog() -> DefaultTypeCatalog {
    DefaultTypeCatalog::new()
}
