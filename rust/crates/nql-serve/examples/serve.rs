//! Serves files and repositories, to try the server by hand.
//!
//! ```sh
//! cargo run -p nql-serve --example serve -- git:.. --http 127.0.0.1:8080
//! psql -h localhost -p 5433 -c 'commits[:5].{sha, summary}'
//! ```
//!
//! Arguments: `LOCATION` (the input, `it`) or `name=LOCATION`, any number;
//! `--listen ADDR` (127.0.0.1:5433), `--http ADDR`, `--password TEXT`.

use std::sync::Arc;

use nql::package::Options;
use nql::session::Session;
use nql_serve::{serve, ServeOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut session = Session::new()
        .with(nql_json::package())
        .with(nql_csv::package())
        .with(nql_git::package())
        .with(nql_sqlite::package());
    let mut options = ServeOptions::default();
    let mut inputs = Vec::new();
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        let mut value = || arguments.next().ok_or(format!("{argument} takes a value"));
        match argument.as_str() {
            "--listen" => options.address = value()?.parse()?,
            "--http" => options.http = Some(value()?.parse()?),
            "--password" => options.password = Some(value()?),
            _ => inputs.push(argument),
        }
    }
    for input in &inputs {
        match input.split_once('=') {
            Some((name, location)) => {
                session.open_location(Some(name), location, Options::new())?
            }
            None => session.open_location(None, input, Options::new())?,
        }
    }
    let server = serve(Arc::new(session), options)?;
    eprintln!("postgres on {}", server.local_addr());
    if let Some(http) = server.http_addr() {
        eprintln!("http on {http}");
    }
    server.run();
    Ok(())
}
