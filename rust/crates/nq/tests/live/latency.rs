//! From a commit in Postgres to the change being in the other process's
//! table: every commit sets the total of one order to its number, and a
//! thread watches the table for the numbers.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use rusqlite::{Connection, OpenFlags};

use crate::writer::PROBE;

#[derive(Default)]
struct Seen {
    /// When each commit returned, and when it was there.
    commits: Vec<(Instant, Option<Instant>)>,
    kills: Vec<Instant>,
}

pub struct Latency {
    seen: Arc<Mutex<Seen>>,
    stop: Arc<AtomicBool>,
}

/// The number of the last commit the table has.
fn number(database: &PathBuf) -> Option<usize> {
    let database = Connection::open_with_flags(database, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    database.busy_timeout(Duration::from_millis(100)).ok()?;
    let spent: i64 = database
        .query_row("SELECT spent FROM big WHERE id = 0", [], |row| row.get(0))
        .ok()?;
    usize::try_from(spent - i64::from(PROBE)).ok()
}

impl Latency {
    pub fn watch(database: PathBuf) -> Latency {
        let seen = Arc::new(Mutex::new(Seen::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (shared, stopped) = (seen.clone(), stop.clone());
        thread::spawn(move || {
            while !stopped.load(Ordering::Relaxed) {
                if let Some(number) = number(&database) {
                    let now = Instant::now();
                    let mut seen = shared.lock().expect("not poisoned");
                    for commit in seen.commits.iter_mut().take(number) {
                        commit.1.get_or_insert(now);
                    }
                }
                thread::sleep(Duration::from_millis(2));
            }
        });
        Latency { seen, stop }
    }

    pub fn committed(&self, number: i32) {
        let mut seen = self.seen.lock().expect("not poisoned");
        seen.commits.push((Instant::now(), None));
        assert_eq!(seen.commits.len(), number as usize);
    }

    pub fn killed(&self) {
        let mut seen = self.seen.lock().expect("not poisoned");
        seen.kills.push(Instant::now());
    }

    pub fn so_far(&self) -> String {
        let seen = self.seen.lock().expect("not poisoned");
        let mut steady = steady(&seen);
        let arrived = seen.commits.iter().filter(|c| c.1.is_some()).count();
        format!(
            "there: {arrived} of them, median {}",
            millis(median(&mut steady))
        )
    }

    pub fn report(&self) {
        self.stop.store(true, Ordering::Relaxed);
        let seen = self.seen.lock().expect("not poisoned");
        let missing = seen.commits.iter().filter(|c| c.1.is_none()).count();
        assert_eq!(missing, 0, "commits that never arrived");
        let mut steady = steady(&seen);
        let worst = steady.iter().max().copied().unwrap_or_default();
        println!(
            "\nFrom the commit in Postgres to the row in the other process:\n  \
             with both running ({} commits): median {}, worst {}",
            steady.len(),
            millis(median(&mut steady)),
            millis(worst)
        );
        // From a kill to the first commit after it arriving.
        let recoveries = seen.kills.iter().filter_map(|&kill| {
            let after = seen.commits.iter().find(|c| c.0 > kill)?;
            Some(after.1?.duration_since(kill))
        });
        let mut recoveries: Vec<Duration> = recoveries.collect();
        let worst = recoveries.iter().max().copied().unwrap_or_default();
        println!(
            "  across a kill ({} of them): the next commit arrived after median {}, worst {}",
            recoveries.len(),
            millis(median(&mut recoveries)),
            millis(worst)
        );
    }
}

/// The latencies of the commits that no kill came between: not one made
/// before a kill's recovery and arrived after the kill.
fn steady(seen: &Seen) -> Vec<Duration> {
    let windows: Vec<(Instant, Option<Instant>)> = seen
        .kills
        .iter()
        .map(|&kill| {
            let after = seen.commits.iter().find(|c| c.0 > kill);
            (kill, after.and_then(|c| c.1))
        })
        .collect();
    let steady = seen.commits.iter().filter_map(|&(committed, arrived)| {
        let arrived = arrived?;
        let across = windows.iter().any(|&(kill, recovered)| {
            let over = recovered.is_some_and(|r| committed >= r);
            arrived > kill && !over
        });
        (!across).then(|| arrived.duration_since(committed))
    });
    steady.collect()
}

fn median(durations: &mut [Duration]) -> Duration {
    durations.sort_unstable();
    durations
        .get(durations.len() / 2)
        .copied()
        .unwrap_or_default()
}

fn millis(duration: Duration) -> String {
    format!("{} ms", duration.as_millis())
}
