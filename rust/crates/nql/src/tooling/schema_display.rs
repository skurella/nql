//! Describes types as trees for display, such as the playground's schema
//! panel (Python's `tooling/schema_display.py`).

use serde_json::{Map, Value as Json, json};

use crate::plan::catalog::SchemaCatalog;
use crate::types::nql_type::{ElementKind, NqlType};
use crate::types::type_text::TypeFormatter;

/// The registered entries' types, in registration order: a list of
/// [`describe_type`] trees named by their entries.
pub fn describe_schema(catalog: &SchemaCatalog) -> Json {
    let mut type_formatter = TypeFormatter::default();
    let entries = catalog.names().iter().map(|name| {
        let nql_type = catalog
            .get_type(name)
            .expect("a registered name has a type");
        describe_type(name, nql_type, &mut type_formatter)
    });
    Json::Array(entries.collect())
}

/// `nql_type` as a tree `{name, type, optional, axes, fields?}`, naming
/// alignments with `type_formatter` so names agree with other output from the
/// same formatter. A field's type does not include its struct's list levels,
/// so every axis of its cardinality is one level of list over its parent.
pub fn describe_type(name: &str, nql_type: &NqlType, type_formatter: &mut TypeFormatter) -> Json {
    // The type's own alignments are named outermost first, before the fields'.
    let cardinality = nql_type.cardinality();
    let names = type_formatter.alignment_names(&cardinality);
    let axes: Vec<Json> = names
        .into_iter()
        .zip(&cardinality)
        .map(|(alignment, axis)| json!({"alignment": alignment, "optional": axis.optional}))
        .collect();

    // The element: a primitive's name, or `struct` with its fields' trees.
    let (type_name, fields) = match nql_type.element_kind() {
        ElementKind::Primitive(primitive) => (primitive.name(), None),
        ElementKind::Struct(struct_type) => {
            let fields = struct_type.fields.iter();
            let described = fields
                .map(|field| describe_type(&field.name, &field.field_type, type_formatter))
                .collect();
            ("struct", Some(Json::Array(described)))
        }
    };

    let mut tree = Map::new();
    tree.insert("name".to_string(), Json::from(name));
    tree.insert("type".to_string(), Json::from(type_name));
    tree.insert(
        "optional".to_string(),
        Json::from(nql_type.element().optional),
    );
    tree.insert("axes".to_string(), Json::Array(axes));
    if let Some(fields) = fields {
        tree.insert("fields".to_string(), fields);
    }
    Json::Object(tree)
}
