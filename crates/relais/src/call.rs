//! Calls to destinations.

use std::io::{self, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::{Duration, Instant};

use engine::{Delivery, Outcome};
use rustls::pki_types::{CertificateDer, ServerName, pem::PemObject};
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};

use crate::http::Head;
use crate::settings::Address;

/// More than this in an answer is not worth reading to keep the connection.
const ANSWER_BYTES: usize = 64 << 10;

/// Certificate authorities: Mozilla's, and those of a file in PEM format.
pub fn trust(file: Option<&std::path::Path>) -> Result<Arc<ClientConfig>, String> {
    let mut roots = RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    if let Some(file) = file {
        let fail = |error: &dyn std::fmt::Display| format!("{}: {error}", file.display());
        for certificate in CertificateDer::pem_file_iter(file).map_err(|error| fail(&error))? {
            let certificate = certificate.map_err(|error| fail(&error))?;
            roots.add(certificate).map_err(|error| fail(&error))?;
        }
    }
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|error| error.to_string())?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(config))
}

/// Calls one destination, over one connection for as long as it lasts.
pub struct Caller {
    address: Address,
    tls: Arc<ClientConfig>,
    line: Option<BufReader<Box<dyn Line>>>,
}

trait Line: Read + Write + Send {
    fn limit(&mut self, until: Instant);
}

impl Caller {
    pub fn new(address: Address, tls: Arc<ClientConfig>) -> Self {
        Self { address, tls, line: None }
    }

    pub fn call(&mut self, delivery: &Delivery, until: Instant) -> Outcome {
        // The destination may have closed an idle connection at the very moment
        // it is used again. A new one settles the question. The event may then be
        // received twice, which it can be anyway.
        let reused = self.line.is_some();
        let answer = match self.exchange(delivery, until) {
            Err(_) if reused => self.exchange(delivery, until),
            answer => answer,
        };
        let Ok((status, head)) = answer else { return Outcome::Unavailable { retry_after: None } };
        let retry_after = head.field("retry-after").and_then(|value| value.parse::<u64>().ok());
        Outcome::from_status(status, retry_after.map(|seconds| seconds.saturating_mul(1000)))
    }

    fn exchange(&mut self, delivery: &Delivery, until: Instant) -> io::Result<(u16, Head)> {
        let mut line = match self.line.take() {
            Some(line) => line,
            None => BufReader::new(connect(&self.address, &self.tls, until)?),
        };
        line.get_mut().limit(until);
        let Address { host, port, path, .. } = &self.address;
        let Delivery { id, seconds, signature, body, .. } = delivery;
        let mut request = format!(
            "POST {path} HTTP/1.1\r\nhost: {host}:{port}\r\nuser-agent: relais/{}\r\n\
             content-type: application/json\r\ncontent-length: {}\r\nwebhook-id: {id}\r\n\
             webhook-timestamp: {seconds}\r\nwebhook-signature: {signature}\r\n\r\n",
            env!("CARGO_PKG_VERSION"),
            body.len()
        )
        .into_bytes();
        request.extend_from_slice(body);
        line.get_mut().write_all(&request)?;
        line.get_mut().flush()?;

        let (status, head) = loop {
            let head = Head::read(&mut line)?.ok_or(io::ErrorKind::UnexpectedEof)?;
            let status = head.start.strip_prefix("HTTP/1.").and_then(|rest| rest.get(2..5)?.parse().ok());
            match status.ok_or_else(|| io::Error::other("not an HTTP answer"))? {
                100..=199 => {}
                status => break (status, head),
            }
        };
        // The status is what counts. The rest is only read to use the connection
        // again, and may fail.
        let bodiless = status == 204 || status == 304;
        let length = if bodiless { Some(0) } else { head.length().ok().flatten() };
        let announced = bodiless || head.field("content-length").is_some();
        if let Some(length) = length.filter(|&length| announced && length <= ANSWER_BYTES)
            && !head.says("connection", "close")
            && head.start.starts_with("HTTP/1.1")
            && line.read_exact(&mut vec![0; length]).is_ok()
        {
            self.line = Some(line);
        }
        Ok((status, head))
    }
}

fn connect(address: &Address, tls: &Arc<ClientConfig>, until: Instant) -> io::Result<Box<dyn Line>> {
    let host = address.host.trim_matches(['[', ']']);
    let mut failure = io::Error::other("the name has no address");
    for target in (host, address.port).to_socket_addrs()? {
        match TcpStream::connect_timeout(&target, left(until)?) {
            Ok(stream) => {
                stream.set_nodelay(true)?;
                let stream = Timed { stream, until };
                if !address.secure {
                    return Ok(Box::new(stream));
                }
                let name = ServerName::try_from(host.to_string()).map_err(io::Error::other)?;
                let connection = ClientConnection::new(tls.clone(), name).map_err(io::Error::other)?;
                return Ok(Box::new(StreamOwned::new(connection, stream)));
            }
            Err(error) => failure = error,
        }
    }
    Err(failure)
}

fn left(until: Instant) -> io::Result<Duration> {
    let left = until.saturating_duration_since(Instant::now());
    if left.is_zero() { Err(io::ErrorKind::TimedOut.into()) } else { Ok(left) }
}

/// A connection on which every wait ends at the same instant. A time limit on
/// each read would let a destination answer one byte at a time forever.
struct Timed {
    stream: TcpStream,
    until: Instant,
}

impl Read for Timed {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        self.stream.set_read_timeout(Some(left(self.until)?))?;
        self.stream.read(bytes)
    }
}

impl Write for Timed {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.stream.set_write_timeout(Some(left(self.until)?))?;
        self.stream.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

impl Line for Timed {
    fn limit(&mut self, until: Instant) {
        self.until = until;
    }
}

impl Line for StreamOwned<ClientConnection, Timed> {
    fn limit(&mut self, until: Instant) {
        self.sock.until = until;
    }
}
