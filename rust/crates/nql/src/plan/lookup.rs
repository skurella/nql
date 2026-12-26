//! The `Lookup` node: `list[field = key and …]` inside a context, where the
//! list is the same in every row and each key is a value per row. It gives each
//! row the elements whose fields equal its keys, found by key rather than by
//! testing each element against each row. Only `optimize` makes it, from a
//! `Filter`, and it gives what that filter gives, errors included.

use std::sync::Arc;

use crate::package::{LinkDef, Request};
use crate::plan::catalog::Conversion;
use crate::plan::node::NodeId;
use crate::types::element::PrimitiveType;
use crate::types::ty::NqlType;

/// Where the elements are: one list, whatever the row.
#[derive(Clone, Debug)]
pub enum LookupList {
    /// A node whose value is the list.
    Node(NodeId),
    /// A source, not read whole unless it has to be.
    Scan { key: String },
    /// A link, on no field, of the one struct `producer`.
    Link {
        producer: NodeId,
        link: Arc<LinkDef>,
    },
}

/// A cast of a compared value, to `target`: a null where that has no `?` is an
/// error value, as under the filter.
#[derive(Clone, Debug)]
pub struct Converting {
    pub conversion: Conversion,
    pub target: NqlType,
}

/// One condition: the element's `field` equals the row's `value`.
#[derive(Clone, Debug)]
pub struct LookupKey {
    pub field: String,
    /// What the condition converts the field's value by before comparing.
    pub field_conversions: Vec<Converting>,
    /// The key's node, one value per row of the first `depth` axes of the
    /// context, and what converts it.
    pub value: NodeId,
    pub depth: usize,
    /// The fields read from each of those values, by name and position, as
    /// `c.id` reads one of what `c` binds.
    pub path: Vec<(String, usize)>,
    pub value_conversions: Vec<Converting>,
    /// The type of the key as the condition compares it.
    pub ty: PrimitiveType,
    /// Whether the condition names the field first, which decides whose error
    /// it gives where both sides are errors.
    pub field_first: bool,
    /// Whether it is written with `?? false`, so that a null makes it false.
    pub null_false: bool,
}

#[derive(Clone, Debug)]
pub struct Lookup {
    pub list: LookupList,
    /// A node whose first `context` axes are the rows looked up for.
    pub rows: NodeId,
    pub context: usize,
    pub keys: Vec<LookupKey>,
    /// Whether the list's reader is asked for the rows of the keys.
    pub by_key: bool,
    /// What it is asked besides, where it is.
    pub request: Request,
}

impl Lookup {
    /// `edit` on each node it reads.
    pub(crate) fn for_each_child(&mut self, edit: &mut dyn FnMut(&mut NodeId)) {
        match &mut self.list {
            LookupList::Node(node) => edit(node),
            LookupList::Scan { .. } => {}
            LookupList::Link { producer, .. } => edit(producer),
        }
        edit(&mut self.rows);
        self.keys.iter_mut().for_each(|key| edit(&mut key.value));
    }

    /// The nodes it reads: each with the name of its role.
    pub fn children(&self) -> Vec<(&'static str, NodeId)> {
        let list = match &self.list {
            LookupList::Node(node) => Some(("input", *node)),
            LookupList::Scan { .. } => None,
            LookupList::Link { producer, .. } => Some(("producer", *producer)),
        };
        list.into_iter()
            .chain([("rows", self.rows)])
            .chain(self.keys.iter().map(|key| ("key", key.value)))
            .collect()
    }
}
