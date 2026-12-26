//! A query's error: the message, and the query with the place underlined.

use std::path::Path;

use nql::session::Error;

use crate::failure::Failure;
use crate::workspace::Workspace;

pub fn failure(_workspace: &Workspace, query: &str, error: Error) -> Failure {
    let mut failure = Failure::from(error);
    if Path::new(query).is_file() {
        failure.message.push_str(&format!(
            "\n\n'{query}' is a file, and the query comes first: nq it {query}"
        ));
    }
    failure
}
