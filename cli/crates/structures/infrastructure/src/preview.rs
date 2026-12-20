//! Read-only loopback preview. The server only answers known map URLs and
//! the source paths listed by the active targets at startup.
use crate::stack::Stack;
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    io::{self, BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, TcpListener},
    time::Duration,
};
use structures_application::generate::{Maps, Result, render};
use structures_domain::maps::OUTPUT;

const ADDRESS: &str = "127.0.0.1:8765";
const HOME: &str = "_blueprints/structures/explorer.html";
const MAX_HEADERS: u64 = 16 * 1024;

struct Viewer<'a> {
    stack: &'a Stack,
    pages: BTreeMap<String, String>,
    paths: BTreeSet<String>,
}

fn decode(url: &str) -> Option<String> {
    let path = url.split_once('?').map_or(url, |(path, _)| path);
    let mut text = Vec::new();
    let mut bytes = path.strip_prefix('/')?.bytes();
    while let Some(c) = bytes.next() {
        if c == b'%' {
            let hi = char::from(bytes.next()?).to_digit(16)?;
            let lo = char::from(bytes.next()?).to_digit(16)?;
            text.push((hi * 16 + lo) as u8);
        } else {
            text.push(c);
        }
    }
    let name = String::from_utf8(text).ok()?;
    if name.is_empty() {
        return Some(HOME.into());
    }
    if name
        .split('/')
        .any(|part| part.starts_with('.') || part.is_empty())
        || name.contains(['\\', '\0'])
    {
        return None;
    }
    Some(name)
}

struct Response<'a> {
    status: &'static str,
    content_type: &'static str,
    body: Cow<'a, [u8]>,
    head: bool,
}

impl<'a> Response<'a> {
    fn missing(headers: &str) -> Self {
        Self {
            status: "404 Not Found",
            content_type: "text/plain",
            body: Cow::Borrowed(b"Not found\n"),
            head: headers.starts_with("HEAD "),
        }
    }
    fn write(self, mut stream: impl Write) -> io::Result<()> {
        write!(
            stream,
            "HTTP/1.1 {}\r\nContent-Type: {}; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nCross-Origin-Resource-Policy: same-origin\r\nConnection: close\r\n\r\n",
            self.status,
            self.content_type,
            self.body.len()
        )?;
        if !self.head {
            stream.write_all(&self.body)?;
        }
        Ok(())
    }
}

impl<'a> Viewer<'a> {
    fn new(stack: &'a Stack) -> Result<Self> {
        let view = stack.snapshot()?;
        let pages = render(stack, &view)?
            .into_iter()
            .map(|page| (format!("{OUTPUT}/{}", page.name), page.contents))
            .collect();
        let paths = view.manifest().into_iter().collect();
        Ok(Self {
            stack,
            pages,
            paths,
        })
    }
    fn resolve(&self, headers: &str) -> Option<Response<'_>> {
        let mut lines = headers.lines();
        let mut request = lines.next()?.split_ascii_whitespace();
        let head = match request.next()? {
            "GET" => false,
            "HEAD" => true,
            _ => return None,
        };
        let path = decode(request.next()?)?;
        let version = request.next()?;
        if request.next().is_some() || !matches!(version, "HTTP/1.0" | "HTTP/1.1") {
            return None;
        }
        let hosts = lines
            .filter_map(|s| s.split_once(':'))
            .filter(|(name, _)| name.eq_ignore_ascii_case("host"))
            .map(|(_, value)| value.trim())
            .collect::<Vec<_>>();
        if hosts.as_slice() != [ADDRESS] && !(version == "HTTP/1.0" && hosts.is_empty()) {
            return None;
        }
        let (content_type, body) = if let Some(page) = self.pages.get(&path) {
            (
                if path.ends_with(".html") {
                    "text/html"
                } else {
                    "text/plain"
                },
                Cow::Borrowed(page.as_bytes()),
            )
        } else if self.paths.contains(&path) {
            ("text/plain", Cow::Owned(self.stack.source(&path).ok()?))
        } else {
            return None;
        };
        Some(Response {
            status: "200 OK",
            content_type,
            body,
            head,
        })
    }
    fn answer(&self, request: impl Read, stream: impl Write) -> io::Result<()> {
        let mut input = BufReader::new(request.take(MAX_HEADERS));
        let mut headers = String::new();
        loop {
            let before = headers.len();
            if input.read_line(&mut headers)? == 0 {
                return Response::missing(&headers).write(stream);
            }
            if matches!(&headers[before..], "\n" | "\r\n") {
                break;
            }
        }
        self.resolve(&headers)
            .unwrap_or_else(|| Response::missing(&headers))
            .write(stream)
    }
}

pub fn serve(stack: &Stack) -> Result<()> {
    let viewer = Viewer::new(stack)?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 8765))?;
    println!("Serving http://{ADDRESS}/{HOME}");
    // Browsers can open speculative connections before sending a request.
    // Give the viewer a bounded set of workers so one idle socket cannot
    // delay the next file selection.
    std::thread::scope(|scope| {
        let mut workers = Vec::new();
        for _ in 0..4 {
            let (send, incoming) = std::sync::mpsc::sync_channel::<std::net::TcpStream>(2);
            workers.push(send);
            let viewer = &viewer;
            scope.spawn(move || {
                for socket in incoming {
                    let _ = viewer.answer(&socket, &socket);
                }
            });
        }
        let timeout = Some(Duration::from_secs(5));
        for (socket, worker) in listener.incoming().zip(workers.iter().cycle()) {
            let socket = socket?;
            socket.set_read_timeout(timeout)?;
            socket.set_write_timeout(timeout)?;
            worker.send(socket)?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests;
