//! Following tables and keeping what the changes say, strictly: a change that
//! does not fit what is held fails.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use nql::change::Key as Id;
use nql::package::prelude::*;
use nql::package::testing::read;
use nql::types::ty::struct_element;

pub struct Followed {
    pub source: Source,
    pub feed: Feed,
    /// The places of the fields that name a row; all of them for a whole row.
    key: Vec<usize>,
}

impl Followed {
    pub fn new(source: Source) -> Followed {
        let feed = source.reader.feed().expect("a feed");
        let fields = &struct_element(&source.ty).fields;
        let key = match &feed.names {
            Names::Fields(names) => names
                .iter()
                .map(|n| fields.iter().position(|f| f.name == *n).unwrap())
                .collect(),
            _ => (0..fields.len()).collect(),
        };
        Followed { source, feed, key }
    }

    fn id(&self, row: &Value) -> Id {
        let Value::Struct(values) = row else {
            panic!("{row:?} is not a row");
        };
        Id::of(&self.key.iter().map(|&k| &values[k]).collect::<Vec<_>>())
    }
}

/// The rows of one table: by their names, each with how many there are.
pub type Held = BTreeMap<Id, Vec<Value>>;

pub fn held(table: &Followed, rows: Vec<Value>) -> Held {
    let mut held = Held::new();
    for row in rows {
        held.entry(table.id(&row)).or_default().push(row);
    }
    held
}

/// The rows of the table as a plain read gives them.
pub fn now(table: &Followed) -> Held {
    held(table, read(&table.source).unwrap())
}

fn apply(table: &Followed, held: &mut Held, change: &TableChange) {
    let take = |held: &mut Held, row: &Value| -> Value {
        let id = table.id(row);
        let rows = held
            .get_mut(&id)
            .unwrap_or_else(|| panic!("no row {row:?}"));
        let taken = rows.pop().expect("never left empty");
        if rows.is_empty() {
            held.remove(&id);
        }
        taken
    };
    let put = |held: &mut Held, row: Value| {
        let rows = held.entry(table.id(&row)).or_default();
        let fresh = matches!(table.feed.names, Names::Whole) || rows.is_empty();
        assert!(fresh, "a second row {row:?}");
        rows.push(row);
    };
    match change {
        TableChange::Clear => held.clear(),
        TableChange::Rows(rows) => {
            for change in rows {
                match change {
                    RowChange::Insert(row) => put(held, row.clone()),
                    RowChange::Delete(row) => {
                        take(held, row);
                    }
                    RowChange::Update {
                        before,
                        after,
                        unchanged,
                    } => {
                        let old = take(held, before.as_ref().unwrap_or(after));
                        let (Value::Struct(old), Value::Struct(mut new)) = (old, after.clone())
                        else {
                            panic!("rows");
                        };
                        for &place in unchanged {
                            new[place] = old[place].clone();
                        }
                        put(held, Value::Struct(new));
                    }
                    other => panic!("{other:?} of a database"),
                }
            }
        }
        other => panic!("{other:?}"),
    }
}

pub struct Follower<'a> {
    pub tables: &'a [Followed],
    pub commits: Box<dyn Commits>,
    pub held: Vec<Held>,
    pub position: Option<Value>,
}

pub fn wanted(tables: &[Followed]) -> Vec<Wanted> {
    let wanted = |t: &Followed| Wanted {
        table: t.feed.table.clone(),
        fields: None,
    };
    tables.iter().map(wanted).collect()
}

impl<'a> Follower<'a> {
    /// From the first rows.
    pub fn new(tables: &'a [Followed]) -> Follower<'a> {
        let held = tables.iter().map(|_| Held::new()).collect();
        Follower::open(tables, held, None).unwrap()
    }

    /// Going on from a position, holding what was held there.
    pub fn open(
        tables: &'a [Followed],
        held: Vec<Held>,
        from: Option<&Value>,
    ) -> Result<Follower<'a>> {
        for table in tables {
            assert!(Arc::ptr_eq(&table.feed.log, &tables[0].feed.log));
        }
        let commits = tables[0]
            .feed
            .log
            .open(&wanted(tables), from, &Run::new())?;
        Ok(Follower {
            tables,
            commits,
            held,
            position: from.cloned(),
        })
    }

    pub fn next(&mut self, wait: Duration) -> Commit {
        let commit = self.commits.next(wait).unwrap();
        for (table, change) in &commit.changes {
            apply(&self.tables[*table], &mut self.held[*table], change);
        }
        self.position.clone_from(&commit.position);
        commit
    }

    /// Takes all there is, until nothing more comes for a while.
    pub fn catch_up(&mut self) {
        let start = Instant::now();
        loop {
            let commit = self.next(Duration::from_millis(300));
            if commit.changes.is_empty() && commit.caught_up && commit.position.is_some() {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(60), "never caught up");
        }
    }

    pub fn check(&mut self) {
        self.catch_up();
        for (table, held) in self.tables.iter().zip(&self.held) {
            let mut held = held.clone();
            let mut read = now(table);
            // Equal rows are told apart by their number alone.
            for rows in held.values_mut().chain(read.values_mut()) {
                rows.sort_by_key(|r| format!("{r:?}"));
            }
            assert_eq!(
                format!("{held:?}"),
                format!("{read:?}"),
                "{}",
                table.feed.table
            );
        }
    }
}
