//! Tests of the plan: nodes and their checks, type text, and the signature and
//! argument rules. What queries plan and give is checked against Python's
//! snapshots by `nql conformance`.

mod format;
mod functions;
mod nodes;

use crate::plan::catalog::{Conversion, TypeCatalog};
use crate::types::cardinality::{Alignment, Axis, Minted};
use crate::types::element::{FieldDef, PrimitiveType};
use crate::types::ty::{wrap, NqlType};
use crate::types::value::{LiteralForm, Value};

pub(crate) fn prim(name: &str) -> PrimitiveType {
    PrimitiveType::new(name)
}

pub(crate) fn scalar(name: &str) -> NqlType {
    NqlType::new(prim(name), false)
}

pub(crate) fn optional(name: &str) -> NqlType {
    NqlType::new(prim(name), true)
}

/// `ty` under one list level per alignment, no list optional.
pub(crate) fn at(alignments: &[&Alignment], ty: NqlType) -> NqlType {
    let cardinality: Vec<Axis> = alignments
        .iter()
        .map(|a| Axis::new((*a).clone(), false))
        .collect();
    wrap(ty, &cardinality)
}

/// `name @ (alignments...)`, no list optional.
pub(crate) fn list(name: &str, alignments: &[&Alignment]) -> NqlType {
    at(alignments, scalar(name))
}

/// A list that may be null of `ty`.
pub(crate) fn maybe_list(alignment: &Alignment, ty: NqlType) -> NqlType {
    NqlType::list(alignment.clone(), ty, true)
}

pub(crate) fn strukt(fields: &[(&str, NqlType)]) -> NqlType {
    let fields = fields
        .iter()
        .map(|(name, ty)| FieldDef::new(name, ty.clone()))
        .collect();
    NqlType::structure(fields, false)
}

pub(crate) fn minted(origin: Minted) -> Alignment {
    Alignment::minted(origin)
}

fn int_to_float(value: &Value) -> Result<Value, String> {
    match value {
        Value::Int(i) => Ok(Value::Float(*i as f64)),
        other => Err(format!("not an int: {other:?}")),
    }
}

/// `int`, `float` and `text`, with an implicit `int` to `float`.
pub(crate) struct TestTypes {
    primitives: Vec<PrimitiveType>,
    conversions: Vec<Conversion>,
}

impl TestTypes {
    pub(crate) fn new() -> TestTypes {
        TestTypes {
            primitives: vec![prim("int"), prim("float"), prim("text")],
            conversions: vec![Conversion::new(
                prim("int"),
                prim("float"),
                true,
                int_to_float,
            )],
        }
    }
}

impl TypeCatalog for TestTypes {
    fn primitives(&self) -> &[PrimitiveType] {
        &self.primitives
    }

    fn conversions(&self) -> &[Conversion] {
        &self.conversions
    }

    fn literal(&self, form: LiteralForm, value: &Value) -> (NqlType, Value) {
        let name = match form {
            LiteralForm::Int => "int",
            LiteralForm::Float => "float",
            LiteralForm::Text => "text",
            LiteralForm::Bool => panic!("a bool literal is the language's"),
        };
        (scalar(name), value.clone())
    }
}
