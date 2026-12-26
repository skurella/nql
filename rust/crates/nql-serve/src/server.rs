//! Listening, a thread per connection, cancel requests and shutting down.

use std::collections::HashMap;
use std::fmt;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use nql::package::Run;
use nql::session::Session;

use crate::{connection, http};

/// Deeply nested queries recurse in the parser, the planner and the executor.
pub(crate) const STACK_BYTES: usize = 16 << 20;

/// Where to listen and who may ask.
#[derive(Clone, Debug)]
pub struct ServeOptions {
    /// The Postgres protocol's address. Port 0 picks a free one.
    pub address: SocketAddr,
    /// Where HTTP is answered; None: no HTTP.
    pub http: Option<SocketAddr>,
    /// Asked of every client. Without one, only loopback addresses can be
    /// listened on.
    pub password: Option<String>,
    /// Connections of both kinds at once; more are turned away.
    pub max_connections: usize,
    /// How long a client has to start up or send its request, and how long it
    /// may take nothing of what is sent to it, before it is dropped.
    pub client_timeout: Duration,
}

impl Default for ServeOptions {
    fn default() -> ServeOptions {
        ServeOptions {
            address: SocketAddr::from((Ipv4Addr::LOCALHOST, 5433)),
            http: None,
            password: None,
            max_connections: 64,
            client_timeout: Duration::from_secs(30),
        }
    }
}

#[derive(Debug)]
pub enum Error {
    /// Without a password, only loopback is listened on.
    PasswordRequired(SocketAddr),
    Listen(SocketAddr, io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::PasswordRequired(address) => write!(
                f,
                "listening on {address}, which is not a loopback address, takes a password"
            ),
            Error::Listen(address, error) => write!(f, "cannot listen on {address}: {error}"),
        }
    }
}

impl std::error::Error for Error {}

/// The run of the query a connection is answering, for a cancel request.
pub(crate) type RunSlot = Arc<Mutex<Option<Run>>>;

struct Open {
    stream: TcpStream,
    secret: i32,
    run: RunSlot,
}

pub(crate) struct Shared {
    pub session: Arc<Session>,
    pub password: Option<String>,
    max_connections: usize,
    pub client_timeout: Duration,
    stopped: AtomicBool,
    next_id: AtomicU32,
    open: Mutex<HashMap<u32, Open>>,
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    /// Cancels the run of the connection `id`, given its secret.
    pub fn cancel(&self, id: u32, secret: i32) {
        if let Some(open) = lock(&self.open).get(&id) {
            if open.secret == secret {
                if let Some(run) = &*lock(&open.run) {
                    run.cancel();
                }
            }
        }
    }
}

/// What a connection's thread knows of itself.
pub(crate) struct Handle {
    pub id: u32,
    pub secret: i32,
    pub run: RunSlot,
    /// Whether there are too many connections for this one to be served.
    pub refused: bool,
}

/// A server that listens; `run` answers.
pub struct Server {
    shared: Arc<Shared>,
    postgres: TcpListener,
    http: Option<TcpListener>,
    local: SocketAddr,
    http_local: Option<SocketAddr>,
}

/// Stops a server from another thread.
#[derive(Clone)]
pub struct ShutdownHandle {
    shared: Arc<Shared>,
    addresses: Vec<SocketAddr>,
}

impl ShutdownHandle {
    /// Stops listening, cancels every query and closes every connection.
    pub fn shutdown(&self) {
        self.shared.stopped.store(true, Ordering::SeqCst);
        for address in &self.addresses {
            // Wakes the thread waiting in `accept`.
            let _ = TcpStream::connect_timeout(&reachable(*address), Duration::from_secs(1));
        }
        for open in lock(&self.shared.open).values() {
            if let Some(run) = &*lock(&open.run) {
                run.cancel();
            }
            let _ = open.stream.shutdown(Shutdown::Both);
        }
    }
}

/// An address to connect to for a listener on `address`.
fn reachable(mut address: SocketAddr) -> SocketAddr {
    if address.ip().is_unspecified() {
        address.set_ip(match address.ip() {
            IpAddr::V4(_) => Ipv4Addr::LOCALHOST.into(),
            IpAddr::V6(_) => Ipv6Addr::LOCALHOST.into(),
        });
    }
    address
}

