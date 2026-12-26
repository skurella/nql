//! One Postgres client: startup, authentication and its queries.

use std::collections::HashMap;
use std::io::{self, BufReader};
use std::net::TcpStream;
use std::sync::Arc;

use nql::package::Run;
use nql::session::Prepared;
use nql::types::value::Value;

use crate::columns::Shape;
use crate::compat::{self, Answer, Client, Effect, SERVER_VERSION};
use crate::cursor::{self, guard, Cursor};
use crate::encode::{data_row, row_description, Formats};
use crate::protocol::{read_message, read_untagged, ErrorReply, Fields, Out};
use crate::scram;
use crate::server::{lock, Handle, Shared};
use crate::socket::Socket;

const VERSION_3: i32 = 3 << 16;
const CANCEL_REQUEST: i32 = 80_877_102;
const SSL_REQUEST: i32 = 80_877_103;
const GSS_REQUEST: i32 = 80_877_104;

/// Rows between looks for a cancel while a large batch is sent.
const CANCEL_EVERY: usize = 256;

/// What a query text is, once looked at.
enum Statement {
    Empty,
    /// A planned query, its rows' columns and its text.
    Query(Arc<Prepared>, Shape, Arc<str>),
    Fixed(Box<Answer>),
}

impl Statement {
    fn shape(&self) -> Option<&Shape> {
        match self {
            Statement::Empty => None,
            Statement::Query(_, shape, _) => Some(shape),
            Statement::Fixed(answer) => answer.shape.as_ref(),
        }
    }
}

/// A bound statement, and how far it has been run.
struct Portal {
    statement: Arc<Statement>,
    formats: Formats,
    cursor: Option<Cursor>,
    done: bool,
}

struct Connection<'a> {
    shared: &'a Shared,
    handle: &'a Handle,
    input: BufReader<Socket>,
    out: Out,
    client: Client,
    in_transaction: bool,
    statements: HashMap<String, Arc<Statement>>,
    portals: HashMap<String, Portal>,
}

/// How sending a result ended: `Err` where the connection is lost, the inner
/// `Err` where the query failed.
type Sent<T> = io::Result<Result<T, ErrorReply>>;

pub(crate) fn answer(shared: &Arc<Shared>, stream: TcpStream, handle: &Handle) {
    let socket = || Socket::new(&stream, shared.client_timeout);
    let (Ok(read_half), Ok(write_half)) = (socket(), socket()) else {
        return;
    };
    let mut connection = Connection {
        shared,
        handle,
        input: BufReader::new(read_half),
        out: Out::new(write_half),
        client: Client {
            user: String::new(),
            database: String::new(),
        },
        in_transaction: false,
        statements: HashMap::new(),
        portals: HashMap::new(),
    };
    // An error here is a client that is gone or does not speak the protocol.
    if let Ok(true) = connection.start() {
        let _ = connection.serve();
    }
}

