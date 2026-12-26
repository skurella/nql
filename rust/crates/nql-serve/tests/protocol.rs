//! The protocol, byte by byte: streaming, cancelling, errors, limits.

mod common;

use std::sync::atomic::Ordering;
use std::thread;
use std::time::Duration;

use common::{start, start_with, Raw};
use nql_serve::{serve, Error, ServeOptions};

/// The server's resident memory, which is this process's.
fn resident_kb() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status.lines().find_map(|l| l.strip_prefix("VmRSS:"));
    line.and_then(|l| l.trim().trim_end_matches(" kB").parse().ok())
        .unwrap_or(0)
}

#[test]
fn a_large_result_streams_in_constant_memory() {
    const ROWS: u64 = 2_000_000;
    let server = start(ROWS);
    let mut client = Raw::connect(server.address);
    client.query("big.{n, label, twice: n * 2}");
    // Unread rows hold the server back: it makes no more than the sockets and
    // a batch hold.
    assert_eq!(client.read().0, b'T');
    thread::sleep(Duration::from_secs(1));
    let ahead = server.made.load(Ordering::Relaxed);
    assert!(ahead < ROWS / 4, "{ahead} rows made before any was read");

    let before = resident_kb();
    let mut peak = before;
    let mut rows = 0u64;
    loop {
        let (tag, _) = client.read();
        if tag != b'D' {
            assert_eq!(tag, b'C');
            break;
        }
        rows += 1;
        if rows.is_multiple_of(100_000) {
            peak = peak.max(resident_kb());
        }
    }
    assert_eq!(rows, ROWS);
    // The whole result would take some hundreds of megabytes.
    assert!(peak - before < 40_000, "grew by {} kB", peak - before);
}

#[test]
fn a_cancel_request_ends_the_query_and_not_the_connection() {
    let server = start(10);
    let mut client = Raw::connect(server.address);
    // Rows on their way.
    client.query("endless");
    assert_eq!(client.read().0, b'T');
    assert_eq!(client.read().0, b'D');
    client.cancel(server.address);
    let (_, _, error) = client.result();
    assert!(error.contains("57014"), "{error}");

    // No row yet: an aggregate of endless rows.
    client.query("count(endless)");
    thread::sleep(Duration::from_millis(200));
    client.cancel(server.address);
    let (_, _, error) = client.result();
    assert!(error.contains("57014"), "{error}");

    client.query("big[:3]");
    let (tags, rows, error) = client.result();
    assert_eq!((tags.as_str(), rows, error.as_str()), ("TDC", 3, ""));
}

#[test]
fn an_error_after_rows_ends_the_result() {
    let server = start(10);
    let mut client = Raw::connect(server.address);
    client.query("broken");
    let (tags, rows, error) = client.result();
    assert_eq!(tags, "TDE");
    assert!(rows > 0 && rows <= 10_000, "{rows}");
    assert!(error.contains("the disk caught fire"), "{error}");
    client.query("1 + 1");
    assert_eq!(client.result().0, "TDC");
}

/// Parse, Bind, Describe, Execute of `query` as `name`, two rows at a time.
fn execute_in_parts(client: &mut Raw, query: &str) -> Vec<String> {
    client.send(b'P', format!("\0{query}\0\0\0").as_bytes());
    client.send(b'B', b"portal\0\0\0\0\0\0\0\0");
    client.send(b'D', b"Pportal\0");
    for _ in 0..3 {
        client.send(b'E', b"portal\0\0\0\0\x02");
    }
    client.send(b'S', b"");
    let mut seen = Vec::new();
    loop {
        let (tag, body) = client.read();
        match tag {
            b'Z' => return seen,
            b'C' => seen.push(String::from_utf8_lossy(&body).replace('\0', "")),
            b'E' => seen.push(String::from_utf8_lossy(&body).replace('\0', " ")),
            tag => seen.push((tag as char).to_string()),
        }
    }
}

#[test]
fn a_portal_gives_rows_in_parts() {
    let server = start(5);
    let mut client = Raw::connect(server.address);
    let seen = execute_in_parts(&mut client, "big");
    assert_eq!(
        seen,
        ["1", "2", "T", "D", "D", "s", "D", "D", "s", "D", "SELECT 1"]
    );
    // A portal of an endless result is dropped with its thread.
    let mut client = Raw::connect(server.address);
    let seen = execute_in_parts(&mut client, "endless");
    assert_eq!(seen.iter().filter(|s| *s == "s").count(), 3);
    client.query("[1]");
    assert_eq!(client.result().0, "TDC");
}