/// Starts listening for queries over `session`.
pub fn serve(session: Arc<Session>, options: ServeOptions) -> Result<Server, Error> {
    let listen = |address: SocketAddr| {
        if options.password.is_none() && !address.ip().is_loopback() {
            return Err(Error::PasswordRequired(address));
        }
        let listener = TcpListener::bind(address).map_err(|e| Error::Listen(address, e))?;
        let local = listener
            .local_addr()
            .map_err(|e| Error::Listen(address, e))?;
        Ok((listener, local))
    };
    let (postgres, local) = listen(options.address)?;
    let (http, http_local) = match options.http {
        Some(address) => {
            let (listener, local) = listen(address)?;
            (Some(listener), Some(local))
        }
        None => (None, None),
    };
    Ok(Server {
        shared: Arc::new(Shared {
            session,
            password: options.password,
            max_connections: options.max_connections,
            client_timeout: options.client_timeout,
            stopped: AtomicBool::new(false),
            next_id: AtomicU32::new(1),
            open: Mutex::new(HashMap::new()),
        }),
        postgres,
        http,
        local,
        http_local,
    })
}

type Answer = fn(&Arc<Shared>, TcpStream, &Handle);

fn accept(shared: &Arc<Shared>, listener: &TcpListener, answer: Answer) {
    let mut threads: Vec<JoinHandle<()>> = Vec::new();
    for stream in listener.incoming() {
        if shared.stopped.load(Ordering::SeqCst) {
            break;
        }
        let Ok(stream) = stream else {
            // Out of file descriptors, say: wait, not spin.
            thread::sleep(Duration::from_millis(50));
            continue;
        };
        threads.retain(|thread| !thread.is_finished());
        if let Ok(thread) = start(shared, stream, answer) {
            threads.push(thread);
        }
    }
    for thread in threads {
        let _ = thread.join();
    }
}

fn start(shared: &Arc<Shared>, stream: TcpStream, answer: Answer) -> io::Result<JoinHandle<()>> {
    let id = shared.next_id.fetch_add(1, Ordering::Relaxed);
    let mut secret = [0; 4];
    getrandom::fill(&mut secret).map_err(io::Error::other)?;
    let mut open = lock(&shared.open);
    // A few over the limit are served only to be told so, and to carry a
    // cancel request.
    if open.len() >= shared.max_connections + 8 {
        return Err(io::Error::other("too many connections"));
    }
    let handle = Handle {
        id,
        secret: i32::from_be_bytes(secret),
        run: RunSlot::default(),
        refused: open.len() >= shared.max_connections,
    };
    open.insert(
        id,
        Open {
            stream: stream.try_clone()?,
            secret: handle.secret,
            run: handle.run.clone(),
        },
    );
    drop(open);
    let shared_in = shared.clone();
    let spawned = thread::Builder::new()
        .name(format!("nql-serve-{id}"))
        .stack_size(STACK_BYTES)
        .spawn(move || {
            // Forgets the connection however the thread ends.
            struct Forget<'a>(&'a Shared, u32);
            impl Drop for Forget<'_> {
                fn drop(&mut self) {
                    lock(&self.0.open).remove(&self.1);
                }
            }
            let _forget = Forget(&shared_in, id);
            // A shutdown before the insert above did not see this one.
            if !shared_in.stopped.load(Ordering::SeqCst) {
                let _ = stream.set_nodelay(true);
                answer(&shared_in, stream, &handle);
            }
        });
    if spawned.is_err() {
        lock(&shared.open).remove(&id);
    }
    spawned
}

impl Server {
    /// The address of the Postgres protocol.
    pub fn local_addr(&self) -> SocketAddr {
        self.local
    }

    /// The address of HTTP, where it was asked for.
    pub fn http_addr(&self) -> Option<SocketAddr> {
        self.http_local
    }

    pub fn shutdown_handle(&self) -> ShutdownHandle {
        ShutdownHandle {
            shared: self.shared.clone(),
            addresses: std::iter::once(self.local).chain(self.http_local).collect(),
        }
    }

    /// Answers connections until a shutdown, then waits for their threads.
    pub fn run(&self) {
        thread::scope(|scope| {
            if let Some(listener) = &self.http {
                scope.spawn(move || accept(&self.shared, listener, http::answer));
            }
            accept(&self.shared, &self.postgres, connection::answer);
        });
    }
}
