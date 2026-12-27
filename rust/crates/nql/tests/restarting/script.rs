//! Two keyed tables, `a` and `b` of `id: int, total: int`, whose logs say what
//! a test puts in them: rows, an error, the run being cancelled.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use nql::change::Key as Id;
use nql::package::{
    field, list, primitive, Batches, Commit, Commits, Feed, Key, Log, Names, PackageError, Reader,
    Request, Result, RowChange, Run, Source, TableChange, Wanted,
};
use nql::session::Session;
use nql::types::element::PrimitiveType;
use nql::types::ty::NqlType;
use nql::types::value::Value;

#[derive(Clone, Debug)]
pub enum Event {
    Rows(Vec<RowChange>),
    /// The log fails, each time it is read this far, until it is repaired.
    Fail,
    /// The run that reads this far is cancelled.
    Cancel,
    /// The thread that reads this far panics.
    Panic,
}

/// One log. Where it `grows` its rows are only appended.
#[derive(Clone, Default)]
pub struct Script {
    events: Arc<Mutex<Vec<Event>>>,
    pub grows: bool,
}

impl Script {
    /// A log that says nothing yet.
    pub fn new(grows: bool) -> Script {
        Script {
            events: Arc::default(),
            grows,
        }
    }
}

pub fn row(id: i64, total: i64) -> Value {
    Value::Struct(vec![Value::Int(id), Value::Int(total)])
}

fn id(row: &Value) -> &Value {
    match row {
        Value::Struct(fields) => &fields[0],
        other => panic!("not a row: {other:?}"),
    }
}

impl Script {
    pub fn say(&self, event: Event) {
        self.events.lock().unwrap().push(event);
    }

    pub fn insert(&self, id: i64, total: i64) {
        self.say(Event::Rows(vec![RowChange::Insert(row(id, total))]));
    }

    /// Takes out what went wrong. Nothing was read past it.
    pub fn repair(&self) {
        let mut events = self.events.lock().unwrap();
        events.retain(|event| match event {
            Event::Rows(changes) => {
                !matches!(changes[..], [RowChange::Delete(ref r)] if *id(r) == Value::Int(-1))
            }
            Event::Fail | Event::Cancel | Event::Panic => false,
        });
    }

    /// A change the view refuses: a row that is not there goes.
    pub fn delete_what_is_not_there(&self) {
        self.say(Event::Rows(vec![RowChange::Delete(row(-1, 0))]));
    }

    /// The table as the events so far leave it.
    pub fn rows(&self) -> Vec<Value> {
        let mut rows: Vec<Value> = Vec::new();
        for event in self.events.lock().unwrap().iter() {
            let Event::Rows(changes) = event else {
                continue;
            };
            for change in changes {
                match change {
                    RowChange::Insert(row) => rows.push(row.clone()),
                    RowChange::Update { after, .. } => {
                        let at = rows.iter().position(|row| id(row) == id(after));
                        rows[at.expect("a row that is there")] = after.clone();
                    }
                    RowChange::Delete(gone) => rows.retain(|row| id(row) != id(gone)),
                    other => panic!("not scripted: {other:?}"),
                }
            }
        }
        rows
    }
}

struct ScriptReader(&'static str, Script);

impl Reader for ScriptReader {
    fn read(&self, _: &[Key], _: &Request, _: &Run) -> Result<Batches> {
        Ok(Batches::of_rows(self.1.rows()))
    }

    fn feed(&self) -> Option<Feed> {
        Some(Feed {
            log: Arc::new(self.1.clone()),
            table: self.0.to_string(),
            names: Names::Fields(vec!["id".to_string()]),
            grows: self.1.grows,
            appends: false,
        })
    }

    fn describe(&self, _: &Request) -> String {
        self.0.to_string()
    }
}

impl Log for Script {
    fn open(&self, _: &[Wanted], from: Option<&Value>, run: &Run) -> Result<Box<dyn Commits>> {
        let at = match from {
            Some(&Value::Int(at)) => usize::try_from(at).expect("a position"),
            _ => 0,
        };
        let (log, run) = (self.clone(), run.clone());
        Ok(Box::new(Reading { log, at, run }))
    }

    fn describe(&self) -> String {
        "a script".to_string()
    }
}

struct Reading {
    log: Script,
    /// The events read.
    at: usize,
    run: Run,
}

impl Commits for Reading {
    fn next(&mut self, _: Duration) -> Result<Commit> {
        if self.run.is_cancelled() {
            return Err(PackageError::cancelled());
        }
        let events = self.log.events.lock().unwrap();
        let (event, all) = (events.get(self.at).cloned(), events.len());
        drop(events);
        let changes = match event {
            None => {
                std::thread::sleep(Duration::from_millis(1));
                Vec::new()
            }
            Some(Event::Fail) => return Err(PackageError::new("lost")),
            Some(Event::Panic) => panic!("a scripted panic"),
            Some(Event::Cancel) => {
                self.run.cancel();
                return Err(PackageError::cancelled());
            }
            Some(Event::Rows(changes)) => {
                self.at += 1;
                vec![(0, self.table_change(changes))]
            }
        };
        Ok(Commit {
            changes,
            position: Some(Value::Int(self.at as i64)),
            time: None,
            caught_up: self.at == all,
            ended: false,
        })
    }
}

impl Reading {
    fn table_change(&self, changes: Vec<RowChange>) -> TableChange {
        if !self.log.grows {
            return TableChange::Rows(changes);
        }
        let rows = changes.into_iter().enumerate().map(|(index, change)| {
            let RowChange::Insert(row) = change else {
                panic!("a log that grows only inserts");
            };
            let id = Id::of_value(&Value::Int((self.at * 100 + index) as i64));
            (id, row)
        });
        TableChange::Append {
            part: 0,
            rows: rows.collect(),
        }
    }
}

/// A session over the two tables.
pub fn session(a: &Script, b: &Script) -> Session {
    let mut session = Session::new();
    let int = |name: &str| field(name, primitive(&PrimitiveType::new("int")));
    let ty = list(NqlType::structure(vec![int("id"), int("total")], false));
    for (name, script) in [("a", a), ("b", b)] {
        let reader = ScriptReader(name, script.clone());
        session.bind(name, Source::new(ty.clone(), reader));
    }
    session
}
