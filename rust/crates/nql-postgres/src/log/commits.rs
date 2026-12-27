//! The commits of an open log: the first rows, then the transactions of the
//! slot.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

use nql::package::prelude::*;
use nql::types::time::Timestamp;
use postgres::Client;

use super::pgoutput::{decode, Message, Relation};
use super::position::{format_lsn, parse_lsn, Position};
use super::snapshot::Snapshot;
use super::table::Followed;
use crate::message;

/// How long a wait goes on before the run is asked whether it is cancelled.
const SLICE: Duration = Duration::from_millis(10);
/// About how many messages one read of the slot takes; it ends with a
/// transaction.
const CHANGES: usize = 10_000;
/// How far the server's log may run ahead of an idle table before the position
/// moves, so that the server may drop what is behind it.
const IDLE_BYTES: u64 = 16 << 20;

fn failed(error: postgres::Error) -> PackageError {
    PackageError::new(message(error)).while_("reading the changes")
}

/// The reading of a slot.
pub struct Stream {
    slot: String,
    temporary: bool,
    publication: String,
    /// What has been taken from the slot.
    position: Position,
    /// What the slot is confirmed to.
    confirmed: u64,
    /// The transactions read that end after that, whether taken now or before:
    /// the messages of each, by where it ends. A read of the slot begins with
    /// them again.
    unconfirmed: BTreeMap<u64, usize>,
    /// Where the server's log was to go on when it had run far ahead of an
    /// idle position: a place between two records.
    boundary: Option<u64>,
    /// Up to where the server's log has been read.
    seen: u64,
    /// Whether the last read of the slot stopped short of its end.
    more: bool,
    /// The tables as the latest messages describe them.
    relations: HashMap<u32, Relation>,
    /// The relations that have been found to be as expected.
    checked: HashSet<u32>,
    /// Transactions read and not yet given.
    ready: VecDeque<(Commit, u64)>,
}

impl Stream {
    pub fn new(slot: String, temporary: bool, publication: String, from: Position) -> Stream {
        Stream {
            slot,
            temporary,
            publication,
            confirmed: 0,
            seen: 0,
            more: false,
            position: from,
            unconfirmed: BTreeMap::new(),
            boundary: None,
            relations: HashMap::new(),
            checked: HashSet::new(),
            ready: VecDeque::new(),
        }
    }

    /// Reads the next transactions of the slot, the server's log being flushed
    /// to `flushed`.
    fn read(&mut self, client: &mut Client, tables: &[Followed], flushed: u64) -> Result<()> {
        let again: usize = self.unconfirmed.values().sum();
        let limit = i32::try_from(again + CHANGES).unwrap_or(i32::MAX);
        let slot = &self.slot;
        let rows = client
            .query(
                "SELECT data FROM pg_logical_slot_peek_binary_changes($1, NULL, $2, \
                 'proto_version', '1', 'publication_names', $3)",
                &[slot, &limit, &nql_sql::quote(&self.publication)],
            )
            .map_err(failed)?;
        self.more = rows.len() >= limit as usize;

        // The transactions after those already taken.
        let mut open: Option<Open> = None;
        for row in &rows {
            let data: &[u8] = row.get(0);
            let decoded =
                decode(data).ok_or_else(|| PackageError::new("a change that cannot be read"))?;
            if let Some(open) = &mut open {
                open.messages += 1;
            }
            match decoded {
                Message::Begin { lsn, time, xid } => {
                    // Past the snapshot, nothing later can be in it.
                    if self
                        .position
                        .window
                        .as_ref()
                        .is_some_and(|w| lsn >= w.until)
                    {
                        self.position.window = None;
                    }
                    // Taken before, or in the first rows.
                    let taken = lsn < self.position.lsn;
                    let held = taken || self.position.window.as_ref().is_some_and(|w| w.holds(xid));
                    open = Some(Open {
                        time,
                        held,
                        messages: 1,
                        changes: Vec::new(),
                    });
                }
                Message::Relation(relation) => {
                    self.checked.remove(&relation.oid);
                    self.relations.insert(relation.oid, relation);
                }
                Message::Commit { end } => {
                    let Some(done) = open.take() else {
                        continue;
                    };
                    // Counted also where it was taken before, so that the next
                    // read gets past it.
                    if end > self.confirmed {
                        self.unconfirmed.insert(end, done.messages);
                    }
                    if end <= self.position.lsn {
                        continue;
                    }
                    self.position.lsn = end;
                    if done.changes.is_empty() {
                        continue;
                    }
                    let commit = Commit {
                        changes: done.changes,
                        position: Some(self.position.value()),
                        time: Some(Timestamp::from_micros(done.time)),
                        caught_up: false,
                        ended: false,
                    };
                    self.ready.push_back((commit, end));
                }
                change => {
                    let Some(open) = &mut open else {
                        continue;
                    };
                    if !open.held {
                        self.change(tables, change, &mut open.changes)?;
                    }
                }
            }
        }
        if !self.more {
            self.seen = flushed;
        }
        Ok(())
    }

