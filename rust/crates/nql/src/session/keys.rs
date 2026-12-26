//! Which fields of a result's rows name them: those a row's id is made of,
//! where the query carries them all through. A replica can then keep rows by
//! its own columns.

use crate::package::Names;
use crate::plan::node::{NodeId, NodeKind};
use crate::plan::ops::Operation;
use crate::types::element::Kind;

use super::Prepared;

/// The fields one after another that lead to a value within a row.
type Path = Vec<String>;

impl Prepared {
    /// The fields of a row of the result that make up its id, in the id's
    /// order. None where the rows are not named by fields of their own.
    pub(super) fn row_key(&self) -> Option<Vec<String>> {
        if !matches!(self.ty().kind, Kind::List(_)) {
            return None;
        }
        let paths = self.key_paths(self.built.root)?;
        paths
            .into_iter()
            .map(|path| match <[String; 1]>::try_from(path) {
                Ok([field]) => Some(field),
                Err(_) => None,
            })
            .collect()
    }

    /// Where, in each row of the list `node` gives, the parts of its id are.
    fn key_paths(&self, node: NodeId) -> Option<Vec<Path>> {
        let plan = &self.built.plan;
        match plan.kind(node) {
            NodeKind::Scan { key, .. } => {
                let feed = self.catalog.get_source(key)?.reader.feed()?;
                match feed.names {
                    Names::Fields(fields) => Some(fields.into_iter().map(|f| vec![f]).collect()),
                    Names::Given | Names::Whole => None,
                }
            }
            NodeKind::Filter { input, .. } => self.key_paths(*input),
            NodeKind::Apply {
                operation: Operation::Sort { .. } | Operation::Slice { .. },
                arguments,
                ..
            } => self.key_paths(*arguments.first()?),
            NodeKind::GroupBy { key, .. } => {
                let NodeKind::Struct { fields } = plan.kind(*key) else {
                    return None;
                };
                let path = |(name, _): &(String, NodeId)| vec!["key".to_string(), name.clone()];
                Some(fields.iter().map(path).collect())
            }
            NodeKind::Projection {
                value, depth: 1, ..
            } => self.key_paths(*value),
            NodeKind::Struct { fields } => self.carried(fields),
            _ => None,
        }
    }

    /// Where a struct built from the fields of other rows has all the parts of
    /// their ids.
    fn carried(&self, fields: &[(String, NodeId)]) -> Option<Vec<Path>> {
        let accesses: Vec<(&String, NodeId, Path)> = fields
            .iter()
            .map(|(name, value)| {
                let (rows, path) = self.access(*value);
                (name, rows, path)
            })
            .filter(|(_, _, path)| !path.is_empty())
            .collect();
        let rows_of_each = accesses.iter().map(|(_, rows, _)| *rows);
        rows_of_each.into_iter().find_map(|rows| {
            let parts = self.key_paths(rows)?;
            let carried = parts.iter().map(|part| {
                accesses.iter().find_map(|(name, of, path)| {
                    let rest = part.strip_prefix(path.as_slice())?;
                    let mut found = vec![(*name).clone()];
                    found.extend_from_slice(rest);
                    (*of == rows).then_some(found)
                })
            });
            carried.collect()
        })
    }

    /// The node `value` reads its fields of, and the fields read in turn.
    fn access(&self, value: NodeId) -> (NodeId, Path) {
        match self.built.plan.kind(value) {
            NodeKind::FieldAccess {
                producer,
                field_name,
            } => {
                let (rows, mut path) = self.access(*producer);
                path.push(field_name.clone());
                (rows, path)
            }
            _ => (value, Path::new()),
        }
    }
}
