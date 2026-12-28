//! The default type catalog (`python/nql/types/default_catalog.py`): `int`,
//! `float`, `text` and `timestamp`, and `int -> float` declared implicit.

use crate::plan::catalog::{Conversion, TypeCatalog, check_type_catalog};
use crate::syntax::literal_text::LiteralForm;
use crate::types::nql_type::{CatalogPrimitive, Kind, NqlType, PrimitiveType};
use crate::types::value::{Representation, Scalar};

pub fn int() -> PrimitiveType {
    PrimitiveType::from_name("int")
}

pub fn float() -> PrimitiveType {
    PrimitiveType::from_name("float")
}

pub fn text() -> PrimitiveType {
    PrimitiveType::from_name("text")
}

pub fn timestamp() -> PrimitiveType {
    PrimitiveType::from_name("timestamp")
}

/// The nearest float (round half to even), as Python's `float(int)`.
fn int_to_float(value: &Scalar) -> Result<Scalar, String> {
    match value {
        Scalar::Int(n) => Ok(Scalar::Float(*n as f64)),
        other => panic!("int -> float of {other:?}"),
    }
}

/// `3` is an `int`, `3.0` a `float` and `"three"` a `text`, each with the
/// value the parser read. A timestamp is held as a text.
#[derive(Debug)]
pub struct DefaultTypeCatalog {
    primitives: Vec<CatalogPrimitive>,
    conversions: Vec<Conversion>,
}

impl DefaultTypeCatalog {
    pub fn new() -> DefaultTypeCatalog {
        let primitives = ["int", "float", "text", "timestamp"].map(CatalogPrimitive::new);
        let catalog = DefaultTypeCatalog {
            primitives: primitives.to_vec(),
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
    fn primitives(&self) -> &[CatalogPrimitive] {
        &self.primitives
    }

    fn conversions(&self) -> &[Conversion] {
        &self.conversions
    }

    fn literal(&self, form: LiteralForm, value: &Scalar) -> (NqlType, Scalar) {
        let primitive = match form {
            LiteralForm::Int => int(),
            LiteralForm::Float => float(),
            LiteralForm::Text => text(),
            LiteralForm::Bool => panic!("a bool literal is the language's, not the catalog's"),
        };
        let nql_type = NqlType {
            kind: Kind::Primitive(primitive),
            optional: false,
        };
        (nql_type, value.clone())
    }

    fn representation(&self, primitive: &CatalogPrimitive) -> Representation {
        match primitive.name() {
            "int" => Representation::Int,
            "float" => Representation::Float,
            "text" => Representation::Text,
            "timestamp" => Representation::Text,
            other => panic!("'{other}' is not a primitive of the default catalog"),
        }
    }
}

/// The default type catalog.
pub fn type_catalog() -> DefaultTypeCatalog {
    DefaultTypeCatalog::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stdlib::tests_data::INT_TO_FLOAT;

    #[test]
    fn the_default_catalog_declares_four_primitives_and_one_implicit_conversion() {
        let types = type_catalog();

        let names: Vec<&str> = types.primitives().iter().map(|p| p.name()).collect();
        let representations: Vec<Representation> = types
            .primitives()
            .iter()
            .map(|p| types.representation(p))
            .collect();

        assert_eq!(names, ["int", "float", "text", "timestamp"]);
        assert_eq!(
            representations,
            [
                Representation::Int,
                Representation::Float,
                Representation::Text,
                Representation::Text,
            ]
        );
        assert_eq!(types.conversions().len(), 1);
        assert!(types.conversion(&int(), &float()).unwrap().implicit);
        assert!(types.conversion(&float(), &int()).is_none());
        assert!(types.conversion(&int(), &text()).is_none());
    }

    #[test]
    fn each_literal_form_has_its_type_and_the_value_the_parser_read() {
        let types = type_catalog();
        let cases = [
            (LiteralForm::Int, Scalar::Int(3), int()),
            (LiteralForm::Float, Scalar::Float(3.0), float()),
            (LiteralForm::Text, Scalar::Text("a".into()), text()),
        ];

        for (form, value, primitive) in cases {
            let (nql_type, read) = types.literal(form, &value);

            assert_eq!(nql_type.kind, Kind::Primitive(primitive));
            assert!(!nql_type.optional);
            assert_eq!(read, value);
        }
    }

    #[test]
    fn an_int_converts_to_the_nearest_float() {
        let conversion = type_catalog().conversion(&int(), &float()).unwrap();

        for (n, expected) in INT_TO_FLOAT {
            let converted = (conversion.apply)(&Scalar::Int(*n));

            let expected = Scalar::Float(f64::from_bits(*expected));
            assert_eq!(converted, Ok(expected), "float({n})");
        }
    }
}
