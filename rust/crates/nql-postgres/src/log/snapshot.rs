//! The rows there are, read in one snapshot, some at a time.

use nql::package::prelude::*;
use nql::package::BATCH_ROWS;
use nql_sql::located;
use postgres::Client;

use super::position::{parse_lsn, Window};
use super::table::{self, Followed};
use crate::message;
use crate::read::query;

pub struct Snapshot {
    /// Its tables as they are within it.
    pub tables: Vec<Followed>,
    pub window: Window,
    /// The table being read, and whether its cursor is open.
    at: usize,
    open: bool,
}

fn failed(error: postgres::Error) -> PackageError {
    PackageError::new(message(error)).while_("reading the first rows")
}

impl Snapshot {
    /// Begins a transaction on `client` that sees one state of `wanted`, which
    /// lasts until all rows are read.
    pub fn begin(
        client: &mut Client,
        schema: &[nql_sql::Table],
        wanted: &[Wanted],
    ) -> Result<Snapshot> {
        let found: Vec<(&nql_sql::Table, &Wanted)> = wanted
            .iter()
            .filter_map(|w| Some((schema.iter().find(|t| t.name == w.table)?, w)))
            .collect();
        let names: Vec<String> = found
            .iter()
            .map(|(t, _)| table::qualified(t.namespace.as_deref().unwrap_or("public"), &t.name))
            .collect();
        client
            .batch_execute("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .map_err(failed)?;
        // Locked before the first query: truncating a table is not seen by
        // snapshots.
        if !names.is_empty() {
            let lock = format!("LOCK TABLE {} IN ACCESS SHARE MODE", names.join(", "));
            client.batch_execute(&lock).map_err(failed)?;
        }
        let row = client
            .query_one(
                "SELECT pg_current_snapshot()::text, pg_current_wal_insert_lsn()::text",
                &[],
            )
            .map_err(failed)?;
        let window = Window {
            snapshot: row.get(0),
            until: parse_lsn(&row.get::<_, String>(1))
                .ok_or_else(|| PackageError::new("an lsn"))?,
        };
        let tables = found
            .iter()
            .map(|(t, w)| table::describe(client, t, w))
            .collect::<Result<_>>()?;
        Ok(Snapshot {
            tables,
            window,
            at: 0,
            open: false,
        })
    }

    /// The next rows, with their table's place; None when all are given.
    pub fn next(&mut self, client: &mut Client) -> Result<Option<(usize, Vec<RowChange>)>> {
        while let Some(table) = self.tables.get(self.at) {
            if !self.open {
                let columns: Vec<&str> = table.columns.iter().map(|c| c.select.as_str()).collect();
                let declare = format!(
                    "DECLARE nq_rows NO SCROLL CURSOR FOR SELECT {} FROM {}",
                    columns.join(", "),
                    table.full_name()
                );
                client.batch_execute(&declare).map_err(failed)?;
                self.open = true;
            }
            let fetch = format!("FETCH {BATCH_ROWS} FROM nq_rows");
            let mut rows = query(client, &fetch, &[], table.columns.len())?;
            // An error value says where it is, as in a read.
            for row in &mut rows {
                for (value, column) in row.iter_mut().zip(&table.columns) {
                    let place = || format!("{}.{}", table.name, column.name);
                    *value = located(std::mem::replace(value, Value::Null), &place);
                }
            }
            let index = self.at;
            if rows.len() < BATCH_ROWS {
                client.batch_execute("CLOSE nq_rows").map_err(failed)?;
                self.open = false;
                self.at += 1;
            }
            if !rows.is_empty() {
                let rows = rows
                    .into_iter()
                    .map(|row| RowChange::Insert(Value::Struct(row)));
                return Ok(Some((index, rows.collect())));
            }
        }
        client.batch_execute("COMMIT").map_err(failed)?;
        Ok(None)
    }
}
