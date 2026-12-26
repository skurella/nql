//! What a session has, as text: each root name with its type, then each record
//! once, with its stored fields and its links.

use crate::syntax::names::quoted;
use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::sync::Arc;

use crate::types::element::{Kind, StructType};
use crate::types::ty::NqlType;

/// The roots of a session, and the records their types lead to.
#[derive(Clone, Debug, Default)]
pub struct Schema {
    /// Each root name with its type; a query that does not type gives its
    /// error.
    pub roots: Vec<(String, Result<NqlType, String>)>,
}

/// The records named so far: each prints once, under its label.
#[derive(Default)]
struct Records {
    labels: HashMap<usize, String>,
    taken: HashMap<String, usize>,
    queue: VecDeque<(String, StructType)>,
}

impl Records {
    fn label(&mut self, record: &StructType) -> Option<String> {
        let name = record.name.as_deref()?;
        let key = match &record.links {
            Some(links) => Arc::as_ptr(links) as usize,
            None => Arc::as_ptr(record.name.as_ref()?).cast::<u8>() as usize,
        };
        if let Some(label) = self.labels.get(&key) {
            return Some(label.clone());
        }
        let name = quoted(name);
        let count = self.taken.entry(name.to_string()).or_insert(0);
        *count += 1;
        let label = match count {
            1 => name.to_string(),
            n => format!("{name}#{n}"),
        };
        self.labels.insert(key, label.clone());
        self.queue.push_back((label.clone(), record.clone()));
        Some(label)
    }

    fn ty(&mut self, ty: &NqlType) -> String {
        let mut text = match &ty.kind {
            Kind::Primitive(p) => p.qualified_name().to_string(),
            Kind::List(list) => format!("list({})", self.ty(&list.item)),
            Kind::Struct(record) => match self.label(record) {
                Some(label) => label,
                None => self.members(record),
            },
        };
        if ty.optional {
            text.push('?');
        }
        text
    }

    /// `{ id: int, -> customer: customer }`.
    fn members(&mut self, record: &StructType) -> String {
        let mut members: Vec<String> = record
            .fields
            .iter()
            .map(|field| format!("{}: {}", quoted(&field.name), self.ty(&field.ty)))
            .collect();
        for link in record.links.iter().flat_map(|links| links.all()) {
            if record.link(&link.name).is_some() {
                members.push(format!("-> {}: {}", quoted(&link.name), self.ty(&link.ty)));
            }
        }
        match members.is_empty() {
            true => "{}".to_string(),
            false => format!("{{ {} }}", members.join(", ")),
        }
    }
}

impl fmt::Display for Schema {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut records = Records::default();
        for (name, ty) in &self.roots {
            let name = quoted(name);
            match ty {
                // One struct shows its members, its links one level down.
                Ok(NqlType {
                    kind: Kind::Struct(record),
                    optional: false,
                }) => writeln!(f, "{name}: {}", records.members(record))?,
                Ok(ty) => writeln!(f, "{name}: {}", records.ty(ty))?,
                Err(error) => writeln!(f, "{name}: (error: {error})")?,
            }
        }
        let mut first = true;
        while let Some((label, record)) = records.queue.pop_front() {
            if first {
                writeln!(f)?;
                first = false;
            }
            let members = records.members(&record);
            writeln!(f, "{label} {members}")?;
        }
        Ok(())
    }
}
