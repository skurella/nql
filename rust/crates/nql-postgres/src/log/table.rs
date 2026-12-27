//! One followed table: what the catalogs say of it, and its row changes from
//! the cells of a message.

use nql::package::prelude::*;
use nql::types::ty::NqlType;
use nql_sql::{located, quote};
use postgres::types::Type;
use postgres::Client;

use super::pgoutput::{Cell, Old, Relation};
use super::text;
use crate::message;

#[derive(Clone)]
pub struct Followed {
    pub oid: u32,
    pub schema: String,
    pub name: String,
    pub columns: Vec<Column>,
    /// The places of the primary key; none: the whole row names a row.
    pub key: Vec<usize>,
}

#[derive(Clone)]
pub struct Column {
    pub name: String,
    pub ty: NqlType,
    pub pg: Type,
    type_oid: u32,
    modifier: i32,
    /// Between the elements of its text, where it is an array.
    separator: u8,
    /// The expression a snapshot reads it with.
    pub select: String,
    /// Whether the rows are to hold its value.
    pub wanted: bool,
    /// Computed by the server from the others, which it does not send.
    generated: bool,
}

/// `"public"."orders"`.
pub fn qualified(schema: &str, name: &str) -> String {
    format!("{}.{}", quote(schema), quote(name))
}

fn failed(error: postgres::Error) -> PackageError {
    PackageError::new(message(error))
}

/// The table `table` as the server has it now, which fails where it cannot be
/// followed.
pub fn describe(client: &mut Client, table: &nql_sql::Table, wanted: &Wanted) -> Result<Followed> {
    let schema = table
        .namespace
        .clone()
        .unwrap_or_else(|| "public".to_string());
    let name = table.name.clone();
    let full = qualified(&schema, &name);
    let fail = |what: &str| PackageError::new(format!("table {full} {what}"));
    let found = client
        .query_opt(
            "SELECT c.oid, c.relkind::text, c.relhassubclass, c.relreplident::text, \
             c.relpersistence::text, \
             coalesce((SELECT i.indimmediate FROM pg_index i \
                       WHERE i.indrelid = c.oid AND i.indisprimary), false), \
             ARRAY(SELECT a.attname::text FROM pg_index i \
                   JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum = ANY(i.indkey) \
                   WHERE i.indrelid = c.oid AND i.indisreplident) \
             FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
             WHERE n.nspname = $1 AND c.relname = $2",
            &[&schema, &name],
        )
        .map_err(failed)?
        .ok_or_else(|| fail("is gone"))?;
    let oid: u32 = found.get(0);
    let kind: String = found.get(1);
    match kind.as_str() {
        "r" if found.get(2) => return Err(fail("has child tables, so it cannot be followed")),
        "r" | "p" => {}
        "v" | "m" => return Err(fail("is a view, whose changes cannot be followed")),
        _ => return Err(fail("is not a table whose changes can be followed")),
    }
    if found.get::<_, String>(4) != "p" {
        return Err(fail(
            "is unlogged or temporary, so its changes are not sent",
        ));
    }

    // Whether old rows are sent as far as naming them needs.
    let identity: String = found.get(3);
    let immediate: bool = found.get(5);
    let index: Vec<String> = found.get(6);
    let alter = format!("run ALTER TABLE {full} REPLICA IDENTITY FULL");
    let named = match identity.as_str() {
        "f" => true,
        "d" => !table.primary_key.is_empty() && immediate,
        "i" => !table.primary_key.is_empty() && table.primary_key.iter().all(|k| index.contains(k)),
        _ => false,
    };
    if !named {
        return Err(match table.primary_key.is_empty() {
            true => fail(&format!(
                "has no primary key, so to follow it the server must send whole old rows: {alter}"
            )),
            false => fail(&format!(
                "does not send the primary key of the rows it changes (its replica identity, \
                 or a deferrable key): {alter}"
            )),
        });
    }

    // The columns, with the types the server gives them.
    let attributes = client
        .query(
            "SELECT attname::text, atttypid, atttypmod, attgenerated::text, \
             coalesce((SELECT e.typdelim::text FROM pg_type t \
                       JOIN pg_type a ON a.oid = coalesce(nullif(t.typbasetype, 0), t.oid) \
                       JOIN pg_type e ON e.oid = a.typelem WHERE t.oid = atttypid), ',') \
             FROM pg_attribute \
             WHERE attrelid = $1 AND attnum > 0 AND NOT attisdropped ORDER BY attnum",
            &[&oid],
        )
        .map_err(failed)?;
    let names: Vec<String> = attributes.iter().map(|a| a.get(0)).collect();
    if !names.iter().eq(table.columns.iter().map(|c| &c.name)) {
        return Err(fail("has other columns than when it was opened"));
    }
    let key: Vec<usize> = table
        .primary_key
        .iter()
        .filter_map(|k| names.iter().position(|n| n == k))
        .collect();
    let list: Vec<String> = names.iter().map(|n| quote(n)).collect();
    let statement = client
        .prepare(&format!("SELECT {} FROM {full}", list.join(", ")))
        .map_err(failed)?;
    let mut columns = Vec::new();
    for (place, (column, attribute)) in table.columns.iter().zip(&attributes).enumerate() {
        // A row without a key is named by all of it.
        let used = wanted
            .fields
            .as_ref()
            .is_none_or(|f| f.contains(&column.name));
        let used = used || key.is_empty() || key.contains(&place);
        let generated = !attribute.get::<_, String>(3).is_empty();
        if used && generated {
            return Err(fail(&format!(
                "has the generated column '{}', whose changes are not sent",
                column.name
            )));
        }
        columns.push(Column {
            name: column.name.clone(),
            ty: column.ty.clone(),
            pg: statement.columns()[place].type_().clone(),
            type_oid: attribute.get(1),
            modifier: attribute.get(2),
            separator: attribute.get::<_, String>(4).bytes().next().unwrap_or(b','),
            select: match used {
                true => column.sql.select.replace("{}", &list[place]),
                false => "NULL".to_string(),
            },
            wanted: used,
            generated,
        });
    }
    Ok(Followed {
        oid,
        schema,
        name,
        columns,
        key,
    })
}

