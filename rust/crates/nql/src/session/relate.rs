//! Relations between sources that the sources do not declare.

use std::collections::HashSet;
use std::sync::Arc;

use super::error::{session_error, Error};
use crate::package::{optional, Batch, Batches, Key, LinkDef, Links, Reader, Request, Run, Source};
use crate::plan::catalog::SchemaCatalog;
use crate::types::cardinality::Alignment;
use crate::types::element::{Kind, StructType};
use crate::types::ty::{element_of, list_depth, NqlType};
use crate::types::value::Value;

/// The record type of a catalog's `path`: its struct under any list levels,
/// reached from a source through fields and links.
fn at_path(catalog: &SchemaCatalog, path: &[&str]) -> Option<NqlType> {
    let mut ty = catalog.get_type(path.first()?)?.clone();
    for name in &path[1..] {
        let record = element_of(&ty).kind.as_struct()?.clone();
        ty = match record.field(name) {
            Some(field) => field.ty.clone(),
            None => record.link(name)?.ty.clone(),
        };
    }
    Some(ty)
}

/// The struct types named `name` that `ty` leads to.
fn named(ty: &NqlType, name: &str, seen: &mut HashSet<usize>, found: &mut Vec<StructType>) {
    let Kind::Struct(record) = &element_of(ty).kind else {
        return;
    };
    if let Some(links) = &record.links {
        if !seen.insert(Arc::as_ptr(links) as usize) {
            return;
        }
    }
    if record.name.as_deref() == Some(name) {
        found.push(record.clone());
    }
    for field in &record.fields {
        named(&field.ty, name, seen, found);
    }
    for link in record.links.iter().flat_map(|links| links.all()) {
        named(&link.ty, name, seen, found);
    }
}

/// `ty` with links given to the struct at `path`, through stored fields.
fn with_links(ty: &NqlType, path: &[&str]) -> Option<NqlType> {
    let kind = match &ty.kind {
        Kind::List(list) => {
            let item = with_links(&list.item, path)?;
            return Some(NqlType::list(list.alignment.clone(), item, ty.optional));
        }
        Kind::Struct(record) => match path.split_first() {
            None => {
                let mut record = record.clone();
                record.links = Some(Arc::new(Links::default()));
                record
            }
            Some((first, rest)) => {
                let mut fields = record.fields.clone();
                let field = fields.iter_mut().find(|f| f.name == *first)?;
                field.ty = with_links(&field.ty, rest)?;
                record.with_fields(fields)
            }
        },
        Kind::Primitive(_) => return None,
    };
    Some(NqlType::new(kind, ty.optional))
}

/// The struct that `from` names: a path such as `shop.orders`, or a record's
/// name, `commit` or `repo.commit`. It has links to add to.
fn record_at(catalog: &mut SchemaCatalog, from: &str) -> Result<StructType, Error> {
    let path: Vec<&str> = from.split('.').collect();
    if let Some(ty) = at_path(catalog, &path) {
        let Kind::Struct(record) = &element_of(&ty).kind else {
            return Err(session_error(format!("{from} is not a struct")));
        };
        if record.links.is_some() {
            return Ok(record.clone());
        }
        // A plain struct of a source: give it links, in a new source type.
        let mut source = catalog
            .get_source(path[0])
            .expect("the path's source")
            .clone();
        source.ty = with_links(&source.ty, &path[1..])
            .ok_or_else(|| session_error(format!("{from} cannot have links")))?;
        catalog.register_source(path[0], source);
        return record_at(catalog, from);
    }
    let (sources, name) = match path.as_slice() {
        [name] => (catalog.names().to_vec(), *name),
        [source, name] => (vec![source.to_string()], *name),
        _ => return Err(session_error(format!("no record {from:?}"))),
    };
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    for source in &sources {
        if let Some(ty) = catalog.get_type(source) {
            named(ty, name, &mut seen, &mut found);
        }
    }
    let mut found = found.into_iter().filter(|r| r.links.is_some());
    match (found.next(), found.next()) {
        (Some(record), None) => Ok(record),
        (None, _) => Err(session_error(format!("no record {from:?}"))),
        _ => Err(session_error(format!("several records are named {from:?}"))),
    }
}

/// Reads a source that is a stored field of another's one struct.
struct FieldReader {
    source: Source,
    index: usize,
}

impl Reader for FieldReader {
    fn read(
        &self,
        _keys: &[Key],
        _request: &Request,
        run: &Run,
    ) -> crate::package::Result<Batches> {
        let rows = self
            .source
            .reader
            .read(&[Vec::new()], &Request::default(), run)?
            .collect_rows()?;
        Ok(match rows.into_iter().next() {
            Some(Value::Struct(mut fields)) => Batches::of_value(fields.swap_remove(self.index)),
            _ => Batches::new(std::iter::empty::<crate::package::Result<Batch>>()),
        })
    }

    fn describe(&self, request: &Request) -> String {
        self.source.reader.describe(request)
    }
}

/// The list of rows that `to` names: a source, or a table of one.
fn target_at(catalog: &SchemaCatalog, to: &str) -> Result<Source, Error> {
    let not_a_list = || session_error(format!("{to} is not a list of rows to relate to"));
    let mut path = to.split('.');
    let first = path.next().expect("split gives a part");
    let mut source = catalog
        .get_source(first)
        .cloned()
        .ok_or_else(|| session_error(format!("no source {first:?}")))?;
    for name in path {
        let Kind::Struct(record) = &source.ty.kind else {
            return Err(not_a_list());
        };
        source = match (record.field_index(name), record.link(name)) {
            (Some(index), _) => Source {
                ty: record.fields[index].ty.clone(),
                reader: Arc::new(FieldReader {
                    source: source.clone(),
                    index,
                }),
            },
            // A table that is a link of its database, on no field.
            (None, Some(link)) if link.on.is_empty() && link.to.is_empty() => Source {
                ty: link.ty.clone(),
                reader: link.reader.clone(),
            },
            _ => return Err(not_a_list()),
        };
    }
    if list_depth(&source.ty) != 1 {
        return Err(not_a_list());
    }
    Ok(source)
}

/// Adds the link `name` to the record `from`: the rows of `to` whose fields
/// equal the record's, pair by pair of `on`; all of them as a list, or for
/// `one` the first, null where there is none.
pub(super) fn relate(
    catalog: &mut SchemaCatalog,
    from: &str,
    name: &str,
    to: &str,
    on: &[(&str, &str)],
    one: bool,
) -> Result<(), Error> {
    let target = target_at(catalog, to)?;
    let Kind::Struct(row) = &element_of(&target.ty).kind else {
        return Err(session_error(format!("{to} is not a list of structs")));
    };
    if let Some((_, field)) = on.iter().find(|(_, field)| !row.has_field(field)) {
        return Err(session_error(format!("{to} has no field {field:?}")));
    }
    let record = record_at(catalog, from)?;
    if record.has_field(name) {
        return Err(session_error(format!("{from} has a field {name:?}")));
    }
    if let Some((field, _)) = on.iter().find(|(field, _)| !record.has_field(field)) {
        return Err(session_error(format!("{from} has no field {field:?}")));
    }
    let links = record.links.as_ref().expect("a record with links");
    let row_type = element_of(&target.ty).clone();
    let ty = match one {
        true => optional(row_type),
        false => NqlType::list(Alignment::catalog(to), row_type, false),
    };
    links.add(LinkDef {
        name: name.to_string(),
        ty,
        on: on.iter().map(|(own, _)| own.to_string()).collect(),
        to: on.iter().map(|(_, other)| other.to_string()).collect(),
        reader: target.reader,
    });
    Ok(())
}
