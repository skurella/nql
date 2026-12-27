//! Following the tables of a database: one log for all of them, over a logical
//! replication slot read with plain SQL.
//!
//! Without a position it makes the slot first, then reads the rows in one
//! snapshot, then gives the transactions after the slot's start, leaving out
//! those the snapshot holds. A permanent slot is confirmed up to what
//! `stored` says; a temporary one, which no later run can read, at once.

mod commits;
mod pgoutput;
mod position;
mod setup;
mod snapshot;
mod table;
mod text;

use std::sync::Arc;

use nql::package::prelude::*;

use crate::message;
use position::Position;

/// The log of one opened database.
pub struct PgLog {
    pub url: String,
    pub tables: Vec<nql_sql::Table>,
    /// The permanent slot the source names.
    pub slot: Option<String>,
    pub publication: Option<String>,
    /// The name the database was opened as.
    pub source: String,
}

/// The longest name Postgres keeps.
const NAME: usize = 63;

/// The slot of `reader`, a view, of a source: `base`, the slot the source
/// names or `nq_` and the source's name, and the view's name. Of nq's own
/// names, so that it is made anew where a run did not get as far as a position.
fn reader_slot(base: &str, reader: &str) -> String {
    let own = match base.starts_with("nq_") {
        true => base.to_string(),
        false => format!("nq_{base}"),
    };
    let whole = format!("{own}_{reader}");
    let mut name: String = whole
        .chars()
        .map(|c| match c.to_ascii_lowercase() {
            c @ ('a'..='z' | '0'..='9' | '_') => c,
            _ => '_',
        })
        .collect();
    // One that had to be changed is told apart by a hash of what it was.
    if name != whole || name.len() > NAME {
        let hash = whole.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
            (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
        });
        name.truncate(NAME - 9);
        name = format!("{name}_{hash:08x}");
    }
    name
}

impl Log for PgLog {
    fn open(&self, tables: &[Wanted], from: Option<&Value>, run: &Run) -> Result<Box<dyn Commits>> {
        let from = from.map(Position::parse).transpose()?;
        if from.is_some() && self.slot.is_none() {
            return Err(PackageError::new(
                "going on from a position needs a permanent slot: give the source the option \
                 `slot`",
            ));
        }
        let mut client = crate::connect(&self.url)?;
        let failed = |e| PackageError::new(message(e));
        setup::check_wal_level(&mut client)?;
        client.batch_execute(text::SETTINGS).map_err(failed)?;

        // What can be followed, before anything is made.
        let described = tables
            .iter()
            .map(|wanted| {
                let table = self.tables.iter().find(|t| t.name == wanted.table);
                let table = table
                    .ok_or_else(|| PackageError::new(format!("no table '{}'", wanted.table)))?;
                table::describe(&mut client, table, wanted)
            })
            .collect::<Result<Vec<_>>>()?;
        let publication = setup::publication(
            &mut client,
            self.publication.as_deref(),
            &described,
            from.is_none(),
        )?;

        // The slot, and where to read on from.
        let (slot, temporary, start) = match (&self.slot, &from) {
            (Some(name), Some(from)) => {
                setup::old_slot(&mut client, name, from.lsn)?;
                (name.clone(), false, from.clone())
            }
            (Some(name), None) => {
                let lsn = setup::new_slot(&mut client, name)?;
                (name.clone(), false, Position { lsn, window: None })
            }
            (None, _) => {
                let (name, lsn) = setup::temporary_slot(&mut client)?;
                (name, true, Position { lsn, window: None })
            }
        };
        let stream = commits::Stream::new(slot, temporary, publication, start);
        let snapshot = match from {
            Some(_) => None,
            None => Some(snapshot::Snapshot::begin(
                &mut client,
                &self.tables,
                tables,
            )?),
        };
        Ok(Box::new(commits::PgCommits::new(
            client, described, stream, snapshot, run,
        )))
    }

    fn for_reader(&self, reader: &str, keeps: bool) -> Option<Arc<dyn Log>> {
        // A reader that does not go on needs no slot that stays.
        let slot = keeps.then(|| {
            let base = self.slot.clone();
            let base = base.unwrap_or_else(|| format!("nq_{}", self.source));
            reader_slot(&base, reader)
        });
        Some(Arc::new(PgLog {
            url: self.url.clone(),
            tables: self.tables.clone(),
            slot,
            publication: self.publication.clone(),
            source: self.source.clone(),
        }))
    }

    fn holds(&self) -> Option<String> {
        self.slot.clone()
    }

    fn left(&self) -> Result<Vec<(String, String)>> {
        let mut client = crate::connect(&self.url)?;
        let found = client
            .query(
                "SELECT slot_name::text FROM pg_replication_slots \
                 WHERE slot_name LIKE 'nq\\_%' AND NOT temporary AND NOT active \
                 AND database = current_database() ORDER BY slot_name",
                &[],
            )
            .map_err(|e| PackageError::new(message(e)))?;
        Ok(found
            .into_iter()
            .map(|row| {
                let name: String = row.get(0);
                let drop = format!("SELECT pg_drop_replication_slot('{name}')");
                (name, drop)
            })
            .collect())
    }

    fn behind(&self, _tables: &[Wanted], from: &Value) -> Result<Option<String>> {
        let at = position::format_lsn(Position::parse(from)?.lsn);
        let mut client = crate::connect(&self.url)?;
        let bytes: i64 = client
            .query_one(
                "SELECT greatest(pg_wal_lsn_diff(pg_current_wal_lsn(), $1::text::pg_lsn), \
                 0)::bigint",
                &[&at],
            )
            .map_err(|e| PackageError::new(message(e)))?
            .get(0);
        Ok(Some(format!("{bytes} bytes of the server's WAL")))
    }

    fn describe(&self) -> String {
        let slot = match &self.slot {
            Some(slot) => format!("slot {slot}"),
            None => "a temporary slot".to_string(),
        };
        format!("the changes of Postgres tables, by {slot}")
    }
}
