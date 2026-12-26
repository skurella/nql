//! `nq serve`: the session answering over the Postgres protocol and HTTP.

use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::Arc;

use nql_serve::ServeOptions;

use crate::args::Args;
use crate::failure::{Failure, Result};
use crate::workspace::Workspace;

/// `5433`, `:5433` or `host:port` as an address to listen on.
fn address(flag: &str, text: &str) -> Result<SocketAddr> {
    let text = text.strip_prefix(':').unwrap_or(text);
    let full = match text.parse::<u16>() {
        Ok(port) => format!("127.0.0.1:{port}"),
        Err(_) => text.to_string(),
    };
    let found = full.to_socket_addrs().ok().and_then(|mut all| all.next());
    found.ok_or_else(|| Failure::wrong(format!("{flag} takes HOST:PORT or a port, not '{text}'")))
}

/// The host a client on this machine connects to.
fn host(address: SocketAddr) -> String {
    match address.ip() {
        ip if ip.is_unspecified() => "localhost".to_string(),
        ip => ip.to_string(),
    }
}

pub fn run(args: &Args) -> Result<()> {
    if args.inputs.iter().any(|i| i.location.ends_with('-')) {
        return Err(Failure::wrong(
            "a server reads its sources anew for each query, and standard input is read once",
        ));
    }
    let mut workspace = Workspace::new(args)?;
    workspace.keep_stdin();
    // Every configured source is there for a client to name; one that does
    // not open is said, and the rest are served.
    for failure in workspace.open_all() {
        eprintln!("error: {}", nql::package::redact(&failure.message));
    }
    let names = workspace.names();
    if workspace.session.schema().roots.is_empty() {
        return Err(Failure::source(
            "nothing to serve: name an input, as nq serve . , or write an nq.yaml",
        ));
    }
    let mut options = ServeOptions::default();
    if let Some(listen) = &args.listen {
        options.address = address("--listen", listen)?;
    }
    if let Some(http) = &args.http {
        options.http = Some(address("--http", http)?);
    }
    options.password = std::env::var("NQ_PASSWORD").ok().filter(|p| !p.is_empty());
    let protected = options.password.is_some();
    let server = nql_serve::serve(Arc::new(workspace.session), options).map_err(|error| {
        let mut message = error.to_string();
        if matches!(error, nql_serve::Error::PasswordRequired(_)) {
            message.push_str(": set NQ_PASSWORD");
        }
        Failure::source(message)
    })?;
    let local = server.local_addr();
    let password = if protected {
        "PGPASSWORD=\"$NQ_PASSWORD\" "
    } else {
        ""
    };
    eprintln!(
        "connect with: {password}psql -h {} -p {}",
        host(local),
        local.port()
    );
    if let Some(http) = server.http_addr() {
        let user = if protected {
            "-u nq:\"$NQ_PASSWORD\" "
        } else {
            ""
        };
        eprintln!(
            "or over HTTP:  curl {user}--data 'QUERY' http://{}:{}/query",
            host(http),
            http.port()
        );
    }
    eprintln!(
        "names: {}  (end a query with ;  Ctrl-C stops)",
        names.join(", ")
    );
    let shutdown = server.shutdown_handle();
    // Where it cannot be set, Ctrl-C ends the program as ever.
    let _ = ctrlc::set_handler(move || shutdown.shutdown());
    server.run();
    Ok(())
}