#[test]
fn an_error_in_the_extended_protocol_skips_to_sync() {
    let server = start(5);
    let mut client = Raw::connect(server.address);
    let seen = execute_in_parts(&mut client, "nothing");
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert!(seen[0].contains("42000"), "{seen:?}");
    client.query("[1]");
    assert_eq!(client.result().0, "TDC");
}

#[test]
fn many_connections_at_once() {
    let server = start(5_000);
    let address = server.address;
    let clients: Vec<_> = (0..24)
        .map(|i| {
            thread::spawn(move || {
                let mut client = Raw::connect(address);
                for _ in 0..5 {
                    client.query(&format!("big[n < {}]", 100 + i));
                    assert_eq!(client.result().1, 100 + i);
                }
            })
        })
        .collect();
    for client in clients {
        client.join().expect("a client");
    }
}

#[test]
fn too_many_connections_are_told_so() {
    let server = start_with(
        5,
        ServeOptions {
            max_connections: 1,
            ..ServeOptions::default()
        },
    );
    let _first = Raw::connect(server.address);
    let second = std::panic::catch_unwind(|| Raw::connect(server.address));
    let panic = second.err().expect("refused");
    let message = panic.downcast_ref::<String>().expect("a message");
    assert!(message.contains("too many connections"), "{message}");
}

#[test]
fn garbage_does_not_harm() {
    use std::io::Write as _;
    let server = start(5);
    for bytes in [
        &b"GET / HTTP/1.1\r\n\r\n"[..],
        &[0, 0, 0, 0],
        &[255; 64],
        &[0, 0, 0, 8, 0, 3, 0, 0],
    ] {
        let mut stream = std::net::TcpStream::connect(server.address).expect("a connection");
        let _ = stream.write_all(bytes);
    }
    Raw::connect(server.address);
}

#[test]
fn another_address_than_loopback_takes_a_password() {
    let options = ServeOptions {
        address: "0.0.0.0:0".parse().expect("an address"),
        ..ServeOptions::default()
    };
    let session = || std::sync::Arc::new(nql::session::Session::new());
    let refused = serve(session(), options.clone());
    assert!(matches!(refused, Err(Error::PasswordRequired(_))));
    let allowed = serve(
        session(),
        ServeOptions {
            password: Some("secret".into()),
            ..options
        },
    );
    assert!(allowed.is_ok());
}

/// Asks for a large result and reads none of it.
fn stuck(address: std::net::SocketAddr) -> Raw {
    let mut client = Raw::connect(address);
    client.query("endless");
    client
}

#[test]
fn a_client_that_stops_reading_gives_up_its_place() {
    let server = start_with(
        10,
        ServeOptions {
            max_connections: 2,
            client_timeout: Duration::from_secs(1),
            ..ServeOptions::default()
        },
    );
    let _clients = [stuck(server.address), stuck(server.address)];
    thread::sleep(Duration::from_secs(4));
    let mut client = Raw::connect(server.address);
    client.query("[1]");
    assert_eq!(client.result().0, "TDC");
}

#[test]
fn a_startup_has_a_deadline() {
    use std::io::{Read as _, Write as _};
    let server = start_with(
        5,
        ServeOptions {
            client_timeout: Duration::from_secs(1),
            ..ServeOptions::default()
        },
    );
    let mut slow = std::net::TcpStream::connect(server.address).expect("a connection");
    // A byte now and then does not put the deadline off.
    for _ in 0..8 {
        let _ = slow.write_all(&[0]);
        thread::sleep(Duration::from_millis(300));
    }
    slow.set_read_timeout(Some(Duration::from_secs(5)))
        .expect("a timeout");
    assert!(matches!(slow.read(&mut [0]), Ok(0) | Err(_)));
    // One that has started may stay silent.
    let mut idle = Raw::connect(server.address);
    thread::sleep(Duration::from_secs(2));
    idle.query("[1]");
    assert_eq!(idle.result().0, "TDC");
}
