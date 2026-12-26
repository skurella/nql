//! What the values of a `dynamic` source hold: the fields seen in its first
//! rows, for `nq schema` and completion.

use nql::package::prelude::*;
use nql::package::{Source, BATCH_ROWS};
use nql::plan::dynamic::is_dynamic;
use nql::syntax::names::quoted;

use crate::failure::Result;

/// How many rows are looked at.
const ROWS: usize = 1000;

#[derive(Clone, Debug, Default)]
pub struct Shape {
    /// How often a value was seen here.
    pub seen: u64,
    pub null: u64,
    /// The kinds of scalars seen, in the order first seen.
    pub scalars: Vec<&'static str>,
    pub items: Option<Box<Shape>>,
    pub fields: Vec<(String, Shape)>,
    /// How often an object was seen here.
    pub objects: u64,
}

impl Shape {
    pub fn add(&mut self, value: &Value) {
        self.seen += 1;
        let scalar = match value {
            Value::Null => {
                self.null += 1;
                return;
            }
            Value::List(values) => {
                let items = self.items.get_or_insert_with(Box::default);
                values.iter().for_each(|v| items.add(v));
                return;
            }
            Value::Object(object) => {
                self.objects += 1;
                for (key, value) in object.iter() {
                    let at = self.fields.iter().position(|(k, _)| k == key);
                    let at = at.unwrap_or_else(|| {
                        self.fields.push((key.to_string(), Shape::default()));
                        self.fields.len() - 1
                    });
                    self.fields[at].1.add(value);
                }
                return;
            }
            Value::Bool(_) => "bool",
            Value::Int(_) => "int",
            Value::Float(_) | Value::Decimal(_) => "float",
            Value::Text(_) => "text",
            _ => "value",
        };
        if !self.scalars.contains(&scalar) {
            self.scalars.push(scalar);
        }
    }

    /// The fields an element has, of an object or of a list of them.
    pub fn element(&self) -> &Shape {
        match &self.items {
            Some(items) => items.element(),
            None => self,
        }
    }

    /// `int | text`, `list({sku, qty})?`.
    pub fn describe(&self) -> String {
        let mut kinds: Vec<String> = self.scalars.iter().map(|s| s.to_string()).collect();
        if let Some(items) = &self.items {
            kinds.push(match items.seen {
                0 => "list()".to_string(),
                _ => format!("list({})", items.describe()),
            });
        }
        if self.objects > 0 {
            let fields: Vec<String> = self
                .fields
                .iter()
                .map(|(name, shape)| {
                    let optional = if shape.seen < self.objects { "?" } else { "" };
                    format!("{}{optional}", quoted(name))
                })
                .collect();
            kinds.push(format!("{{{}}}", fields.join(", ")));
        }
        if kinds.is_empty() {
            return "null".to_string();
        }
        let optional = if self.null > 0 { "?" } else { "" };
        let joined = kinds.join(" | ");
        match kinds.len() {
            1 => format!("{joined}{optional}"),
            _ if self.null > 0 => format!("{joined} | null"),
            _ => joined,
        }
    }
}

/// The shape of a source's first rows, and how many were read; None where its
/// type says what it holds.
pub fn sample(source: &Source) -> Result<Option<(Shape, usize)>> {
    if !is_dynamic(&source.ty) {
        return Ok(None);
    }
    let mut shape = Shape::default();
    let mut rows = 0;
    let batches = source
        .reader
        .read(&[Vec::new()], &Request::default(), &Run::new())?;
    for batch in batches {
        for row in batch?.rows().iter().take(ROWS.min(BATCH_ROWS) - rows) {
            shape.add(row);
            rows += 1;
        }
        if rows >= ROWS.min(BATCH_ROWS) {
            break;
        }
    }
    Ok(Some((shape, rows)))
}
