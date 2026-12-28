//! The schema catalog (the names a query reads, with their types and values)
//! and the type catalog (the primitives, their conversions and the literals).

use std::collections::{HashMap, HashSet};

use crate::syntax::literal_text::LiteralForm;
use crate::types::nql_type::{CatalogPrimitive, ElementKind, NqlType, PrimitiveType};
use crate::types::value::{Representation, Scalar, Value};

/// A conversion's implementation: converts one value that is present and not
/// an error value; `Err` gives an error value.
pub type ConversionKernel = fn(&Scalar) -> Result<Scalar, String>;

/// The declaration that a value of `source` can become a value of `target`.
/// `implicit` says whether the LQP builder may insert it as an implicit cast;
/// otherwise only an explicit cast uses it.
#[derive(Clone, Debug)]
pub struct Conversion {
    pub source: PrimitiveType,
    pub target: PrimitiveType,
    pub implicit: bool,
    pub apply: ConversionKernel,
}

impl Conversion {
    /// A conversion between two different primitives.
    pub fn new(
        source: PrimitiveType,
        target: PrimitiveType,
        implicit: bool,
        apply: ConversionKernel,
    ) -> Conversion {
        assert!(
            source != target,
            "a conversion of {} to itself",
            source.name()
        );
        Conversion {
            source,
            target,
            implicit,
            apply,
        }
    }
}

/// The primitives a query's values can have besides `bool` and `type`, the
/// conversions between primitives, and the type and value of each literal
/// form: `3`, `3.0` (also `.5`, `1e3`) and `"three"`. Each type catalog says
/// by `literal` what its literals are.
pub trait TypeCatalog: Send + Sync {
    fn primitives(&self) -> &[CatalogPrimitive];

    fn conversions(&self) -> &[Conversion];

    /// The type and value of a literal written in `form` (`Int`, `Float` or
    /// `Text`; a `bool` literal is the language's), whose value the parser
    /// read.
    fn literal(&self, form: LiteralForm, value: &Scalar) -> (NqlType, Scalar);

    /// How the values of `primitive`, one of [`TypeCatalog::primitives`], are
    /// held.
    fn representation(&self, primitive: &CatalogPrimitive) -> Representation;

    /// The conversion declared from `source` to `target`, implicit or not.
    fn conversion(&self, source: &PrimitiveType, target: &PrimitiveType) -> Option<Conversion> {
        let mut conversions = self.conversions().iter();
        conversions
            .find(|c| c.source == *source && c.target == *target)
            .cloned()
    }

    /// The conversion declared implicit from `source` to `target`: None also
    /// where either is a struct, since conversions are between primitives.
    fn implicit_conversion(
        &self,
        source: ElementKind<'_>,
        target: ElementKind<'_>,
    ) -> Option<Conversion> {
        let (ElementKind::Primitive(source), ElementKind::Primitive(target)) = (source, target)
        else {
            return None;
        };
        self.conversion(source, target).filter(|c| c.implicit)
    }
}

/// The checks of a type catalog's construction (Python's `__post_init__`): no
/// primitive is declared twice, and each conversion is between declared
/// primitives (`bool` included) and declared once. That no primitive has a
/// reserved name, [`CatalogPrimitive::new`] checks.
pub fn check_type_catalog(catalog: &dyn TypeCatalog) {
    let names: Vec<&str> = catalog.primitives().iter().map(|p| p.name()).collect();
    let unique: HashSet<&str> = names.iter().copied().collect();
    assert!(
        names.len() == unique.len(),
        "a primitive is declared twice: {names:?}"
    );

    // The language declares `bool` itself; no conversion takes `type`.
    let declared = |primitive: &PrimitiveType| match primitive {
        PrimitiveType::Bool => true,
        PrimitiveType::Type => false,
        PrimitiveType::Catalog(primitive) => unique.contains(primitive.name()),
    };
    let mut pairs = HashSet::new();
    for conversion in catalog.conversions() {
        for end in [&conversion.source, &conversion.target] {
            assert!(
                declared(end),
                "conversion end {} is not declared",
                end.name()
            );
        }
        let pair = (&conversion.source, &conversion.target);
        assert!(pairs.insert(pair), "a conversion is declared twice");
    }
}

/// The names the query can read, each with its type and value, in
/// registration order.
#[derive(Clone, Debug, Default)]
pub struct SchemaCatalog {
    names: Vec<String>,
    entries: HashMap<String, (NqlType, Value)>,
}

impl SchemaCatalog {
    pub fn new() -> SchemaCatalog {
        SchemaCatalog::default()
    }

    /// Registers `name`; registering a name again replaces its entry and
    /// keeps its position.
    pub fn register(&mut self, name: &str, nql_type: NqlType, value: Value) {
        let entry = (nql_type, value);
        if self.entries.insert(name.to_string(), entry).is_none() {
            self.names.push(name.to_string());
        }
    }