impl Connection<'_> {
    /// Startup up to the first ReadyForQuery; false: there is nothing to serve.
    fn start(&mut self) -> io::Result<bool> {
        let (version, parameters) = loop {
            let body = read_untagged(&mut self.input, 10_000)?;
            let mut fields = Fields(&body);
            match fields.i32()? {
                SSL_REQUEST | GSS_REQUEST => self.out.byte(b'N')?,
                CANCEL_REQUEST => {
                    let id = fields.i32()? as u32;
                    self.shared.cancel(id, fields.i32()?);
                    return Ok(false);
                }
                version => {
                    let mut parameters = HashMap::new();
                    if version >> 16 == 3 {
                        loop {
                            let name = fields.name()?;
                            if name.is_empty() {
                                break;
                            }
                            parameters.insert(name, fields.name()?);
                        }
                    }
                    break (version, parameters);
                }
            }
        };
        if version >> 16 != 3 {
            let error = ErrorReply::new("0A000", "only protocol version 3 is spoken");
            self.out.fatal(&error)?;
            return Ok(false);
        }
        // A later minor version, or options of the protocol: say there are none.
        let options: Vec<&String> = parameters
            .keys()
            .filter(|name| name.starts_with("_pq_."))
            .collect();
        if version != VERSION_3 || !options.is_empty() {
            self.out.message(b'v', |body| {
                body.extend(0i32.to_be_bytes());
                body.extend((options.len() as i32).to_be_bytes());
                for option in &options {
                    crate::protocol::put_cstr(body, option);
                }
            })?;
        }
        if self.handle.refused {
            let error = ErrorReply::new("53300", "too many connections");
            self.out.fatal(&error)?;
            return Ok(false);
        }
        self.client.user = parameters.get("user").cloned().unwrap_or_default();
        self.client.database = parameters
            .get("database")
            .cloned()
            .unwrap_or_else(|| self.client.user.clone());

        if let Some(password) = &self.shared.password {
            if !self.authenticate(password)? {
                let error = ErrorReply::new(
                    "28P01",
                    format!(
                        "password authentication failed for user \"{}\"",
                        self.client.user
                    ),
                );
                self.out.fatal(&error)?;
                return Ok(false);
            }
        }
        self.out
            .message(b'R', |body| body.extend(0i32.to_be_bytes()))?;
        let application = parameters.get("application_name");
        let application = application.map_or("", String::as_str);
        for (name, value) in [
            ("server_version", SERVER_VERSION),
            ("server_encoding", "UTF8"),
            ("client_encoding", "UTF8"),
            ("DateStyle", "ISO, MDY"),
            ("IntervalStyle", "postgres"),
            ("TimeZone", "UTC"),
            ("integer_datetimes", "on"),
            ("standard_conforming_strings", "on"),
            ("application_name", application),
        ] {
            self.out.parameter(name, value)?;
        }
        let (id, secret) = (self.handle.id as i32, self.handle.secret);
        self.out.message(b'K', |body| {
            body.extend(id.to_be_bytes());
            body.extend(secret.to_be_bytes());
        })?;
        self.ready()?;
        self.input.get_mut().patient()?;
        Ok(true)
    }

    fn authentication(&mut self, code: i32, data: &[u8]) -> io::Result<()> {
        self.out.message(b'R', |body| {
            body.extend(code.to_be_bytes());
            body.extend_from_slice(data);
        })?;
        self.out.flush()
    }

    /// SCRAM-SHA-256; false: the client does not know the password.
    fn authenticate(&mut self, password: &str) -> io::Result<bool> {
        let mechanisms = format!("{}\0\0", scram::MECHANISM);
        self.authentication(10, mechanisms.as_bytes())?;
        let (tag, body) = read_message(&mut self.input)?;
        let mut fields = Fields(&body);
        if tag != b'p' || fields.cstr()? != scram::MECHANISM.as_bytes() {
            return Ok(false);
        }
        let length = fields.i32()?;
        let first = fields.bytes(length.max(0) as usize)?;
        let Some(exchange) = std::str::from_utf8(first)
            .ok()
            .and_then(scram::Exchange::start)
        else {
            return Ok(false);
        };
        self.authentication(11, exchange.server_first().as_bytes())?;
        let (tag, body) = read_message(&mut self.input)?;
        if tag != b'p' {
            return Ok(false);
        }
        let last = std::str::from_utf8(&body).ok();
        let Some(proof) = last.and_then(|last| exchange.finish(last, password)) else {
            return Ok(false);
        };
        self.authentication(12, proof.as_bytes())?;
        Ok(true)
    }

    fn ready(&mut self) -> io::Result<()> {
        let status = if self.in_transaction { b'T' } else { b'I' };
        self.out.ready(status)
    }

    fn serve(&mut self) -> io::Result<()> {
        // After an error in the extended protocol, all is skipped to a Sync.
        let mut skipping = false;
        loop {
            let (tag, body) = read_message(&mut self.input)?;
            match tag {
                b'X' => return Ok(()),
                b'S' => {
                    skipping = false;
                    if !self.in_transaction {
                        self.portals.clear();
                    }
                    self.ready()?;
                }
                b'Q' => {
                    skipping = false;
                    self.simple(&body)?;
                    self.ready()?;
                }
                _ if skipping => {}
                b'H' => self.out.flush()?,
                b'P' | b'B' | b'D' | b'E' | b'C' => {
                    if let Err(error) = self.extended(tag, Fields(&body))? {
                        self.out.error(&error)?;
                        self.out.flush()?;
                        skipping = true;
                    }
                }
                // Copy data after a refused COPY is ignored.
                b'd' | b'c' | b'f' => {}
                _ => {
                    let error = ErrorReply::new("08P01", "a message this server does not take");
                    return self.out.fatal(&error);
                }
            }
        }
    }

    fn query_text(bytes: &[u8]) -> Result<&str, ErrorReply> {
        std::str::from_utf8(bytes).map_err(|_| ErrorReply::new("22021", "the query is not UTF-8"))
    }

    /// The statements of a query text: one, except for several session
    /// statements in one message.
    fn statements_of(&self, text: &str) -> Result<Vec<Statement>, ErrorReply> {
        // NQL has no `;`, and clients add one.
        let text = text.trim_end();
        let query = text.strip_suffix(';').unwrap_or(text).trim_end();
        if query.trim().is_empty() {
            return Ok(vec![Statement::Empty]);
        }
        let session = &self.shared.session;
        let error = match cursor::prepare(session, query) {
            Ok(prepared) => {
                let shape = Shape::of(prepared.ty());
                return Ok(vec![Statement::Query(
                    Arc::new(prepared),
                    shape,
                    query.into(),
                )]);
            }
            Err(error) => error,
        };
        match guard(|| compat::answers(query, &self.client, session))? {
            Some(answers) => Ok(answers
                .into_iter()
                .map(|answer| Statement::Fixed(Box::new(answer)))
                .collect()),
            None if has_parameters(query) => Err(ErrorReply::new(
                "0A000",
                "NQL has no parameters such as $1: put the values in the query",
            )),
            None => Err(guard(|| compat::explain(query, error, session))?),
        }
    }

    fn simple(&mut self, body: &[u8]) -> io::Result<()> {
        // A simple query ends the unnamed statement and portal.
        self.statements.remove("");
        self.portals.remove("");
        let text = Self::query_text(Fields(body).cstr()?);
        let statements = match text.and_then(|text| self.statements_of(text)) {
            Ok(statements) => statements,
            Err(error) => return self.out.error(&error),
        };
        for statement in statements {
            if matches!(statement, Statement::Empty) {
                return self.out.empty(b'I');
            }
            let formats = Formats::default();
            if let Some(shape) = statement.shape() {
                row_description(&mut self.out, shape, &formats)?;
            }
            let mut portal = Portal {
                statement: Arc::new(statement),
                formats,
                cursor: None,
                done: false,
            };
            if let Err(error) = self.execute(&mut portal, 0)? {
                return self.out.error(&error);
            }
        }
        Ok(())
    }

    fn extended(&mut self, tag: u8, mut fields: Fields) -> Sent<()> {
        match tag {
            b'P' => {
                let name = fields.name()?;
                let text = fields.cstr()?;
                if fields.count()? > 0 {
                    return Ok(Err(no_parameters()));
                }
                let statements = Self::query_text(text).and_then(|t| self.statements_of(t));
                let mut statements = match statements {
                    Ok(statements) => statements,
                    Err(error) => return Ok(Err(error)),
                };
                if statements.len() > 1 {
                    return Ok(Err(ErrorReply::new(
                        "42601",
                        "cannot insert multiple commands into a prepared statement",
                    )));
                }
                let statement = statements.pop().unwrap_or(Statement::Empty);
                self.statements.insert(name, Arc::new(statement));
                self.out.empty(b'1')?;
            }
            b'B' => {
                let portal = fields.name()?;
                let name = fields.name()?;
                for _ in 0..fields.count()? {
                    fields.i16()?;
                }
                if fields.count()? > 0 {
                    return Ok(Err(no_parameters()));
                }
                let formats = (0..fields.count()?)
                    .map(|_| fields.i16())
                    .collect::<io::Result<Vec<_>>>()?;
                let Some(statement) = self.statements.get(&name) else {
                    return Ok(Err(no_statement(&name)));
                };
                let bound = Portal {
                    statement: statement.clone(),
                    formats: Formats(formats),
                    cursor: None,
                    done: false,
                };
                self.portals.insert(portal, bound);
                self.out.empty(b'2')?;
            }
            b'D' => {
                let kind = fields.u8()?;
                let name = fields.name()?;
                let (statement, formats) = if kind == b'S' {
                    let Some(statement) = self.statements.get(&name) else {
                        return Ok(Err(no_statement(&name)));
                    };
                    // No parameters.
                    self.out
                        .message(b't', |body| body.extend(0i16.to_be_bytes()))?;
                    (statement.clone(), Formats::default())
                } else {
                    let Some(portal) = self.portals.get(&name) else {
                        return Ok(Err(no_portal(&name)));
                    };
                    (portal.statement.clone(), portal.formats.clone())
                };
                match statement.shape() {
                    Some(shape) => row_description(&mut self.out, shape, &formats)?,
                    None => self.out.empty(b'n')?,
                }
            }
            b'E' => {
                let name = fields.name()?;
                let max = fields.i32()?.max(0) as u64;
                let Some(mut portal) = self.portals.remove(&name) else {
                    return Ok(Err(no_portal(&name)));
                };
                let sent = self.execute(&mut portal, max)?;
                self.portals.insert(name, portal);
                return Ok(sent);
            }
            b'C' => {
                let kind = fields.u8()?;
                let name = fields.name()?;
                if kind == b'S' {
                    self.statements.remove(&name);
                } else {
                    self.portals.remove(&name);
                }
                self.out.empty(b'3')?;
            }
            _ => unreachable!("an extended protocol message"),
        }
        Ok(Ok(()))
    }

    /// Sends a portal's rows, at most `max` of them where it is not 0, and how
    /// it ended.
    fn execute(&mut self, portal: &mut Portal, max: u64) -> Sent<()> {
        let statement = portal.statement.clone();
        match &*statement {
            Statement::Empty => self.out.empty(b'I')?,
            Statement::Fixed(answer) => {
                if let Some(shape) = &answer.shape {
                    for row in answer.rows.iter().filter(|_| !portal.done) {
                        if let Err(error) = data_row(&mut self.out, shape, &portal.formats, row)? {
                            return Ok(Err(error));
                        }
                    }
                }
                portal.done = true;
                match answer.effect {
                    Effect::None => {}
                    Effect::Begin => self.in_transaction = true,
                    Effect::End => self.in_transaction = false,
                    Effect::Discard => self.statements.clear(),
                }
                self.out.command_complete(&answer.tag)?;
            }
            Statement::Query(..) if portal.done => self.out.command_complete("SELECT 0")?,
            Statement::Query(prepared, shape, query) => {
                // A run for each Execute, or the cursor's, open to a cancel.
                let run = match &portal.cursor {
                    Some(cursor) => cursor.run().clone(),
                    None => Run::new(),
                };
                *lock(&self.handle.run) = Some(run.clone());
                let sent = if max == 0 && portal.cursor.is_none() {
                    self.send_all(prepared, query, shape, &portal.formats, &run)
                } else {
                    self.send_some(prepared, query, shape, portal, max, run)
                };
                *lock(&self.handle.run) = None;
                match sent? {
                    Ok(Some(count)) => {
                        portal.done = true;
                        portal.cursor = None;
                        self.out.command_complete(&format!("SELECT {count}"))?;
                    }
                    // PortalSuspended: there may be more.
                    Ok(None) => self.out.empty(b's')?,
                    Err(error) => {
                        portal.done = true;
                        portal.cursor = None;
                        return Ok(Err(error));
                    }
                }
            }
        }
        Ok(Ok(()))
    }

    /// The whole result, on this thread; its number of rows.
    fn send_all(
        &mut self,
        prepared: &Prepared,
        query: &str,
        shape: &Shape,
        formats: &Formats,
        run: &Run,
    ) -> Sent<Option<u64>> {
        let out = &mut self.out;
        let mut count = 0;
        let mut ended: Sent<()> = Ok(Ok(()));
        cursor::each_batch(prepared, query, run, |batch| {
            ended = batch.map_or_else(
                |error| Ok(Err(error)),
                |rows| {
                    for row in rows.into_iter().flat_map(|row| shape.split(row)) {
                        if let Err(error) = send_row(out, shape, formats, &row, &mut count, run)? {
                            return Ok(Err(error));
                        }
                    }
                    // The client sees each batch as it is made.
                    out.flush()?;
                    Ok(Ok(()))
                },
            );
            matches!(ended, Ok(Ok(())))
        });
        Ok(match ended? {
            Ok(()) if run.is_cancelled() => Err(ErrorReply::cancelled()),
            Ok(()) => Ok(Some(count)),
            Err(error) => Err(error),
        })
    }

    /// Up to `max` rows of the portal's cursor; None where it has more.
    fn send_some(
        &mut self,
        prepared: &Arc<Prepared>,
        query: &Arc<str>,
        shape: &Shape,
        portal: &mut Portal,
        max: u64,
        run: Run,
    ) -> Sent<Option<u64>> {
        let cursor = match &mut portal.cursor {
            Some(cursor) => cursor,
            empty => match Cursor::start(prepared.clone(), query.clone(), run.clone()) {
                Ok(cursor) => empty.insert(cursor),
                Err(error) => return Ok(Err(error)),
            },
        };
        let mut count = 0;
        while max == 0 || count < max {
            if let Some(row) = cursor.rows.pop_front() {
                let formats = &portal.formats;
                if let Err(error) = send_row(&mut self.out, shape, formats, &row, &mut count, &run)?
                {
                    return Ok(Err(error));
                }
                continue;
            }
            match cursor.next_batch() {
                Some(Ok(rows)) => {
                    cursor
                        .rows
                        .extend(rows.into_iter().flat_map(|row| shape.split(row)));
                }
                Some(Err(error)) => return Ok(Err(error)),
                None => return Ok(Ok(Some(count))),
            }
        }
        Ok(Ok(None))
    }
}

fn send_row(
    out: &mut Out,
    shape: &Shape,
    formats: &Formats,
    row: &Value,
    count: &mut u64,
    run: &Run,
) -> Sent<()> {
    if (*count as usize).is_multiple_of(CANCEL_EVERY) && run.is_cancelled() {
        return Ok(Err(ErrorReply::cancelled()));
    }
    *count += 1;
    data_row(out, shape, formats, row)
}

/// Whether `query` holds a `$1`.
fn has_parameters(query: &str) -> bool {
    query
        .as_bytes()
        .windows(2)
        .any(|w| w[0] == b'$' && w[1].is_ascii_digit())
}

fn no_parameters() -> ErrorReply {
    ErrorReply::new(
        "0A000",
        "this server takes no parameters: put the values in the query",
    )
}

fn no_statement(name: &str) -> ErrorReply {
    ErrorReply::new(
        "26000",
        format!("prepared statement \"{name}\" does not exist"),
    )
}

fn no_portal(name: &str) -> ErrorReply {
    ErrorReply::new("34000", format!("portal \"{name}\" does not exist"))
}
