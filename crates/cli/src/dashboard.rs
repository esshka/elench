//! A local web page that shows a memory while a server uses it. It only reads the store.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use elench_runtime::observe::Filter;
use serde_json::{Value, json};

mod memory;
use memory::Memory;

const PORT: u16 = 4766;
/// The default store files of the server and of its guides.
const STORES: [&str; 4] = [
    ".elench/elench.redb",
    ".elench/local.redb",
    "elench.redb",
    "elench-local.redb",
];
/// The browser also sends the cookies of all other pages of this computer.
const REQUEST: u64 = 1024 * 1024;
const USAGE: &str = "usage: elench dashboard [--store STORE] [--port PORT]
Without --store: the variable ELENCH_STORE, then the first of .elench/elench.redb,
.elench/local.redb, elench.redb and elench-local.redb. The default port is 4766.";

pub fn run(mut args: impl Iterator<Item = String>) -> Result<(), String> {
    let mut store = None;
    let mut port = None;
    while let Some(name) = args.next() {
        if name == "--help" || name == "-h" {
            println!("{USAGE}");
            return Ok(());
        }
        let value = args.next().filter(|value| !value.is_empty()).ok_or(USAGE)?;
        match name.as_str() {
            "--store" => store = Some(PathBuf::from(value)),
            "--port" => port = Some(value.parse::<u16>().map_err(|_| USAGE)?),
            _ => return Err(USAGE.into()),
        }
    }
    let store = store
        .or_else(|| {
            // As in the server, a variable with no text is the same as no variable.
            let store = std::env::var_os("ELENCH_STORE").filter(|store| !store.is_empty());
            store.map(PathBuf::from)
        })
        .or_else(|| STORES.iter().map(PathBuf::from).find(|path| path.exists()))
        .ok_or_else(|| format!("no store file here: give its path with --store. {USAGE}"))?;
    let bind = |port| TcpListener::bind((Ipv4Addr::LOCALHOST, port));
    let listener = match port {
        Some(port) => bind(port),
        // A second dashboard gets a free port.
        None => bind(PORT).or_else(|_| bind(0)),
    }
    .map_err(|error| format!("cannot open the port: {error}"))?;
    let address = listener.local_addr().map_err(|error| error.to_string())?;
    // A launcher can close the pipe after it read the address. The page continues.
    let _ = writeln!(
        io::stdout(),
        "Elench dashboard: http://{address}/\nStore: {}. Press Ctrl-C to stop.",
        store.display()
    );

    let memory = Arc::new(Memory::new(store));
    for stream in listener.incoming().flatten() {
        let memory = Arc::clone(&memory);
        // An error is a closed connection, or a computer with no free thread.
        let _ = std::thread::Builder::new().spawn(move || {
            let _ = answer(&stream, &memory);
        });
    }
    Ok(())
}

struct Reply {
    status: &'static str,
    kind: &'static str,
    body: Vec<u8>,
}

fn text(kind: &'static str, body: &str) -> Reply {
    Reply {
        status: "200 OK",
        kind,
        body: body.into(),
    }
}

fn refuse(status: &'static str, message: &str) -> Reply {
    Reply {
        status,
        kind: "application/json",
        body: json!({ "error": message }).to_string().into(),
    }
}

fn answer(stream: &TcpStream, memory: &Memory) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(30)))?;
    let mut input = BufReader::new(stream.take(REQUEST));
    let mut line = || -> io::Result<String> {
        let mut bytes = Vec::new();
        input.read_until(b'\n', &mut bytes)?;
        // A cookie of a different page can have any bytes.
        Ok(String::from_utf8_lossy(&bytes).trim_end().to_string())
    };
    let request = line()?;
    let mut host = None;
    loop {
        let line = line()?;
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("host")
        {
            host = Some(value.trim().to_string());
        }
    }
    let reply = if host.as_deref().is_some_and(is_this_computer) {
        route(&request, memory)
    } else {
        // A web page can point its own name to 127.0.0.1 and then read the answers.
        refuse("403 Forbidden", "open the dashboard at 127.0.0.1")
    };
    let mut out = stream;
    write!(
        out,
        "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\
         Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n\
         Cross-Origin-Resource-Policy: same-origin\r\nReferrer-Policy: no-referrer\r\n\
         Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self'; \
         img-src data:; connect-src 'self'; base-uri 'none'; form-action 'none'; \
         frame-ancestors 'none'\r\n\r\n",
        reply.status,
        reply.kind,
        reply.body.len()
    )?;
    out.write_all(&reply.body)
}

fn is_this_computer(host: &str) -> bool {
    let name = host.rsplit_once(':').map_or(host, |(name, _)| name);
    name == "127.0.0.1" || name.eq_ignore_ascii_case("localhost")
}

fn route(request: &str, memory: &Memory) -> Reply {
    let mut words = request.split(' ');
    let (Some("GET"), Some(target)) = (words.next(), words.next()) else {
        return refuse("405 Method Not Allowed", "the dashboard only reads");
    };
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let param = |name: &str| {
        query
            .split('&')
            .filter_map(|pair| pair.split_once('='))
            .find(|(key, _)| *key == name)
            .map(|(_, value)| decode(value))
            .unwrap_or_default()
    };
    let limit = |default: usize| param("limit").parse().unwrap_or(default).min(1000);
    let found: Result<Value, String> = match path {
        "/" => {
            return text(
                "text/html; charset=utf-8",
                include_str!("dashboard/index.html"),
            );
        }
        "/style.css" => {
            return text(
                "text/css; charset=utf-8",
                include_str!("dashboard/style.css"),
            );
        }
        "/app.js" => {
            return text(
                "text/javascript; charset=utf-8",
                include_str!("dashboard/app.js"),
            );
        }
        "/api/state" => Ok(memory.state(&param("version"))),
        "/api/history" => memory.history(param("before").parse().ok(), limit(10)),
        "/api/items" => {
            let (query, kind, state) = (param("q"), param("kind"), param("state"));
            let filter = Filter {
                query: &query,
                kind: &kind,
                state: &state,
            };
            memory.items(filter, limit(50))
        }
        "/api/item" => memory.item(&param("id")),
        _ => Err("no such page".into()),
    };
    match found {
        Ok(value) => text("application/json", &value.to_string()),
        Err(message) => refuse("404 Not Found", &message),
    }
}

/// The text of a query value: `%C3%A9` is `é`, and `+` is a space.
fn decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        let escape = bytes
            .get(at + 1..at + 3)
            .filter(|_| byte == b'%')
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        out.push(escape.unwrap_or(if byte == b'+' { b' ' } else { byte }));
        at += if escape.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_query_value_is_decoded() {
        assert_eq!(decode("caf%C3%A9+%2B1"), "café +1");
        assert_eq!(decode("50%"), "50%");
        assert_eq!(decode("%zz%é"), "%zz%é");
    }

    #[test]
    fn only_a_name_of_this_computer_is_accepted() {
        assert!(is_this_computer("127.0.0.1:4766") && is_this_computer("localhost"));
        assert!(
            !is_this_computer("evil.example:4766") && !is_this_computer("127.0.0.1.evil.example")
        );
    }
}
