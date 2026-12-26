//! `POST /query` with a query as the body, and `GET /schema`: one request per
//! connection.

use std::io::{self, BufRead, BufReader, BufWriter, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::Arc;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use nql::package::prelude::{primitive, NqlType, Value};
use nql::package::Run;
use nql::session::Prepared;
use nql::types::element::{Kind, PrimitiveType};
use nql_json::{to_json, Style};

use crate::cursor;
use crate::protocol::ErrorReply;
use crate::scram::same;
use crate::server::{lock, Handle, Shared};
use crate::socket::Socket;

const MAX_HEAD: u64 = 64 << 10;
const MAX_BODY: usize = 1 << 20;

struct Request {
    method: String,
    path: String,
    parameters: String,
    host: String,
    accept: String,
    authorization: String,
    /// Each `Origin` header.
    origins: Vec<String>,
    /// Whether `Sec-Fetch-Site` says another site asks.
    cross_site: bool,
    body: Vec<u8>,
}

fn bad(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn read_request(input: &mut BufReader<Socket>) -> io::Result<Request> {
    let mut head = input.by_ref().take(MAX_HEAD);
    let line = |head: &mut io::Take<&mut BufReader<Socket>>| {
        let mut line = String::new();
        head.read_line(&mut line)?;
        if !line.ends_with('\n') {
            return Err(bad("the request ends early or is too long"));
        }
        line.truncate(line.trim_end().len());
        Ok(line)
    };
    let first = line(&mut head)?;
    let mut words = first.split(' ');
    let method = words.next().unwrap_or("").to_string();
    let target = words.next().ok_or_else(|| bad("no path"))?;
    let (path, parameters) = target.split_once('?').unwrap_or((target, ""));
    let mut request = Request {
        method,
        path: path.to_string(),
        parameters: parameters.to_string(),
        host: String::new(),
        accept: String::new(),
        authorization: String::new(),
        origins: Vec::new(),
        cross_site: false,
        body: Vec::new(),
    };
    let mut length = 0;
    let mut wants_continue = false;
    loop {
        let header = line(&mut head)?;
        if header.is_empty() {
            break;
        }
        let Some((name, value)) = header.split_once(':') else {
            return Err(bad("a header without ':'"));
        };
        let value = value.trim();
        match name.to_ascii_lowercase().as_str() {
            "host" => request.host = value.to_string(),
            "accept" => request.accept = value.to_string(),
            "authorization" => request.authorization = value.to_string(),
            "origin" => request.origins.push(value.to_string()),
            "sec-fetch-site" => request.cross_site |= value.eq_ignore_ascii_case("cross-site"),
            "content-length" => length = value.parse().map_err(|_| bad("a wrong length"))?,
            "transfer-encoding" => return Err(bad("send the body with a Content-Length")),
            "expect" => wants_continue = value.eq_ignore_ascii_case("100-continue"),
            _ => {}
        }
    }
    if length > MAX_BODY {
        return Err(bad("the body is too long"));
    }
    if wants_continue {
        input
            .get_mut()
            .write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
    }
    request.body = vec![0; length];
    input.read_exact(&mut request.body)?;
    Ok(request)
}

/// Whether the client gave the password, as Bearer or Basic.
fn authorized(header: &str, password: &str) -> bool {
    let (scheme, value) = header.split_once(' ').unwrap_or((header, ""));
    let given = match scheme.to_ascii_lowercase().as_str() {
        "bearer" => value.as_bytes().to_vec(),
        "basic" => {
            let pair = BASE64.decode(value).unwrap_or_default();
            let colon = pair.iter().position(|b| *b == b':');
            colon.map_or(Vec::new(), |i| pair[i + 1..].to_vec())
        }
        _ => return false,
    };
    same(&given, password.as_bytes())
}

/// Whether a `Host` header names this machine. A web page that points its own
/// name at 127.0.0.1 does not pass.
fn is_local(host: &str) -> bool {
    let name = match host.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or(""),
        None => host.rsplit_once(':').map_or(host, |(name, _)| name),
    };
    name.eq_ignore_ascii_case("localhost")
        || name
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// Whether a web page of another origin asks. A browser says where the page is
/// from; this server has no pages, so only its own address is its own.
fn is_foreign(request: &Request) -> bool {
    let own = |origin: &String| {
        let authority = origin
            .strip_prefix("http://")
            .or_else(|| origin.strip_prefix("https://"));
        authority.is_some_and(|a| a.eq_ignore_ascii_case(&request.host))
    };
    request.cross_site || !request.origins.iter().all(own)
}

fn respond(out: &mut impl Write, status: &str, content_type: &str, body: &str) -> io::Result<()> {
    write!(
        out,
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\n\
         Connection: close\r\n",
        body.len()
    )?;
    if status.starts_with("401") {
        out.write_all(b"WWW-Authenticate: Basic realm=\"nql\"\r\n")?;
    }
    write!(out, "\r\n{body}")?;
    out.flush()
}

fn text_json(text: &str) -> String {
    let ty = primitive(&PrimitiveType::new("text"));
    to_json(&ty, &Value::Text(text.into()), Style::Compact)
}

/// `{"error": {"message": …, "code": …, "position": …}}`.
fn error_json(error: &ErrorReply) -> String {
    let mut json = format!(
        "{{\"error\":{{\"message\":{},\"code\":\"{}\"",
        text_json(&error.message),
        error.code
    );
    if let Some(position) = error.position {
        json.push_str(&format!(",\"position\":{position}"));
    }
    json.push_str("}}\n");
    json
}

fn respond_error(out: &mut impl Write, status: &str, error: &ErrorReply) -> io::Result<()> {
    respond(out, status, "application/json", &error_json(error))
}

fn chunk(out: &mut impl Write, data: &str) -> io::Result<()> {
    if !data.is_empty() {
        write!(out, "{:x}\r\n{data}\r\n", data.len())?;
    }
    Ok(())
}

pub(crate) fn answer(shared: &Arc<Shared>, stream: TcpStream, handle: &Handle) {
    // An error here is a client that is gone.
    let _ = handle_request(shared, &stream, handle);
    let _ = stream.shutdown(Shutdown::Write);
}

fn handle_request(shared: &Shared, stream: &TcpStream, handle: &Handle) -> io::Result<()> {
    let mut input = BufReader::new(Socket::new(stream, shared.client_timeout)?);
    let mut out = BufWriter::new(Socket::new(stream, shared.client_timeout)?);
    let request = match read_request(&mut input) {
        Ok(request) => request,
        Err(error) => {
            let error = ErrorReply::new("08P01", error.to_string());
            return respond_error(&mut out, "400 Bad Request", &error);
        }
    };
    if handle.refused {
        let error = ErrorReply::new("53300", "too many connections");
        return respond_error(&mut out, "503 Service Unavailable", &error);
    }
    // Before the password: a browser sends one it remembers by itself.
    if is_foreign(&request) {
        let error = ErrorReply::new("28000", "a web page of another origin may not ask");
        return respond_error(&mut out, "403 Forbidden", &error);
    }
    match &shared.password {
        Some(password) if !authorized(&request.authorization, password) => {
            let error = ErrorReply::new("28P01", "a password is needed");
            return respond_error(&mut out, "401 Unauthorized", &error);
        }
        None if !is_local(&request.host) => {
            let error = ErrorReply::new("28000", "without a password, ask as localhost");
            return respond_error(&mut out, "403 Forbidden", &error);
        }
        _ => {}
    }
    match (request.method.as_str(), request.path.as_str()) {
        ("GET", "/schema") => schema(shared, &mut out),
        ("POST", "/query") => query(shared, handle, &request, &mut out),
        _ => {
            let error = ErrorReply::new("42704", "there is POST /query and GET /schema");
            respond_error(&mut out, "404 Not Found", &error)
        }
    }
}

/// `{"names": [{"name", "type"} or {"name", "error"}], "text": …}`.
fn schema(shared: &Shared, out: &mut impl Write) -> io::Result<()> {
    let schema = shared.session.schema();
    let names: Vec<String> = schema
        .roots
        .iter()
        .map(|(name, ty)| {
            let (key, value) = match ty {
                Ok(ty) => ("type", type_text(ty)),
                Err(error) => ("error", error.clone()),
            };
            format!(
                "{{\"name\":{},\"{key}\":{}}}",
                text_json(name),
                text_json(&value)
            )
        })
        .collect();
    let body = format!(
        "{{\"names\":[{}],\"text\":{}}}\n",
        names.join(","),
        text_json(&schema.to_string())
    );
    respond(out, "200 OK", "application/json", &body)
}

/// A type as `list(commit)`; a record with a name is named.
fn type_text(ty: &NqlType) -> String {
    let mut text = match &ty.kind {
        Kind::Primitive(p) => p.qualified_name().to_string(),
        Kind::List(list) => format!("list({})", type_text(&list.item)),
        Kind::Struct(record) => match &record.name {
            Some(name) => name.to_string(),
            None => {
                let fields: Vec<String> = record
                    .fields
                    .iter()
                    .map(|f| format!("{}: {}", f.name, type_text(&f.ty)))
                    .collect();
                format!("struct({})", fields.join(", "))
            }
        },
    };
    if ty.optional {
        text.push('?');
    }
    text
}

fn query(
    shared: &Shared,
    handle: &Handle,
    request: &Request,
    out: &mut impl Write,
) -> io::Result<()> {
    let Ok(text) = std::str::from_utf8(&request.body) else {
        let error = ErrorReply::new("22021", "the query is not UTF-8");
        return respond_error(out, "400 Bad Request", &error);
    };
    // A newline at the end of a file is not part of the query.
    let text = text.trim_end();
    let text = text.strip_suffix(';').unwrap_or(text).trim_end();
    let prepared = match cursor::prepare(&shared.session, text) {
        Ok(prepared) => prepared,
        Err(error) => return respond_error(out, status_of(&error), &error),
    };
    let lines = request.accept.contains("ndjson")
        || request.parameters.split('&').any(|p| p == "format=ndjson");
    let run = Run::new();
    *lock(&handle.run) = Some(run.clone());
    let sent = send(&prepared, text, &run, lines, out);
    *lock(&handle.run) = None;
    sent
}

fn status_of(error: &ErrorReply) -> &'static str {
    match error.code {
        "XX000" => "500 Internal Server Error",
        "58000" => "502 Bad Gateway",
        _ => "400 Bad Request",
    }
}

/// The result as JSON, or a row per line. An error before the first rows is a
/// status; after them, a last line says it and the response is left unended,
/// so that no client takes it for whole.
fn send(
    prepared: &Prepared,
    query: &str,
    run: &Run,
    lines: bool,
    out: &mut impl Write,
) -> io::Result<()> {
    let ty = prepared.ty();
    let (row_type, is_list) = match &ty.kind {
        Kind::List(list) => (&*list.item, true),
        _ => (ty, false),
    };
    let array = is_list && !lines;
    let content_type = if lines {
        "application/x-ndjson"
    } else {
        "application/json"
    };
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nTransfer-Encoding: chunked\r\n\
         Connection: close\r\n\r\n"
    );
    let mut started = false;
    let mut rows_sent = 0u64;
    let mut failed = false;
    let mut result: io::Result<()> = Ok(());
    cursor::each_batch(prepared, query, run, |batch| {
        result = (|| match batch {
            Err(error) => {
                failed = true;
                if started {
                    chunk(out, &format!("\n{}", error_json(&error)))?;
                    out.flush()
                } else {
                    respond_error(out, status_of(&error), &error)
                }
            }
            Ok(rows) => {
                let mut text = String::new();
                if !started {
                    started = true;
                    out.write_all(head.as_bytes())?;
                    if array {
                        text.push('[');
                    }
                }
                for row in rows {
                    if array && rows_sent > 0 {
                        text.push(',');
                    }
                    text.push_str(&to_json(row_type, &row, Style::Compact));
                    if !array {
                        text.push('\n');
                    }
                    rows_sent += 1;
                    if text.len() > 1 << 16 {
                        chunk(out, &text)?;
                        text.clear();
                    }
                }
                chunk(out, &text)?;
                out.flush()
            }
        })();
        result.is_ok()
    });
    result?;
    if failed {
        return Ok(());
    }
    if !started {
        // No rows at all.
        out.write_all(head.as_bytes())?;
        if array {
            chunk(out, "[")?;
        } else if !is_list {
            chunk(out, "null\n")?;
        }
    }
    if array {
        chunk(out, "]\n")?;
    }
    out.write_all(b"0\r\n\r\n")?;
    out.flush()
}