    /// Moves an idle position on where the server's log has run far ahead with
    /// nothing for these tables. It moves to where the log was to go on at
    /// some time, once that is flushed and read: the flushed place itself may
    /// be within a commit's record.
    fn skip_idle(&mut self, flushed: u64, inserted: u64) {
        let behind = |lsn: u64, from: u64| lsn.saturating_sub(from) > IDLE_BYTES;
        if self.boundary.is_none() && behind(inserted, self.position.lsn) {
            self.boundary = Some(inserted);
        }
        let read = |boundary: &u64| !self.more && flushed >= *boundary;
        let Some(boundary) = self.boundary.filter(read) else {
            return;
        };
        self.boundary = None;
        let window = self.position.window.as_ref();
        let in_window = window.is_some_and(|w| boundary < w.until);
        if behind(boundary, self.position.lsn) && !in_window {
            self.position = Position {
                lsn: boundary,
                window: None,
            };
        }
    }

    /// The place of the table `oid` among the wanted ones, checked against its
    /// latest description; None for a table that is not wanted.
    fn table(&mut self, tables: &[Followed], oid: u32) -> Result<Option<usize>> {
        let relation = self.relations.get(&oid);
        let Some(place) = tables.iter().position(|t| t.oid == oid) else {
            // A table of the same name made anew.
            let again = relation.and_then(|r| {
                tables
                    .iter()
                    .find(|t| (&t.schema, &t.name) == (&r.schema, &r.name))
            });
            return match again {
                Some(table) => Err(PackageError::new(format!(
                    "the schema of table {} changed: it was dropped and made again",
                    table.full_name()
                ))),
                None => Ok(None),
            };
        };
        if !self.checked.contains(&oid) {
            let relation =
                relation.ok_or_else(|| PackageError::new("a change of a table not described"))?;
            tables[place].check(relation)?;
            self.checked.insert(oid);
        }
        Ok(Some(place))
    }

