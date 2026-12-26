//! A session with test data, a server on a free port and a client that speaks
//! the protocol byte by byte.

#![allow(dead_code)]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use nql::package::prelude::*;
use nql::session::Session;
use nql::types::decimal::Decimal;
use nql_serve::{serve, ServeOptions, ShutdownHandle};

/// Rows `{n, label}` for n below `rows`, made as they are read.
pub struct Numbers {
    pub rows: u64,
    /// Where reading fails.
    pub fails_at: Option<u64>,
    pub made: Arc<AtomicU64>,
}

impl Numbers {
    pub fn source(self) -> Source {
        let ty = list(
            record(
                "number",
                vec![
                    field("n", primitive(&PrimitiveType::new("int"))),
                    field("label", primitive(&PrimitiveType::new("text"))),
                ],
            )
            .ty(),
        );
        Source::new(ty, self)
    }
}

impl Reader for Numbers {
    fn read(&self, _keys: &[Key], _request: &Request, run: &Run) -> Result<Batches> {
        let (rows, fails_at, made, run) =
            (self.rows, self.fails_at, self.made.clone(), run.clone());
        Ok(Batches::from_rows((0..rows).map(move |n| {
            if run.is_cancelled() {
                return Err(PackageError::cancelled());
            }
            if fails_at == Some(n) {
                return Err(PackageError::new("the disk caught fire"));
            }
            made.fetch_add(1, Ordering::Relaxed);
            Ok(Value::Struct(vec![
                Value::Int(n as i64),
                Value::Text(format!("row {n}").into()),
            ]))
        })))
    }

    fn describe(&self, _request: &Request) -> String {
        "numbers".to_string()
    }
}

fn of(name: &str) -> NqlType {
    primitive(&PrimitiveType::new(name))
}

fn text(t: &str) -> Value {
    Value::Text(t.into())
}

/// `commits`: a row of most types, and one of nulls.
fn commits() -> Source {
    let money = PrimitiveType::of_package(
        "test",
        "money",
        Domain::Decimal {
            precision: Some(10),
            scale: Some(2),
        },
        Storage::Decimal { bytes: 16 },
    );
    let author = record("author", vec![field("name", of("text"))]).ty();
    let commit = record(
        "commit",
        vec![
            field("sha", of("text")),
            field("n", optional(of("int"))),
            field("ratio", optional(of("float"))),
            field("ok", optional(of("bool"))),
            field("at", optional(of("timestamp"))),
            field("day", optional(of("date"))),
            field("blob", optional(of("bytes"))),
            field("price", optional(primitive(&money))),
            field("tags", list(of("text"))),
            field("author", optional(author)),
        ],
    );
    let at = nql::types::time::Timestamp::parse("2024-01-02T03:04:05.5Z")
        .expect("a timestamp")
        .0;
    let day = nql::types::time::parse_date("1999-12-31").expect("a date");
    let price = Decimal::from_parts(-1234567, 2).expect("a decimal");
    let full = Value::Struct(vec![
        text("abc"),
        Value::Int(-7),
        Value::Float(0.1),
        Value::Bool(true),
        Value::Timestamp(at),
        Value::Date(day),
        Value::Bytes(vec![0, 255, 16].into()),
        Value::Decimal(price),
        Value::List(vec![text("a"), text("b \"c\"")]),
        Value::Struct(vec![text("Ada")]),
    ]);
    let mut nulls = vec![Value::Null; 10];
    nulls[0] = text("def");
    nulls[8] = Value::List(vec![]);
    Source::value(
        list(commit.ty()),
        Value::List(vec![full, Value::Struct(nulls)]),
    )
}

/// `amounts`: decimals of four places around the groups of their binary form.
fn amounts() -> Source {
    let ty = PrimitiveType::new("decimal");
    let amounts = [0, 1, -1, 9999, 10_000, -100_010_000, 1_234_567_890_123_456]
        .map(|n| Value::Decimal(Decimal::from_parts(n, 4).expect("a decimal")));
    Source::value(list(primitive(&ty)), Value::List(amounts.to_vec()))
}

pub struct Data {
    pub session: Session,
    /// Rows of `big` made so far.
    pub made: Arc<AtomicU64>,
}

