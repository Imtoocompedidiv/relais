//! The part of HTTP/1.1 that the service speaks, on both sides: messages with a
//! `Content-Length`, over connections that stay open.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::time::Duration;

/// Largest start line and headers together.
const HEAD_BYTES: u64 = 16 << 10;

/// A connection that says nothing for this long is closed.
const IDLE: Duration = Duration::from_secs(60);

pub struct Head {
    pub start: String,
    fields: Vec<(String, String)>,
}

impl Head {
    /// `None` when the other side closed the connection between two messages.
    pub fn read(reader: &mut impl BufRead) -> io::Result<Option<Self>> {
        let mut reader = reader.take(HEAD_BYTES);
        let mut line = || -> io::Result<Option<String>> {
            let mut bytes = Vec::new();
            if reader.read_until(b'\n', &mut bytes)? == 0 {
                return Ok(None);
            }
            let text = bytes.strip_suffix(b"\n").ok_or_else(|| malformed("a line is cut or too long"))?;
            let text = text.strip_suffix(b"\r").unwrap_or(text);
            String::from_utf8(text.into()).map(Some).map_err(|_| malformed("a line is not text"))
        };
        let Some(start) = line()? else { return Ok(None) };
        let mut fields = Vec::new();
        loop {
            let line = line()?.ok_or_else(|| malformed("the headers have no end"))?;
            if line.is_empty() {
                return Ok(Some(Self { start, fields }));
            }
            let (name, value) = line.split_once(':').ok_or_else(|| malformed("a header has no colon"))?;
            // A space before the colon is a known way to hide a header from a proxy.
            if name.is_empty() || name.bytes().any(|byte| !byte.is_ascii_graphic()) {
                return Err(malformed("a header has no proper name"));
            }
            fields.push((name.to_ascii_lowercase(), value.trim().into()));
        }
    }

    pub fn field(&self, name: &str) -> Option<&str> {
        self.fields.iter().find(|(known, _)| known == name).map(|(_, value)| value.as_str())
    }

    /// Length of the body, `None` if it is announced in another way. Two
    /// announcements that differ would let two readers disagree on where the
    /// next message starts.
    pub fn length(&self) -> io::Result<Option<usize>> {
        if self.field("transfer-encoding").is_some() {
            return Ok(None);
        }
        let mut lengths =
            self.fields.iter().filter(|(name, _)| name == "content-length").map(|(_, value)| value);
        let Some(length) = lengths.next() else { return Ok(Some(0)) };
        if lengths.any(|other| other != length) || !length.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(malformed("the length is not clear"));
        }
        length.parse().map(Some).map_err(|_| malformed("the length is not a number"))
    }

    pub fn says(&self, name: &str, value: &str) -> bool {
        let mut fields = self.fields.iter().filter(|(known, _)| known == name);
        fields.any(|(_, list)| list.split(',').any(|item| item.trim().eq_ignore_ascii_case(value)))
    }
}

fn malformed(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

pub struct Request {
    pub head: Head,
    pub method: String,
    pub path: String,
    pub body: Vec<u8>,
}

pub struct Response {
    pub status: u16,
    pub json: String,
}

impl Response {
    pub fn new(status: u16, json: String) -> Self {
        Self { status, json }
    }

    pub fn error(status: u16, message: &str) -> Self {
        Self { status, json: format!("{{\"error\":\"{message}\"}}") }
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        202 => "Accepted",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        411 => "Length Required",
        413 => "Content Too Large",
        422 => "Unprocessable Content",
        _ => "Service Unavailable",
    }
}

/// Answers the requests of one connection until it ends.
pub fn converse(
    stream: TcpStream,
    body_bytes: usize,
    answer: impl Fn(Request) -> Response,
) -> io::Result<()> {
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(IDLE))?;
    stream.set_write_timeout(Some(IDLE))?;
    let mut writer = stream.try_clone()?;
    let mut reader = BufReader::new(stream);
    loop {
        let (response, last) = match read_request(&mut reader, &mut writer, body_bytes) {
            Ok(None) => return Ok(()),
            Ok(Some(Ok(request))) => {
                let last =
                    request.head.says("connection", "close") || request.head.start.ends_with("HTTP/1.0");
                (answer(request), last)
            }
            // What follows on this connection can no longer be told apart.
            Ok(Some(Err(refusal))) => (refusal, true),
            Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                (Response::error(400, &error.to_string()), true)
            }
            Err(error) => return Err(error),
        };
        let connection = if last { "close" } else { "keep-alive" };
        let Response { status, json } = response;
        let text = format!(
            "HTTP/1.1 {status} {}\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\
             connection: {connection}\r\n\r\n{json}",
            reason(status),
            json.len()
        );
        writer.write_all(text.as_bytes())?;
        if last {
            // Closing with unread bytes would reset the connection, and could
            // take the answer with it.
            writer.shutdown(std::net::Shutdown::Write)?;
            io::copy(&mut reader.take(1 << 20), &mut io::sink())?;
            return Ok(());
        }
    }
}

