//! The HTTP endpoint.

mod common;

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};

use common::{start_with, Running};
use nql_serve::ServeOptions;

fn server(password: Option<&str>) -> Running {
    start_with(
        3,
        ServeOptions {
            http: Some("127.0.0.1:0".parse().expect("an address")),
            password: password.map(str::to_string),
            ..ServeOptions::default()
        },
    )
}

fn ask(address: SocketAddr, head: &str, body: &str) -> String {
    let mut stream = TcpStream::connect(address).expect("a connection");
    let request = format!(
        "{head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).expect("written");
    let mut response = String::new();
    stream.read_to_string(&mut response).expect("a response");
    response
}

/// The body of a chunked response, and whether it was ended.
fn chunks(response: &str) -> (String, bool) {
    let (_, mut rest) = response.split_once("\r\n\r\n").expect("a head");
    let mut body = String::new();
    while let Some((size, after)) = rest.split_once("\r\n") {
        let size = usize::from_str_radix(size, 16).expect("a size");
        if size == 0 {
            return (body, true);
        }
        body.push_str(&after[..size]);
        rest = &after[size + 2..];
    }
    (body, false)
}

const POST: &str = "POST /query HTTP/1.1\r\nHost: localhost";

#[test]
fn queries_and_schema() {
    let running = server(None);
    let http = running.http.expect("http");
    let json = chunks(&ask(http, POST, "big\n"));
    assert!(json.1);
    assert_eq!(
        json.0,
        "[{\"n\":0,\"label\":\"row 0\"},{\"n\":1,\"label\":\"row 1\"},{\"n\":2,\"label\":\"row 2\"}]\n"
    );
    let ndjson = format!("{POST}\r\nAccept: application/x-ndjson");
    assert_eq!(chunks(&ask(http, &ndjson, "shas;")).0, "\"abc\"\n\"def\"\n");
    assert_eq!(chunks(&ask(http, POST, "{a: 1}")).0, "{\"a\":1}\n");
    assert_eq!(chunks(&ask(http, POST, "big[n > 9]")).0, "[]\n");

    let schema = ask(http, "GET /schema HTTP/1.1\r\nHost: 127.0.0.1:1", "");
    assert!(
        schema.contains("{\"name\":\"big\",\"type\":\"list(number)\"}"),
        "{schema}"
    );

    let error = ask(http, POST, "nope");
    assert!(error.starts_with("HTTP/1.1 400"), "{error}");
    assert!(error.contains("\"position\":1"), "{error}");
}

#[test]
fn an_error_after_rows_leaves_the_response_unended() {
    let running = server(None);
    let response = ask(running.http.expect("http"), POST, "broken");
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    let (body, ended) = chunks(&response);
    assert!(!ended);
    assert!(body.contains("the disk caught fire"));
}

#[test]
fn who_may_ask() {
    let running = server(None);
    let other = "POST /query HTTP/1.1\r\nHost: evil.example";
    let response = ask(running.http.expect("http"), other, "1");
    assert!(response.starts_with("HTTP/1.1 403"), "{response}");

    let running = server(Some("secret"));
    let http = running.http.expect("http");
    assert!(ask(http, POST, "1").starts_with("HTTP/1.1 401"));
    let bearer = format!("{POST}\r\nAuthorization: Bearer secret");
    assert!(ask(http, &bearer, "1").starts_with("HTTP/1.1 200"));
    // `user:secret`.
    let basic = format!("{POST}\r\nAuthorization: Basic dXNlcjpzZWNyZXQ=");
    assert!(ask(http, &basic, "1").starts_with("HTTP/1.1 200"));
}