pub fn data(big: u64) -> Data {
    let made = Arc::new(AtomicU64::new(0));
    let mut session = Session::new();
    session.bind("commits", commits());
    session.bind("amounts", amounts());
    let numbers = |rows, fails_at| {
        Numbers {
            rows,
            fails_at,
            made: made.clone(),
        }
        .source()
    };
    session.bind("big", numbers(big, None));
    // Never ends: only to be cancelled. A slice of it would not end either.
    session.bind("endless", numbers(u64::MAX, None));
    session.bind("broken", numbers(20_000, Some(10_000)));
    session
        .define("shas", "commits.sha")
        .expect("a named query");
    Data { session, made }
}

pub struct Running {
    pub address: SocketAddr,
    pub http: Option<SocketAddr>,
    pub made: Arc<AtomicU64>,
    shutdown: ShutdownHandle,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.shutdown.shutdown();
        let joined = self.thread.take().map(JoinHandle::join);
        if !thread::panicking() {
            assert!(joined.is_some_and(|j| j.is_ok()), "the server ends");
        }
    }
}

pub fn start_with(big: u64, mut options: ServeOptions) -> Running {
    options.address.set_port(0);
    let data = data(big);
    let server = serve(Arc::new(data.session), options).expect("a server");
    let address = server.local_addr();
    let http = server.http_addr();
    let shutdown = server.shutdown_handle();
    let thread = thread::spawn(move || server.run());
    Running {
        address,
        http,
        made: data.made,
        shutdown,
        thread: Some(thread),
    }
}

pub fn start(big: u64) -> Running {
    start_with(big, ServeOptions::default())
}

/// A connection that has started, without a password.
pub struct Raw {
    pub stream: TcpStream,
    pub key: Vec<u8>,
}

impl Raw {
    pub fn connect(address: SocketAddr) -> Raw {
        let mut stream = TcpStream::connect(address).expect("a connection");
        stream
            .set_read_timeout(Some(Duration::from_secs(60)))
            .expect("a timeout");
        let mut body = 196_608i32.to_be_bytes().to_vec();
        body.extend(b"user\0tester\0\0");
        stream
            .write_all(&(body.len() as i32 + 4).to_be_bytes())
            .expect("written");
        stream.write_all(&body).expect("written");
        let mut raw = Raw {
            stream,
            key: Vec::new(),
        };
        loop {
            let (tag, body) = raw.read();
            match tag {
                b'K' => raw.key = body,
                b'Z' => return raw,
                b'E' => panic!("startup: {}", String::from_utf8_lossy(&body)),
                _ => {}
            }
        }
    }

    pub fn send(&mut self, tag: u8, body: &[u8]) {
        let mut message = vec![tag];
        message.extend((body.len() as i32 + 4).to_be_bytes());
        message.extend_from_slice(body);
        self.stream.write_all(&message).expect("written");
    }

    pub fn query(&mut self, query: &str) {
        self.send(b'Q', format!("{query}\0").as_bytes());
    }

    pub fn read(&mut self) -> (u8, Vec<u8>) {
        let mut head = [0; 5];
        self.stream.read_exact(&mut head).expect("a message");
        let length = i32::from_be_bytes([head[1], head[2], head[3], head[4]]) as usize;
        let mut body = vec![0; length - 4];
        self.stream.read_exact(&mut body).expect("its body");
        (head[0], body)
    }

    /// The messages up to ReadyForQuery: their tags, the number of rows and the
    /// error's text.
    pub fn result(&mut self) -> (String, u64, String) {
        let mut tags = String::new();
        let mut rows = 0;
        let mut error = String::new();
        loop {
            let (tag, body) = self.read();
            if tag == b'Z' {
                return (tags, rows, error);
            }
            if tag == b'D' {
                rows += 1;
                if rows > 1 {
                    continue;
                }
            }
            if tag == b'E' {
                error = String::from_utf8_lossy(&body).replace('\0', " ");
            }
            tags.push(tag as char);
        }
    }

    /// Asks, on a new connection, to cancel what this one is running.
    pub fn cancel(&self, address: SocketAddr) {
        let mut stream = TcpStream::connect(address).expect("a connection");
        let mut message = 16i32.to_be_bytes().to_vec();
        message.extend(80_877_102i32.to_be_bytes());
        message.extend_from_slice(&self.key);
        stream.write_all(&message).expect("written");
        // The server closes it once the request is taken.
        let _ = stream.read(&mut [0]);
    }
}
