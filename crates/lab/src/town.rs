//! Producers and destinations around the real program, and what they agree on
//! once it has been killed many times.

use std::collections::{BTreeMap, HashMap};
use std::io::{BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use engine::Random;
use relais::http::{Head, Request, Response, converse};

pub const TOKEN: &str = "a-token-for-the-ordeals-only";
pub const DESTINATIONS: usize = 3;

/// Producers wait when so many events are still to be delivered. Without this
/// they would go faster than destinations that refuse one call in ten, and each
/// start would have a longer log to read than the one before.
const BACKLOG: u64 = 200;

/// One event as the outside world knows it. Instants are ticks of a common
/// counter, which orders what happens in different threads.
#[derive(Clone, Default)]
struct Known {
    destination: usize,
    sent: u64,
    acknowledged: Option<u64>,
    first_taken: Option<u64>,
    times: u64,
    id: Option<String>,
}

#[derive(Default)]
struct Notes {
    events: BTreeMap<String, Known>,
    /// Acknowledged since someone last asked.
    recent: Vec<String>,
    complaint: Option<String>,
}

pub struct Town {
    /// Address of the service, when it is up.
    address: Mutex<Option<SocketAddr>>,
    notes: Mutex<Notes>,
    clock: AtomicU64,
    /// Events sent for the first time, and taken for the first time.
    sent: AtomicU64,
    taken: AtomicU64,
    /// Producers start no new event.
    pub closing: AtomicBool,
    pub destination: SocketAddr,
}

#[derive(Default)]
pub struct Tally {
    pub accepted: usize,
    pub deliveries: u64,
    pub repeated: u64,
}

/// What a producer sends. The destination can tell whether it was altered.
fn body(key: &str) -> String {
    let filler = key.bytes().fold(7usize, |sum, byte| sum.wrapping_mul(31).wrapping_add(byte as usize)) % 400;
    format!("{key} {}", "x".repeat(filler))
}

impl Town {
    pub fn build(producers: usize, seed: u64) -> Arc<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a free port");
        let town = Arc::new(Self {
            address: Mutex::default(),
            notes: Mutex::default(),
            clock: AtomicU64::new(1),
            sent: AtomicU64::new(0),
            taken: AtomicU64::new(0),
            closing: AtomicBool::new(false),
            destination: listener.local_addr().expect("just bound"),
        });
        let host = town.clone();
        std::thread::spawn(move || host.receive(listener, seed));
        for producer in 0..producers {
            let town = town.clone();
            std::thread::spawn(move || town.produce(producer));
        }
        town
    }

    pub fn settings(&self) -> String {
        let secret = "whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw";
        let line = |rank| format!("destination d{rank} http://{}/{rank} {secret}\n", self.destination);
        (0..DESTINATIONS).map(line).collect()
    }

    pub fn open(&self, address: Option<SocketAddr>) {
        *self.address.lock().unwrap() = address;
    }

    fn tick(&self) -> u64 {
        self.clock.fetch_add(1, Ordering::SeqCst)
    }

    fn complain(&self, complaint: String) {
        self.notes.lock().unwrap().complaint.get_or_insert(complaint);
    }

    /// Sends events one after the other, each one until it is accepted.
    fn produce(&self, producer: usize) {
        let mut line = None;
        for rank in 0.. {
            while self.sent.load(Ordering::SeqCst) > self.taken.load(Ordering::SeqCst) + BACKLOG
                && !self.closing.load(Ordering::SeqCst)
            {
                std::thread::sleep(Duration::from_millis(1));
            }
            if self.closing.load(Ordering::SeqCst) {
                return;
            }
            self.sent.fetch_add(1, Ordering::SeqCst);
            let key = format!("{producer}-{rank}");
            let destination = (producer + rank) % DESTINATIONS;
            let known = Known { destination, sent: self.tick(), ..Known::default() };
            self.notes.lock().unwrap().events.insert(key.clone(), known);
            loop {
                let path = format!("/events/d{destination}");
                let address = *self.address.lock().unwrap();
                match self.ask(address, &mut line, "POST", &path, &key, &body(&key)) {
                    Some((202, answer)) => {
                        self.accepted(&key, &answer);
                        break;
                    }
                    Some((status, answer)) => {
                        return self.complain(format!("{key}: status {status}, {answer}"));
                    }
                    None => std::thread::sleep(Duration::from_millis(1)),
                }
            }
        }
    }

    fn accepted(&self, key: &str, answer: &str) {
        let id = answer.split('"').nth(3).unwrap_or_default();
        let now = self.tick();
        self.identify(key, id);
        let mut notes = self.notes.lock().unwrap();
        notes.events.get_mut(key).expect("sent before").acknowledged = Some(now);
        notes.recent.push(key.into());
    }

    fn identify(&self, key: &str, id: &str) {
        let mut notes = self.notes.lock().unwrap();
        let known = notes.events.get_mut(key).expect("sent before");
        let complaint = match &known.id {
            Some(before) if before != id => Some(format!("{key} is {before}, then {id}")),
            _ => None,
        };
        known.id = Some(id.into());
        if let Some(complaint) = complaint {
            notes.complaint.get_or_insert(complaint);
        }
    }

    /// One request, on a connection kept from one to the next. `None` when the
    /// service is not there or dies before it answers.
    pub fn ask(
        &self,
        address: Option<SocketAddr>,
        line: &mut Option<BufReader<TcpStream>>,
        method: &str,
        path: &str,
        key: &str,
        body: &str,
    ) -> Option<(u16, String)> {
        let mut open = match line.take() {
            Some(line) => line,
            None => {
                let stream = TcpStream::connect(address?).ok()?;
                stream.set_nodelay(true).ok()?;
                BufReader::new(stream)
            }
        };
        let request = format!(
            "{method} {path} HTTP/1.1\r\nhost: relais\r\nauthorization: Bearer {TOKEN}\r\n\
             idempotency-key: {key}\r\ncontent-length: {}\r\n\r\n{body}",
            body.len()
        );
        open.get_mut().write_all(request.as_bytes()).ok()?;
        let head = Head::read(&mut open).ok()??;
        let mut answer = vec![0; head.length().ok()??];
        open.read_exact(&mut answer).ok()?;
        *line = Some(open);
        Some((head.start.get(9..12)?.parse().ok()?, String::from_utf8(answer).ok()?))
    }

    /// The destinations. One call in ten is refused or left without an answer.
    fn receive(self: Arc<Self>, listener: TcpListener, seed: u64) {
        let random = Arc::new(Mutex::new(Random::new(seed)));
        for stream in listener.incoming().flatten() {
            let (town, random) = (self.clone(), random.clone());
            std::thread::spawn(move || {
                let _ = converse(stream, 1 << 20, |request| match random.lock().unwrap().under(20) {
                    0 => Response::error(500, "not now"),
                    1 => Response::error(503, "closed"),
                    _ => town.take(request),
                });
            });
        }
    }

    fn take(&self, request: Request) -> Response {
        let text = String::from_utf8_lossy(&request.body);
        let key = text.split(' ').next().unwrap_or_default().to_string();
        let now = self.tick();
        let wrong = {
            let mut notes = self.notes.lock().unwrap();
            match notes.events.get_mut(&key) {
                Some(known) if text == body(&key) && request.path == format!("/{}", known.destination) => {
                    if known.first_taken.replace(known.first_taken.unwrap_or(now)).is_none() {
                        self.taken.fetch_add(1, Ordering::SeqCst);
                    }
                    known.times += 1;
                    false
                }
                _ => true,
            }
        };
        match request.head.field("webhook-id") {
            Some(id) if !wrong => self.identify(&key, id),
            _ => self.complain(format!("a destination received something that nobody sent: {text:.60}")),
        }
        Response::new(200, "{}".into())
    }

    /// Asks a service that has just started, before producers come back, about
    /// the events that it accepted before it stopped.
    pub fn question(&self, address: SocketAddr) -> Result<(), String> {
        let recent = std::mem::take(&mut self.notes.lock().unwrap().recent);
        let mut line = None;
        for key in recent {
            let id = self.notes.lock().unwrap().events[&key].id.clone().unwrap_or_default();
            let path = format!("/events/{id}");
            let (status, answer) = self
                .ask(Some(address), &mut line, "GET", &path, "", "")
                .ok_or("the service does not answer")?;
            let taken = self.notes.lock().unwrap().events[&key].first_taken.is_some();
            if status != 200 && !taken {
                return Err(format!("event {key} was accepted, and is forgotten: {status}, {answer}"));
            }
        }
        self.notes.lock().unwrap().complaint.take().map_or(Ok(()), Err)
    }

    /// The final account, once every queue is empty.
    pub fn close(&self) -> Result<Tally, String> {
        let notes = self.notes.lock().unwrap();
        if let Some(complaint) = &notes.complaint {
            return Err(complaint.clone());
        }
        let mut owners = HashMap::new();
        let mut tally = Tally::default();
        for (key, known) in &notes.events {
            if let Some(id) = &known.id
                && let Some(other) = owners.insert(id, key)
            {
                return Err(format!("{key} and {other} are both {id}"));
            }
            if known.acknowledged.is_some() && known.first_taken.is_none() {
                return Err(format!("{key} was accepted and never delivered"));
            }
            tally.accepted += known.acknowledged.is_some() as usize;
            tally.deliveries += known.times;
            tally.repeated += known.times.saturating_sub(1);
        }
        for destination in 0..DESTINATIONS {
            let mut events: Vec<_> = notes
                .events
                .iter()
                .filter(|(_, known)| known.destination == destination && known.first_taken.is_some())
                .collect();
            events.sort_by_key(|(_, known)| known.first_taken);
            // An event taken late must not have been accepted before the sending
            // of one that was taken earlier.
            let mut latest = (0, "");
            for (key, known) in events {
                if known.acknowledged.is_some_and(|instant| instant < latest.0) {
                    return Err(format!(
                        "{key} was accepted before {} was sent, and came after it",
                        latest.1
                    ));
                }
                latest = latest.max((known.sent, key));
            }
        }
        Ok(tally)
    }
}