impl Followed {
    pub fn full_name(&self) -> String {
        qualified(&self.schema, &self.name)
    }

    /// An error where the messages' description of the table is not the one it
    /// was opened with.
    pub fn check(&self, relation: &Relation) -> Result<()> {
        let fail = |what: String| {
            PackageError::new(format!(
                "the schema of table {} changed: {what}",
                self.full_name()
            ))
        };
        if (&relation.schema, &relation.name) != (&self.schema, &self.name) {
            return Err(fail(format!(
                "it is now {}",
                qualified(&relation.schema, &relation.name)
            )));
        }
        let mut sent = relation.columns.iter();
        for column in self.columns.iter().filter(|c| !c.generated) {
            let name = &column.name;
            let Some(found) = sent.next() else {
                return Err(fail(format!("column '{name}' is gone")));
            };
            if found.name != *name {
                return Err(fail(format!(
                    "column '{name}' is gone or moved, and '{}' is in its place",
                    found.name
                )));
            }
            if (found.type_oid, found.modifier) != (column.type_oid, column.modifier) {
                return Err(fail(format!("column '{name}' has another type")));
            }
        }
        match sent.next() {
            Some(added) => Err(fail(format!("column '{}' was added", added.name))),
            None => Ok(()),
        }
    }

    pub fn insert(&self, cells: &[Cell]) -> Result<RowChange> {
        let (row, unsent) = self.row(cells, None, false)?;
        if let Some(&place) = unsent.first() {
            return Err(self.wrong(place, "was not sent with a new row"));
        }
        Ok(RowChange::Insert(Value::Struct(row)))
    }

    pub fn delete(&self, old: &Old) -> Result<RowChange> {
        Ok(RowChange::Delete(Value::Struct(self.old(old)?)))
    }

    /// A change of the key is a delete of the old row and an insert of the new
    /// one, unless the new one has values that were not sent.
    pub fn update(&self, old: Option<&Old>, new: &[Cell]) -> Result<Vec<RowChange>> {
        let before = old.map(|old| self.old(old)).transpose()?;
        let full = matches!(old, Some(Old::Full(_)));
        let known = before.as_deref().map(|row| (row, full));
        let (after, unchanged) = self.row(new, known, false)?;
        let moved = before.as_ref().is_some_and(|before| {
            // As written: 1.0 and 1.00 are two names.
            let name = |row: &[Value]| {
                let parts: Vec<&Value> = self.key.iter().map(|&k| &row[k]).collect();
                format!("{parts:?}")
            };
            !self.key.is_empty() && name(before) != name(&after)
        });
        if moved && unchanged.is_empty() {
            let delete = RowChange::Delete(Value::Struct(before.expect("a moved row")));
            return Ok(vec![delete, RowChange::Insert(Value::Struct(after))]);
        }
        // Old key columns alone name nothing unless the name changed.
        let before = before.filter(|_| full || moved);
        Ok(vec![RowChange::Update {
            before: before.map(Value::Struct),
            after: Value::Struct(after),
            unchanged,
        }])
    }

    fn old(&self, old: &Old) -> Result<Vec<Value>> {
        let (cells, key) = match old {
            Old::Key(cells) => (cells, true),
            Old::Full(cells) => (cells, false),
        };
        Ok(self.row(cells, None, key)?.0)
    }

    fn wrong(&self, place: usize, what: &str) -> PackageError {
        PackageError::new(format!(
            "table {}: column '{}' {what}",
            self.full_name(),
            self.columns[place].name
        ))
    }

    /// The row of `cells`, and the places of the wanted fields that were not
    /// sent and are not in `old` (the old row, and whether it is whole). In a
    /// row of the key alone the other cells are null.
    fn row(
        &self,
        cells: &[Cell],
        old: Option<(&[Value], bool)>,
        key_only: bool,
    ) -> Result<(Vec<Value>, Vec<usize>)> {
        let mut cells = cells.iter();
        let mut row = Vec::with_capacity(self.columns.len());
        let mut unsent = Vec::new();
        for (place, column) in self.columns.iter().enumerate() {
            let cell = match column.generated {
                true => &Cell::Null,
                false => cells
                    .next()
                    .ok_or_else(|| self.wrong(place, "is missing from a change"))?,
            };
            if !column.wanted {
                row.push(Value::Null);
                continue;
            }
            row.push(match cell {
                Cell::Text(bytes) => {
                    let value = text::value(&column.pg, &column.ty, column.separator, bytes);
                    located(value, &|| format!("{}.{}", self.name, column.name))
                }
                Cell::Null => {
                    let required = !column.ty.optional && !key_only;
                    if required {
                        return Err(self.wrong(place, "is now null: its schema changed"));
                    }
                    Value::Null
                }
                Cell::Unchanged => match old {
                    Some((old, true)) => old[place].clone(),
                    Some((old, false)) if self.key.contains(&place) => old[place].clone(),
                    _ => {
                        unsent.push(place);
                        Value::Null
                    }
                },
            });
        }
        Ok((row, unsent))
    }
}
