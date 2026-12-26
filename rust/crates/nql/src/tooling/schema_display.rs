//! Describes types as trees for display, such as the playground's schema
//! panel (Python's `tooling/schema_display.py`).

use serde_json::{Map, Value as Json};

use crate::plan::catalog::SchemaCatalog;
use crate::plan::format::TypeFormatter;
use crate::types::element::Kind;
use crate::types::ty::{cardinality_of, element_kind, element_of, NqlType};
use crate::types::walk::{walk_type, Walker};

/// The registered entries' types, in registration order, as a JSON list of
/// `describe_type` trees named by their entries.
pub fn describe_schema(catalog: &SchemaCatalog) -> Json {
    let mut type_formatter = TypeFormatter::new();
    Json::Array(
        catalog
            .names()
            .iter()
            .map(|name| {
                let ty = catalog
                    .get_type(name)
                    .expect("a registered name has a type");
                describe_type(name, ty, &mut type_formatter)
            })
            .collect(),
    )
}

/// `ty` as a tree `{name, type, optional, axes, fields?}`, naming alignments
/// with `type_formatter` so names agree with other output from the same
/// formatter. A field's type does not include its struct's list levels, so every
/// axis of its cardinality is one level of list over its parent.
pub fn describe_type(name: &str, ty: &NqlType, type_formatter: &mut TypeFormatter) -> Json {
    let mut tree = walk_type(ty, &mut DescribeWalker(type_formatter));
    let mut named = Map::new();
    named.insert("name".to_string(), Json::String(name.to_string()));
    named.append(&mut tree);
    Json::Object(named)
}

struct DescribeWalker<'a>(&'a mut TypeFormatter);

impl Walker<Map<String, Json>> for DescribeWalker<'_> {
    // Names the alignments outermost first, before the fields'.
    fn enter(&mut self, ty: &NqlType) {
        self.0.alignment_names(&cardinality_of(ty));
    }

    fn leave(&mut self, ty: &NqlType, fields: Vec<Map<String, Json>>) -> Map<String, Json> {
        let cardinality = cardinality_of(ty);
        let names = self.0.alignment_names(&cardinality);
        let axes: Vec<Json> = names
            .into_iter()
            .zip(&cardinality)
            .map(|(alignment, axis)| {
                let mut entry = Map::new();
                entry.insert("alignment".to_string(), Json::String(alignment));
                entry.insert("optional".to_string(), Json::Bool(axis.optional));
                Json::Object(entry)
            })
            .collect();
        let mut out = Map::new();
        let optional = element_of(ty).optional;
        match element_kind(ty) {
            Kind::Primitive(primitive) => {
                out.insert(
                    "type".to_string(),
                    Json::String(primitive.name().to_string()),
                );
                out.insert("optional".to_string(), Json::Bool(optional));
                out.insert("axes".to_string(), Json::Array(axes));
            }
            Kind::List(_) => unreachable!("an element is not a list"),
            Kind::Struct(struct_type) => {
                out.insert("type".to_string(), Json::String("struct".to_string()));
                out.insert("optional".to_string(), Json::Bool(optional));
                out.insert("axes".to_string(), Json::Array(axes));
                let described: Vec<Json> = struct_type
                    .fields
                    .iter()
                    .zip(fields)
                    .map(|(field, mut described)| {
                        let mut entry = Map::new();
                        entry.insert("name".to_string(), Json::String(field.name.clone()));
                        entry.append(&mut described);
                        Json::Object(entry)
                    })
                    .collect();
                out.insert("fields".to_string(), Json::Array(described));
            }
        }
        out
    }
}
