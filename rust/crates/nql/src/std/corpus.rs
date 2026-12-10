//! Reading the catalogs of `rust/corpus/corpus.json`, as
//! `python/tools/export_corpus.py` writes them.
//!
//! A type is `{"element": E, "cardinality": [{"alignment": A, "optional": b}],
//! "optional": b}`, `E` being `{"primitive": name}` or
//! `{"struct": [{"name", "type"}]}`. An alignment is a string naming one
//! alignment within a catalog: two axes with the same string share it, and
//! its origin is the string without a trailing `#N`. A value is JSON read by
//! its type: a float is `{"float": x}` (or `"inf"`, `"-inf"`, `"nan"`), a
//! struct is an object whose fields are read in the type's order.

use std::collections::{BTreeMap, HashMap};

use serde_json::Value as Json;

use crate::plan::catalog::SchemaCatalog;
use crate::types::cardinality::{Alignment, Axis};
use crate::types::element::{Element, FieldDef, PrimitiveType, StructType};
use crate::types::ty::NqlType;
use crate::types::value::Value;

/// The catalogs of `corpus.json` (the text of the file), by name. Panics if
/// the text is not a corpus: it is a trusted file the repo writes.
pub fn load_catalogs(json: &str) -> BTreeMap<String, SchemaCatalog> {
    let corpus: Json = serde_json::from_str(json).expect("corpus.json is JSON");
    let catalogs = corpus["catalogs"]
        .as_object()
        .expect("corpus.json has catalogs");
    catalogs
        .iter()
        .map(|(name, entries)| (name.clone(), load_catalog(entries)))
        .collect()
}

/// One catalog, from the text of its `corpus.json` entry (an array of
/// `{"name", "type", "value"}`). Panics if the text is not one.
pub fn load_catalog_text(json: &str) -> SchemaCatalog {
    let entries: Json = serde_json::from_str(json).expect("a catalog is JSON");
    load_catalog(&entries)
}

/// One catalog: its entries in order, with one `Alignment` per distinct
/// alignment string.
fn load_catalog(entries: &Json) -> SchemaCatalog {
    let mut alignments: HashMap<String, Alignment> = HashMap::new();
    let mut catalog = SchemaCatalog::new();
    for entry in entries.as_array().expect("a catalog is an array") {
        let name = entry["name"].as_str().expect("an entry has a name");
        let ty = read_type(&entry["type"], &mut alignments);
        let value = read_value(&entry["value"], &ty, 0);
        catalog.register(name, ty, value);
    }
    catalog
}

/// The path of an alignment string: without a trailing `#N`.
fn alignment_path(name: &str) -> &str {
    match name.rsplit_once('#') {
        Some((path, count)) if !count.is_empty() && count.bytes().all(|b| b.is_ascii_digit()) => {
            path
        }
        _ => name,
    }
}

fn read_type(json: &Json, alignments: &mut HashMap<String, Alignment>) -> NqlType {
    let element = &json["element"];
    let element = if let Some(name) = element.get("primitive") {
        Element::Primitive(PrimitiveType::new(
            name.as_str().expect("a primitive has a name"),
        ))
    } else {
        let fields = element["struct"].as_array().expect("a struct has fields");
        Element::Struct(StructType::new(
            fields
                .iter()
                .map(|field| FieldDef {
                    name: field["name"]
                        .as_str()
                        .expect("a field has a name")
                        .to_string(),
                    ty: read_type(&field["type"], alignments),
                })
                .collect(),
        ))
    };
    let cardinality = json["cardinality"]
        .as_array()
        .expect("a type has a cardinality")
        .iter()
        .map(|axis| {
            let name = axis["alignment"]
                .as_str()
                .expect("an axis has an alignment");
            let alignment = alignments
                .entry(name.to_string())
                .or_insert_with(|| Alignment::catalog(alignment_path(name)))
                .clone();
            Axis::new(
                alignment,
                axis["optional"]
                    .as_bool()
                    .expect("an axis is optional or not"),
            )
        })
        .collect();
    NqlType::new(
        element,
        cardinality,
        json["optional"]
            .as_bool()
            .expect("a type is optional or not"),
    )
}

/// The value `json` has at `level` of `ty`: a list for each axis from
/// `level` on, then the element.
fn read_value(json: &Json, ty: &NqlType, level: usize) -> Value {
    if json.is_null() {
        return Value::Null;
    }
    if level < ty.cardinality.len() {
        let items = json.as_array().expect("a list is a JSON array");
        return Value::List(
            items
                .iter()
                .map(|item| read_value(item, ty, level + 1))
                .collect(),
        );
    }
    match &ty.element {
        Element::Struct(struct_type) => {
            let object = json.as_object().expect("a struct is a JSON object");
            assert!(
                object.len() == struct_type.fields.len(),
                "a struct has the fields of its type"
            );
            Value::Struct(
                struct_type
                    .fields
                    .iter()
                    .map(|field| {
                        let field_json = object
                            .get(&field.name)
                            .unwrap_or_else(|| panic!("a struct has field {:?}", field.name));
                        read_value(field_json, &field.ty, 0)
                    })
                    .collect(),
            )
        }
        Element::Primitive(primitive) => read_scalar(json, primitive.name()),
    }
}

fn read_scalar(json: &Json, primitive: &str) -> Value {
    match primitive {
        "int" => Value::Int(json.as_i64().expect("an int is a JSON integer in range")),
        "float" => {
            let number = &json["float"];
            Value::Float(match number.as_str() {
                Some("inf") => f64::INFINITY,
                Some("-inf") => f64::NEG_INFINITY,
                Some("nan") => f64::NAN,
                Some(other) => panic!("a float is not {other:?}"),
                None => number.as_f64().expect("a float is a JSON number"),
            })
        }
        "bool" => Value::Bool(json.as_bool().expect("a bool is a JSON boolean")),
        "text" | "timestamp" => Value::Text(json.as_str().expect("a text is a JSON string").into()),
        other => panic!("no JSON form for primitive {other:?}"),
    }
}
