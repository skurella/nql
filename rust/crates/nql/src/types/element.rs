//! The element of an NQL type: a primitive or a struct.

use std::sync::Arc;

use super::ty::NqlType;

/// A primitive type: `bool`, which the language declares, or one a type
/// catalog declares. Two primitives are the same exactly when their names are.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PrimitiveType(pub Arc<str>);

/// The name of the one primitive the language declares.
pub const BOOL_NAME: &str = "bool";

impl PrimitiveType {
    pub fn new(name: &str) -> PrimitiveType {
        PrimitiveType(Arc::from(name))
    }

    /// The `bool` primitive (Python's `BOOL`).
    pub fn bool() -> PrimitiveType {
        PrimitiveType::new(BOOL_NAME)
    }

    pub fn name(&self) -> &str {
        &self.0
    }

    pub fn is_bool(&self) -> bool {
        &*self.0 == BOOL_NAME
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FieldDef {
    pub name: String,
    pub ty: NqlType,
}

impl FieldDef {
    pub fn new(name: &str, ty: NqlType) -> FieldDef {
        FieldDef {
            name: name.to_string(),
            ty,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct StructType {
    pub fields: Vec<FieldDef>,
}

impl StructType {
    pub fn new(fields: Vec<FieldDef>) -> StructType {
        StructType { fields }
    }

    pub fn has_field(&self, name: &str) -> bool {
        self.fields.iter().any(|f| f.name == name)
    }

    /// The field called `name`, or None.
    pub fn field(&self, name: &str) -> Option<&FieldDef> {
        self.fields.iter().find(|f| f.name == name)
    }

    /// The position of the field called `name`, or None.
    pub fn field_index(&self, name: &str) -> Option<usize> {
        self.fields.iter().position(|f| f.name == name)
    }

    /// The field called `name`, which must exist (Python's `get_field`
    /// raises `KeyError`).
    pub fn get_field(&self, name: &str) -> &FieldDef {
        self.field(name)
            .unwrap_or_else(|| panic!("no field {name:?}"))
    }
}

/// A scalar or a struct.
#[derive(Clone, Debug, PartialEq)]
pub enum Element {
    Primitive(PrimitiveType),
    Struct(StructType),
}

impl Element {
    pub fn primitive(name: &str) -> Element {
        Element::Primitive(PrimitiveType::new(name))
    }

    pub fn bool() -> Element {
        Element::Primitive(PrimitiveType::bool())
    }

    pub fn as_struct(&self) -> Option<&StructType> {
        match self {
            Element::Struct(s) => Some(s),
            Element::Primitive(_) => None,
        }
    }

    pub fn as_primitive(&self) -> Option<&PrimitiveType> {
        match self {
            Element::Primitive(p) => Some(p),
            Element::Struct(_) => None,
        }
    }

    /// Whether this element is the primitive `p`.
    pub fn is_primitive(&self, p: &PrimitiveType) -> bool {
        matches!(self, Element::Primitive(q) if q == p)
    }
}

impl From<PrimitiveType> for Element {
    fn from(p: PrimitiveType) -> Element {
        Element::Primitive(p)
    }
}

impl From<StructType> for Element {
    fn from(s: StructType) -> Element {
        Element::Struct(s)
    }
}