type Refusable = Result<Request, Response>;

fn read_request(
    reader: &mut impl BufRead,
    writer: &mut impl Write,
    limit: usize,
) -> io::Result<Option<Refusable>> {
    let Some(head) = Head::read(reader)? else { return Ok(None) };
    let words: Vec<&str> = head.start.split(' ').collect();
    let &[method, path, "HTTP/1.1" | "HTTP/1.0"] = &words[..] else {
        return Err(malformed("the request line is not HTTP/1.1"));
    };
    let (method, path) = (method.to_string(), path.to_string());
    let Some(length) = head.length()? else {
        return Ok(Some(Err(Response::error(411, "send a content-length"))));
    };
    if length > limit {
        return Ok(Some(Err(Response::error(413, "the body is too long"))));
    }
    if length > 0 && head.says("expect", "100-continue") {
        writer.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    Ok(Some(Ok(Request { head, method, path, body })))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Result<(String, String, Vec<u8>), String> {
        match read_request(&mut text.as_bytes(), &mut io::sink(), 100) {
            Ok(Some(Ok(request))) => Ok((request.method, request.path, request.body)),
            Ok(Some(Err(refusal))) => Err(refusal.status.to_string()),
            Ok(None) => Err("nothing".into()),
            Err(error) => Err(error.to_string()),
        }
    }

    #[test]
    fn requests() {
        let post = "POST /events/a HTTP/1.1\r\nContent-Length: 3\r\n\r\nabcd";
        assert_eq!(read(post), Ok(("POST".into(), "/events/a".into(), b"abc".into())));
        assert_eq!(read("GET / HTTP/1.1\nHost: x\n\n"), Ok(("GET".into(), "/".into(), vec![])));
        assert_eq!(read(""), Err("nothing".into()));
        assert_eq!(read("POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n"), Err("411".into()));
        assert_eq!(read("POST / HTTP/1.1\r\nContent-Length: 101\r\n\r\n"), Err("413".into()));
    }

    #[test]
    fn messages_that_two_readers_could_understand_differently() {
        for text in [
            "GET / HTTP/1.1\r\nContent-Length: 3\r\nContent-Length: 4\r\n\r\nabcd",
            "GET / HTTP/1.1\r\nContent-Length: +3\r\n\r\nabc",
            "GET / HTTP/1.1\r\nContent-Length : 3\r\n\r\nabc",
            "GET / HTTP/1.1\r\n folded: x\r\n\r\n",
            "GET /  HTTP/1.1\r\n\r\n",
            "GET / HTTP/2\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: x",
        ] {
            assert!(read(text).is_err(), "{text:?} was accepted");
        }
        let endless = format!("GET / HTTP/1.1\r\nx: {}\r\n\r\n", "y".repeat(HEAD_BYTES as usize));
        assert!(read(&endless).is_err());
    }

    #[test]
    fn lists_of_words() {
        let head = Head::read(&mut "x\r\nConnection: Upgrade, Close\r\n\r\n".as_bytes()).unwrap().unwrap();
        assert!(head.says("connection", "close") && !head.says("connection", "keep-alive"));
    }
}
