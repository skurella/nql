//! Building the types of a source: records, their stored fields and their links.

use std::fmt;
use std::sync::{Arc, RwLock};

use super::{Reader, Source};
use crate::types::cardinality::Alignment;
use crate::types::element::{FieldDef, PrimitiveType, StructType};
use crate::types::ty::NqlType;

/// `ty` as a type that is not optional.
pub fn primitive(ty: &PrimitiveType) -> NqlType {
    NqlType::primitive(ty, false)
}

/// `T?`.
pub fn optional(ty: NqlType) -> NqlType {
    NqlType {
        kind: ty.kind,
        optional: true,
    }
}

/// `list(T)`.
pub fn list(item: NqlType) -> NqlType {
    NqlType::list(Alignment::catalog("list"), item, false)
}

pub fn field(name: &str, ty: NqlType) -> FieldDef {
    FieldDef::new(name, ty)
}

/// A field that is read only where a query names it.
pub struct LinkDef {
    pub name: String,
    pub ty: NqlType,
    /// The stored fields whose values are the key.
    pub on: Vec<String>,
    /// For a relational link, the fields of the target's rows that equal them, in
    /// the same order. Empty where `reader` was made for this link. Such a
    /// link means `target[to = on]`: a reader that takes keys is given each in
    /// its `to` field's type (no read for a key with no equal there), and
    /// where several values of that type equal one key, the pairs are found in
    /// memory.
    pub to: Vec<String>,
    pub reader: Arc<dyn Reader>,
}

impl fmt::Debug for LinkDef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LinkDef")
            .field("name", &self.name)
            .field("on", &self.on)
            .field("to", &self.to)
            .finish_non_exhaustive()
    }
}

/// The links of a struct type. Shared by the type's copies, and filled in after
/// the type is made, so that a type can link to itself. Never entered when types
/// are compared or walked.
///
/// Records that link to themselves or to each other hold each other, so they,
/// and the readers of their links, live as long as the program. A reader that
/// holds something to be closed, such as a connection, should hold it weakly
/// from such links, and strongly from a link that no cycle passes through (as
/// `nql-sql` does). A session's `relate` adds to the session's own copy of the
/// records, never to these.
#[derive(Default)]
pub struct Links(RwLock<Vec<Arc<LinkDef>>>);

impl Links {
    /// These links, for a struct that keeps some of a record's.
    pub(crate) fn of(links: Vec<Arc<LinkDef>>) -> Links {
        Links(RwLock::new(links))
    }

    pub fn all(&self) -> Vec<Arc<LinkDef>> {
        self.0.read().expect("links").clone()
    }

    pub fn get(&self, name: &str) -> Option<Arc<LinkDef>> {
        let links = self.0.read().expect("links");
        links.iter().find(|link| link.name == name).cloned()
    }

    /// Adds a link; one of the same name is replaced.
    pub fn add(&self, link: LinkDef) {
        let mut links = self.0.write().expect("links");
        links.retain(|existing| existing.name != link.name);
        links.push(Arc::new(link));
    }
}

impl fmt::Debug for Links {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let links = self.all();
        f.debug_list()
            .entries(links.iter().map(|l| &l.name))
            .finish()
    }
}

/// A struct type with a name and links, `commit`.
///
/// ```ignore
/// let commit = record("commit", vec![field("sha", text), field("summary", text)]);
/// commit.link("parents", list(commit.ty()), &["sha"], Parents(repository));
/// ```
#[derive(Clone, Debug)]
pub struct Record {
    ty: StructType,
    links: Arc<Links>,
}

/// A record named `name`, whose rows hold `fields` in this order.
pub fn record(name: &str, fields: Vec<FieldDef>) -> Record {
    let links = Arc::new(Links::default());
    Record {
        ty: StructType::named(name, fields, links.clone()),
        links,
    }
}

impl Record {
    pub fn ty(&self) -> NqlType {
        NqlType::new(self.ty.clone(), false)
    }

    pub fn links(&self) -> &Links {
        &self.links
    }

    /// A field `reader` computes: it is read with the values of the fields `on`
    /// as its key, and gives rows of `ty`: any number where `ty` is a list,
    /// otherwise one, or none where it is optional.
    pub fn link(&self, name: &str, ty: NqlType, on: &[&str], reader: impl Reader + 'static) {
        self.check_key(name, on);
        self.links.add(LinkDef {
            name: name.to_string(),
            ty,
            on: on.iter().map(|f| f.to_string()).collect(),
            to: Vec::new(),
            reader: Arc::new(reader),
        });
    }

    /// The rows of `target`, a list, whose fields `to` equal this record's
    /// fields `on`: `ty` is `target`'s type for all of them, or its element's,
    /// optional where there may be none, for the one there is.
    pub fn relate(&self, name: &str, ty: NqlType, target: &Source, on: &[(&str, &str)]) {
        let own: Vec<&str> = on.iter().map(|(own, _)| *own).collect();
        self.check_key(name, &own);
        self.links.add(LinkDef {
            name: name.to_string(),
            ty,
            on: own.iter().map(|f| f.to_string()).collect(),
            to: on.iter().map(|(_, other)| other.to_string()).collect(),
            reader: target.reader.clone(),
        });
    }

    fn check_key(&self, name: &str, on: &[&str]) {
        assert!(
            !self.ty.has_field(name),
            "link '{name}' has the name of a stored field"
        );
        for own in on {
            assert!(
                self.ty.has_field(own),
                "link '{name}' is on '{own}', which is not a stored field"
            );
        }
    }
}