    fn change(
        &mut self,
        tables: &[Followed],
        message: Message,
        out: &mut Vec<(usize, TableChange)>,
    ) -> Result<()> {
        let mut rows = |place: usize, rows: Vec<RowChange>| match out.last_mut() {
            Some((last, TableChange::Rows(held))) if *last == place => held.extend(rows),
            _ => out.push((place, TableChange::Rows(rows))),
        };
        match message {
            Message::Insert { oid, new } => {
                if let Some(place) = self.table(tables, oid)? {
                    rows(place, vec![tables[place].insert(&new)?]);
                }
            }
            Message::Update { oid, old, new } => {
                if let Some(place) = self.table(tables, oid)? {
                    rows(place, tables[place].update(old.as_ref(), &new)?);
                }
            }
            Message::Delete { oid, old } => {
                if let Some(place) = self.table(tables, oid)? {
                    rows(place, vec![tables[place].delete(&old)?]);
                }
            }
            Message::Truncate { oids } => {
                for oid in oids {
                    if let Some(place) = self.table(tables, oid)? {
                        out.push((place, TableChange::Clear));
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Tells the server that all up to `lsn` may be forgotten.
    fn confirm(&mut self, client: &mut Client, lsn: u64) -> Result<()> {
        if lsn <= self.confirmed {
            return Ok(());
        }
        // The slot may be there already, which the server takes as an error.
        client
            .execute(
                "SELECT pg_replication_slot_advance(slot_name, $2::text::pg_lsn) \
                 FROM pg_replication_slots \
                 WHERE slot_name = $1 AND confirmed_flush_lsn < $2::text::pg_lsn",
                &[&self.slot, &format_lsn(lsn)],
            )
            .map_err(failed)?;
        self.confirmed = lsn;
        self.unconfirmed = self.unconfirmed.split_off(&(lsn + 1));
        Ok(())
    }
}

/// A transaction being read.
struct Open {
    time: i64,
    /// Whether the first rows hold it.
    held: bool,
    messages: usize,
    changes: Vec<(usize, TableChange)>,
}

pub struct PgCommits {
    client: Client,
    tables: Vec<Followed>,
    stream: Stream,
    snapshot: Option<Snapshot>,
    run: Run,
}

impl PgCommits {
    pub fn new(
        client: Client,
        tables: Vec<Followed>,
        mut stream: Stream,
        snapshot: Option<Snapshot>,
        run: &Run,
    ) -> PgCommits {
        // The tables are as the snapshot's transaction saw them.
        let tables = match &snapshot {
            Some(snapshot) => {
                stream.position.window = Some(snapshot.window.clone());
                snapshot.tables.clone()
            }
            None => tables,
        };
        PgCommits {
            client,
            tables,
            stream,
            snapshot,
            run: run.clone(),
        }
    }

    fn commit(
        changes: Vec<(usize, TableChange)>,
        position: Option<Value>,
        caught_up: bool,
    ) -> Commit {
        Commit {
            changes,
            position,
            time: None,
            caught_up,
            ended: false,
        }
    }

    /// Where the server's log is flushed to, and where it goes on.
    fn server_log(&mut self) -> Result<(u64, u64)> {
        let row = self
            .client
            .query_one(
                "SELECT pg_current_wal_flush_lsn()::text, pg_current_wal_insert_lsn()::text",
                &[],
            )
            .map_err(failed)?;
        let lsn = |i| parse_lsn(&row.get::<_, String>(i));
        lsn(0)
            .zip(lsn(1))
            .ok_or_else(|| PackageError::new("an lsn"))
    }
}

impl Commits for PgCommits {
    fn next(&mut self, wait: Duration) -> Result<Commit> {
        if self.run.is_cancelled() {
            return Err(PackageError::cancelled());
        }
        if let Some(snapshot) = &mut self.snapshot {
            return Ok(match snapshot.next(&mut self.client)? {
                Some((place, rows)) => {
                    let changes = vec![(place, TableChange::Rows(rows))];
                    Self::commit(changes, None, false)
                }
                None => {
                    self.snapshot = None;
                    let position = self.stream.position.value();
                    Self::commit(Vec::new(), Some(position), false)
                }
            });
        }
        let until = Instant::now() + wait;
        let mut pause = Duration::from_millis(1);
        loop {
            if self.run.is_cancelled() {
                return Err(PackageError::cancelled());
            }
            if let Some((mut commit, end)) = self.stream.ready.pop_front() {
                commit.caught_up = self.stream.ready.is_empty() && !self.stream.more;
                // Once for all of a read: each time costs as much as a read.
                if self.stream.temporary && self.stream.ready.is_empty() {
                    self.stream.confirm(&mut self.client, end)?;
                }
                return Ok(commit);
            }
            let (flushed, inserted) = self.server_log()?;
            if flushed > self.stream.seen {
                self.stream.read(&mut self.client, &self.tables, flushed)?;
                self.stream.skip_idle(flushed, inserted);
                if self.stream.temporary && self.stream.ready.is_empty() {
                    let lsn = self.stream.position.lsn;
                    self.stream.confirm(&mut self.client, lsn)?;
                }
                // A read that stopped short is followed by a longer one, however
                // little time there is: what it held may all have been taken.
                if self.stream.more || !self.stream.ready.is_empty() {
                    continue;
                }
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                let position = self.stream.position.value();
                return Ok(Self::commit(Vec::new(), Some(position), true));
            }
            std::thread::sleep(left.min(pause));
            pause = (pause * 2).min(SLICE);
        }
    }

    fn stored(&mut self, position: &Value) -> Result<()> {
        // A temporary slot is confirmed as it is read, and a position of the
        // first rows' time says where the slot may be too.
        if self.stream.temporary || self.snapshot.is_some() {
            return Ok(());
        }
        let lsn = Position::parse(position)?.lsn;
        self.stream.confirm(&mut self.client, lsn)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_idle_position_moves_to_a_place_between_records() {
        let from = Position {
            lsn: 100,
            window: None,
        };
        let mut stream = Stream::new(String::new(), true, String::new(), from);
        let far = 100 + 2 * IDLE_BYTES;
        // Flushed to within a record that ends at `far`.
        stream.skip_idle(far - 10, far);
        assert_eq!(stream.position.lsn, 100);
        // The log goes on; the position moves to where it was to go on then.
        stream.skip_idle(far + 10, far + 20);
        assert_eq!(stream.position.lsn, far);
        // Not before a read has come to the end.
        stream.more = true;
        stream.skip_idle(2 * far, 2 * far);
        assert_eq!(stream.position.lsn, far);
    }
}