    pub fn contains(&self, name: &str) -> bool {
        self.entries.contains_key(name)
    }

    pub fn get_type(&self, name: &str) -> Option<&NqlType> {
        self.entries.get(name).map(|(nql_type, _)| nql_type)
    }

    pub fn get_value(&self, name: &str) -> Option<&Value> {
        self.entries.get(name).map(|(_, value)| value)
    }

    /// The registered entry names, in registration order.
    pub fn names(&self) -> &[String] {
        &self.names
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::test_support::{TestTypes, int_type, prim, text_type};

    /// A type catalog of these primitives and conversions.
    struct Declared(Vec<CatalogPrimitive>, Vec<Conversion>);

    impl TypeCatalog for Declared {
        fn primitives(&self) -> &[CatalogPrimitive] {
            &self.0
        }

        fn conversions(&self) -> &[Conversion] {
            &self.1
        }

        fn literal(&self, _: LiteralForm, value: &Scalar) -> (NqlType, Scalar) {
            (int_type(), value.clone())
        }

        fn representation(&self, _: &CatalogPrimitive) -> Representation {
            Representation::Int
        }
    }

    fn conversion(source: &str, target: &str) -> Conversion {
        Conversion::new(prim(source), prim(target), true, |v| Ok(v.clone()))
    }

    fn primitives(names: &[&str]) -> Vec<CatalogPrimitive> {
        names
            .iter()
            .map(|name| CatalogPrimitive::new(name))
            .collect()
    }

    #[test]
    fn a_valid_type_catalog_passes_its_checks() {
        check_type_catalog(&TestTypes::new());
        check_type_catalog(&Declared(
            primitives(&["int"]),
            vec![conversion("int", "bool")],
        ));
    }

    #[test]
    #[should_panic(expected = "a primitive is declared twice")]
    fn a_primitive_is_declared_once() {
        check_type_catalog(&Declared(primitives(&["int", "int"]), vec![]));
    }

    #[test]
    #[should_panic(expected = "conversion end float is not declared")]
    fn a_conversion_is_between_declared_primitives() {
        check_type_catalog(&Declared(
            primitives(&["int"]),
            vec![conversion("int", "float")],
        ));
    }

    #[test]
    #[should_panic(expected = "conversion end type is not declared")]
    fn a_conversion_does_not_take_the_type_of_types() {
        check_type_catalog(&Declared(
            primitives(&["int"]),
            vec![conversion("type", "int")],
        ));
    }

    #[test]
    #[should_panic(expected = "a conversion is declared twice")]
    fn a_conversion_is_declared_once() {
        check_type_catalog(&Declared(
            primitives(&["int", "float"]),
            vec![conversion("int", "float"), conversion("int", "float")],
        ));
    }

    #[test]
    #[should_panic(expected = "a conversion of int to itself")]
    fn a_conversion_is_between_two_primitives() {
        conversion("int", "int");
    }

    #[test]
    fn conversions_are_found_by_their_ends() {
        let types = TestTypes::new();
        let (int, text) = (int_type(), text_type());

        let declared = types.conversion(&prim("int"), &prim("float"));
        let implicit = {
            let float = prim("float");
            types.implicit_conversion(int.element_kind(), ElementKind::Primitive(&float))
        };

        assert!(declared.is_some());
        assert!(implicit.is_some());
        assert!(types.conversion(&prim("float"), &prim("int")).is_none());
        assert!(
            types
                .implicit_conversion(int.element_kind(), text.element_kind())
                .is_none()
        );
    }

    #[test]
    fn an_explicit_conversion_or_one_of_a_struct_is_not_implicit() {
        let explicit = Declared(
            primitives(&["int", "float"]),
            vec![Conversion::new(prim("int"), prim("float"), false, |v| {
                Ok(v.clone())
            })],
        );
        let empty = crate::plan::test_support::struct_of(&[]);
        let float = prim("float");

        let found =
            explicit.implicit_conversion(int_type().element_kind(), ElementKind::Primitive(&float));
        let of_struct = TestTypes::new()
            .implicit_conversion(empty.element_kind(), ElementKind::Primitive(&float));

        assert!(found.is_none());
        assert!(of_struct.is_none());
    }

    #[test]
    fn a_schema_catalog_keeps_registration_order() {
        let mut catalog = SchemaCatalog::new();
        catalog.register("b", int_type(), Value::Null);
        catalog.register("a", text_type(), Value::Null);
        catalog.register("b", text_type(), Scalar::Int(2).into());

        assert_eq!(catalog.names(), ["b", "a"]);
        assert!(catalog.contains("a"));
        assert!(!catalog.contains("c"));
        assert_eq!(catalog.get_type("b"), Some(&text_type()));
        assert_eq!(catalog.get_value("b"), Some(&Scalar::Int(2).into()));
        assert_eq!(catalog.get_type("c"), None);
        assert_eq!(catalog.get_value("c"), None);
    }
}
