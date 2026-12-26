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
        let failed = |e| PackageError(message(e));
        setup::check_wal_level(&mut client)?;
        client.batch_execute(text::SETTINGS).map_err(failed)?;

        // What can be followed, before anything is made.
        let described = tables
            .iter()
            .map(|wanted| {
                let table = self.tables.iter().find(|t| t.name == wanted.table);
                let table =
                    table.ok_or_else(|| PackageError(format!("no table '{}'", wanted.table)))?;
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

    fn describe(&self) -> String {
        let slot = match &self.slot {
            Some(slot) => format!("slot {slot}"),
            None => "a temporary slot".to_string(),
        };
        format!("the changes of Postgres tables, by {slot}")
    }
}
