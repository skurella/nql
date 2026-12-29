//! The types the tests of this module build, on primitives they name
//! themselves.

use crate::types::alignment::{Alignment, Origin};
use crate::types::cardinality::Axis;
use crate::types::nql_type::{
    CatalogPrimitive, FieldDef, Kind, NqlType, PrimitiveType, StructType,
};

/// An axis of a new alignment, whose lists are not optional.
pub fn axis() -> Axis {
    Axis {
        alignment: Alignment::new(Origin::CatalogEntry("table".to_string())),
        optional: false,
    }
}

/// An axis of a new alignment, whose lists may be null.
pub fn optional_axis() -> Axis {
    Axis {
        alignment: axis().alignment,
        optional: true,
    }
}

/// The primitive `name`, not optional.
pub fn primitive(name: &str) -> NqlType {
    NqlType {
        kind: Kind::Primitive(PrimitiveType::Catalog(CatalogPrimitive::new(name))),
        optional: false,
    }
}

/// An int that is not optional.
pub fn int() -> NqlType {
    primitive("int")
}

/// A struct of `fields`, not optional.
pub fn struct_of(fields: &[(&str, NqlType)]) -> NqlType {
    let fields = fields
        .iter()
        .map(|(name, field_type)| FieldDef {
            name: name.to_string(),
            field_type: field_type.clone(),
        })
        .collect();
    NqlType {
        kind: Kind::Struct(StructType { fields }),
        optional: false,
    }
}

/// `nql_type` with its outermost level optional.
pub fn optional(nql_type: NqlType) -> NqlType {
    NqlType {
        kind: nql_type.kind,
        optional: true,
    }
}
