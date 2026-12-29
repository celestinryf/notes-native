use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use crate::control::{CONTROL_FILE, MAX_LINE_BYTES};

pub const CLIENT_TIMEOUT: Duration = Duration::from_millis(60000);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub port: u16,
    pub token: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ClientReply {
    Done(Value),
    Failed { error: String, candidates: Option<Vec<Value>>, pending: bool },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliRequest {
    pub command: String,
    pub args: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliResult {
    pub code: u8,
    pub out: String,
    pub err: String,
}

pub fn read_endpoint(data_dir: &Path) -> Result<Endpoint, String> {
    let where_ = data_dir.display();
    let raw = std::fs::read_to_string(data_dir.join(CONTROL_FILE))
        .map_err(|_| format!("Notes is not running with its control channel on (no {CONTROL_FILE} in {where_}). Start Notes and try again."))?;
    let parsed: Value = serde_json::from_str(&raw).map_err(|_| format!("{CONTROL_FILE} in {where_} is not valid JSON."))?;
    let incomplete = || format!("{CONTROL_FILE} in {where_} has no port and token.");
    let Value::Object(parsed) = parsed else { return Err(incomplete()) };
    let port = parsed.get("port").and_then(Value::as_u64).and_then(|p| u16::try_from(p).ok()).ok_or_else(incomplete)?;
    let token = parsed.get("token").and_then(Value::as_str).filter(|t| !t.is_empty()).ok_or_else(incomplete)?;
    Ok(Endpoint { port, token: token.to_owned() })
}

pub fn parse_reply(line: &str) -> Result<ClientReply, String> {
    let parsed: Value = serde_json::from_str(line).map_err(|_| "Notes sent a reply that is not JSON.".to_owned())?;
    let shape = || "Notes sent a reply in an unknown shape.".to_owned();
    let Value::Object(parsed) = parsed else { return Err(shape()) };
    match parsed.get("ok") {
        Some(Value::Bool(true)) => Ok(ClientReply::Done(parsed.get("result").cloned().unwrap_or(Value::Null))),
        Some(Value::Bool(false)) => Ok(ClientReply::Failed {
            error: parsed.get("error").and_then(Value::as_str).unwrap_or("The command failed.").to_owned(),
            candidates: parsed.get("candidates").and_then(Value::as_array).cloned(),
            pending: parsed.get("pending") == Some(&Value::Bool(true)),
        }),
        _ => Err(shape()),
    }
}

pub fn send_request(endpoint: &Endpoint, command: &str, args: &Map<String, Value>, timeout: Duration) -> Result<ClientReply, String> {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, endpoint.port));
    let unreachable = |err: std::io::Error| format!("Could not reach Notes on port {}: {err}", endpoint.port);
    let mut stream = TcpStream::connect_timeout(&address, timeout).map_err(unreachable)?;
    let mut line = json!({ "token": endpoint.token, "command": command, "args": args }).to_string();
    line.push('\n');
    let closed = || "Notes closed the connection without an answer.".to_owned();
    if stream.write_all(line.as_bytes()).is_err() {
        return Err(closed());
    }
    let deadline = Instant::now() + timeout;
    let mut received: Vec<u8> = Vec::new();
    let mut chunk = [0_u8; 8 * 1024];
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err("Notes did not answer in time.".to_owned());
        }
        if stream.set_read_timeout(Some(left)).is_err() {
            return Err(closed());
        }
        match stream.read(&mut chunk) {
            Ok(0) => return Err(closed()),
            Ok(n) => received.extend_from_slice(&chunk[..n]),
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
            Err(err) if matches!(err.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => return Err("Notes did not answer in time.".to_owned()),
            Err(_) => return Err(closed()),
        }
        if received.len() > MAX_LINE_BYTES * 16 {
            return Err("Notes sent too much data.".to_owned());
        }
        if let Some(end) = received.iter().position(|b| *b == b'\n') {
            return parse_reply(&String::from_utf8_lossy(&received[..end]));
        }
    }
}

pub fn parse_cli_args(argv: &[String]) -> Result<CliRequest, String> {
    let Some((command, rest)) = argv.split_first().filter(|(c, _)| !c.is_empty() && !c.starts_with('-')) else {
        return Err("Give a command first, for example: status".to_owned());
    };
    if let [only] = rest
        && only.trim().starts_with('{')
    {
        let parsed: Value = serde_json::from_str(only).map_err(|_| "The JSON argument is not valid JSON.".to_owned())?;
        let Value::Object(args) = parsed else { return Err("The JSON argument must be an object.".to_owned()) };
        return Ok(CliRequest { command: command.clone(), args });
    }
    let mut args = Map::new();
    let mut i = 0;
    while i < rest.len() {
        let flag = &rest[i];
        let Some(name) = flag.strip_prefix("--").filter(|n| !n.is_empty()) else { return Err(format!("Expected --name value, got \"{flag}\".")) };
        match rest.get(i + 1) {
            Some(next) if !next.starts_with("--") => {
                args.insert(name.to_owned(), Value::String(next.clone()));
                i += 2;
            }
            _ => {
                args.insert(name.to_owned(), Value::Bool(true));
                i += 1;
            }
        }
    }
    Ok(CliRequest { command: command.clone(), args })
}

fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_default()
}

pub fn run_cli(argv: &[String], data_dir: &Path, timeout: Duration) -> CliResult {
    let request = match parse_cli_args(argv) {
        Ok(request) => request,
        Err(err) => return CliResult { code: 2, out: String::new(), err },
    };
    let reply = read_endpoint(data_dir).and_then(|endpoint| send_request(&endpoint, &request.command, &request.args, timeout));
    match reply {
        Ok(ClientReply::Done(result)) => CliResult { code: 0, out: pretty(&result), err: String::new() },
        Ok(ClientReply::Failed { error, candidates, pending }) => {
            let mut shown = Map::new();
            shown.insert("error".to_owned(), Value::String(error));
            if let Some(candidates) = candidates {
                shown.insert("candidates".to_owned(), Value::Array(candidates));
            }
            if pending {
                shown.insert("pending".to_owned(), Value::Bool(true));
            }
            CliResult { code: if pending { 4 } else { 1 }, out: String::new(), err: pretty(&Value::Object(shown)) }
        }
        Err(err) => CliResult { code: 3, out: String::new(), err },
    }
}
