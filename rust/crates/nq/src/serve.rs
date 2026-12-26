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

/// `message` for the server's log, which must not show a password: where it
/// repeats a location that may hold one, only the name it is of is said, as
/// `nq.yaml:3: sources.shop`.
fn for_log(message: &str) -> String {
    if !message.contains("://") && !message.contains("password=") {
        return message.to_string();
    }
    let mut parts = message.splitn(3, ": ");
    let name = match (parts.next(), parts.next(), parts.next()) {
        (Some(place), Some(key), Some(_)) if !place.contains(' ') && !key.contains(' ') => {
            format!("{place}: {key}")
        }
        _ => "an input".to_string(),
    };
    format!("{name}: did not open (the reason is not logged: it may show a password)")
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
    let mut workspace = Workspace::new(args).map_err(|mut failure| {
        failure.message = for_log(&failure.message);
        failure
    })?;
    workspace.keep_stdin();
    // Every configured source is there for a client to name; one that does
    // not open is said, and the rest are served.
    for failure in workspace.open_all() {
        eprintln!("error: {}", for_log(&failure.message));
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

#[cfg(test)]
mod tests {
    use super::for_log;

    #[test]
    fn no_password_reaches_the_log() {
        let said = "nq.yaml:3: sources.shop: no package opens \"pg://u:hunter2@h/d\"";
        let logged = for_log(said);
        assert!(logged.starts_with("nq.yaml:3: sources.shop: "), "{logged}");
        assert!(!logged.contains("hunter2"), "{logged}");
        assert!(!for_log("no package opens \"pg://u:hunter2@h\"").contains("hunter2"));
        assert_eq!(
            for_log("nq.yaml:3: sources.a: no file"),
            "nq.yaml:3: sources.a: no file"
        );
    }
}
