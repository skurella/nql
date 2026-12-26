//! What an NQL type is: a primitive, a struct or a list (`Kind`).

use std::sync::Arc;

use super::cardinality::Alignment;
use super::ty::NqlType;

/// A primitive type: `bool` or `type`, which the language declares, or one a
/// type catalog declares. Two primitives are the same exactly when their names
/// are. Opaque: read it through its methods.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PrimitiveType(Arc<str>);

/// The names of the primitives the language declares.
pub const BOOL_NAME: &str = "bool";
pub const TYPE_NAME: &str = "type";

/// Names no type catalog may declare.
pub const RESERVED_NAMES: [&str; 4] = [BOOL_NAME, TYPE_NAME, "struct", "list"];

impl PrimitiveType {
    pub fn new(name: &str) -> PrimitiveType {
        PrimitiveType(Arc::from(name))
    }

    /// The `bool` primitive (Python's `BOOL`).
    pub fn bool() -> PrimitiveType {
        PrimitiveType::new(BOOL_NAME)
    }

    /// The `type` primitive (Python's `TYPE`): a value of it is a type.
    pub fn type_() -> PrimitiveType {
        PrimitiveType::new(TYPE_NAME)
    }

    pub fn name(&self) -> &str {
        &self.0
    }

    pub fn is_bool(&self) -> bool {
        &*self.0 == BOOL_NAME
    }

    pub fn is_type(&self) -> bool {
        &*self.0 == TYPE_NAME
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

/// A list: the alignment of its lists (docs/implementation/alignments.md), and
/// the type of each item it holds.
#[derive(Clone, Debug, PartialEq)]
pub struct ListType {
    pub alignment: Alignment,
    pub item: Box<NqlType>,
}

impl ListType {
    pub fn new(alignment: Alignment, item: NqlType) -> ListType {
        ListType {
            alignment,
            item: Box::new(item),
        }
    }
}

/// What a type is, apart from whether it may be null.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Primitive(PrimitiveType),
    Struct(StructType),
    List(ListType),
}

impl Kind {
    pub fn primitive(name: &str) -> Kind {
        Kind::Primitive(PrimitiveType::new(name))
    }

    pub fn bool() -> Kind {
        Kind::Primitive(PrimitiveType::bool())
    }

    pub fn as_struct(&self) -> Option<&StructType> {
        match self {
            Kind::Struct(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_primitive(&self) -> Option<&PrimitiveType> {
        match self {
            Kind::Primitive(p) => Some(p),
            _ => None,
        }
    }

    pub fn as_list(&self) -> Option<&ListType> {
        match self {
            Kind::List(l) => Some(l),
            _ => None,
        }
    }

    /// Whether this is the primitive `p`.
    pub fn is_primitive(&self, p: &PrimitiveType) -> bool {
        self.as_primitive() == Some(p)
    }
}

impl From<PrimitiveType> for Kind {
    fn from(p: PrimitiveType) -> Kind {
        Kind::Primitive(p)
    }
}

impl From<StructType> for Kind {
    fn from(s: StructType) -> Kind {
        Kind::Struct(s)
    }
}
