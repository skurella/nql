//! A thread that reads a log and panics ends the view with an error, where the
//! other logs go on.

#[path = "restarting/script.rs"]
#[allow(dead_code)]
mod script;

use std::time::{Duration, Instant};

use nql::package::{Cause, Run};

use script::{session, Event, Script};

#[test]
fn a_log_whose_reader_panics_ends_the_view() {
    let (a, b) = (Script::default(), Script::default());
    a.insert(1, 10);
    b.insert(1, 10);
    let session = session(&a, &b);
    let prepared = session.prepare("union_all(a.total, b.total)").unwrap();
    let mut following = prepared.follow(Run::new()).unwrap();
    while following
        .next(Duration::from_millis(5))
        .unwrap()
        .change
        .is_none()
    {}

    b.say(Event::Panic);
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut id = 1;
    let error = loop {
        // The other log has more all the while.
        id += 1;
        a.insert(id, 20);
        match following.next(Duration::from_millis(5)) {
            Ok(_) => assert!(Instant::now() < deadline, "no error"),
            Err(error) => break error,
        }
    };
    assert_eq!(error.message, "a bug in nq stopped reading b");
    assert_eq!(error.cause, Some(Cause::Refused));
}
