//! Threads around the engine: one runs it, one works for the disk, one calls
//! each destination, one listens to each connection. They only exchange messages.

use std::collections::HashMap;
use std::hash::{BuildHasher, Hasher};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use engine::{Attempt, Client, Delivery, DiskOp, Engine, Halt, Input, Now, Outcome, Output, Reading, Reply};

use crate::api::Api;
use crate::call::{self, Caller};
use crate::disk::Disk;
use crate::http::{Response, converse};
use crate::settings::Settings;

/// Connections beyond this number are turned away.
const CONNECTIONS: usize = 1024;

pub enum Message {
    Disk(Result<Reading, String>),
    Answer(Attempt, Outcome),
    Order(Order, SyncSender<(Reply, String)>),
    Question(Box<dyn FnOnce(&Engine) + Send>),
}

pub enum Order {
    Submit { destination: String, key: Vec<u8>, body: Arc<[u8]> },
    Replay { id: String },
}

struct Call {
    delivery: Delivery,
    until: Instant,
}

/// Runs the service. Returns only if it cannot start: there is no orderly stop,
/// because a killed process and a stopped one leave the same log.
pub fn serve(settings: Settings) -> Result<(), String> {
    let disk = Disk::open(&settings.data).map_err(|error| format!("{}: {error}", settings.data.display()))?;
    let listener =
        TcpListener::bind(&settings.listen).map_err(|error| format!("{}: {error}", settings.listen))?;
    let tls = call::trust(settings.trust.as_deref())?;
    let (sender, inbox) = mpsc::channel();

    let (disk_orders, orders) = mpsc::channel();
    let answers = sender.clone();
    std::thread::spawn(move || work_for_disk(disk, orders, answers));

    let mut callers = Vec::new();
    for address in settings.addresses {
        let (calls, orders) = mpsc::channel();
        let (caller, answers) = (Caller::new(address, tls.clone()), sender.clone());
        std::thread::spawn(move || work_for_destination(caller, orders, answers));
        callers.push(calls);
    }

    let api = Api { token: settings.token, engine: sender };
    let body_bytes = settings.engine.body_bytes;
    let doors = Doors { listener, api, body_bytes };
    let timeout = Duration::from_millis(settings.engine.timeout);
    let engine = Engine::new(settings.engine, seed());
    Service {
        engine,
        born: Instant::now(),
        disk: disk_orders,
        callers,
        timeout,
        waiting: HashMap::new(),
        clients: 0,
        doors: Some(doors),
    }
    .run(inbox)
}

/// The standard library draws the keys of its hash tables from the system.
fn seed() -> u64 {
    std::collections::hash_map::RandomState::new().build_hasher().finish()
}

struct Service {
    engine: Engine,
    born: Instant,
    disk: Sender<DiskOp>,
    callers: Vec<Sender<Call>>,
    timeout: Duration,
    waiting: HashMap<Client, SyncSender<(Reply, String)>>,
    clients: Client,
    /// Closed until recovery is over.
    doors: Option<Doors>,
}

impl Service {
    fn run(mut self, inbox: Receiver<Message>) -> ! {
        let now = self.now();
        let outputs = self.engine.start(now).collect();
        self.carry_out(outputs);
        loop {
            let message = match self.engine.next_wake() {
                Some(wake) => {
                    inbox.recv_timeout(Duration::from_millis(wake.saturating_sub(self.now().elapsed)))
                }
                None => inbox.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            let input = match message {
                Ok(Message::Question(question)) => {
                    question(&self.engine);
                    continue;
                }
                Ok(Message::Disk(result)) => Input::Disk(result),
                Ok(Message::Answer(attempt, outcome)) => Input::Answer { attempt, outcome },
                Ok(Message::Order(order, reply)) => self.input(order, reply),
                Err(RecvTimeoutError::Timeout) => Input::Wake,
                Err(RecvTimeoutError::Disconnected) => unreachable!("the service keeps a sender for itself"),
            };
            let now = self.now();
            let outputs = self.engine.handle(now, input).collect();
            self.carry_out(outputs);
        }
    }

    fn now(&self) -> Now {
        let date = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        Now { elapsed: self.born.elapsed().as_millis() as u64, date: date.as_millis() as u64 }
    }

    fn input(&mut self, order: Order, reply: SyncSender<(Reply, String)>) -> Input {
        self.clients += 1;
        let client = self.clients;
        self.waiting.insert(client, reply);
        match order {
            Order::Submit { destination, key, body } => Input::Submit { client, destination, key, body },
            // No event has the number 0.
            Order::Replay { id } => Input::Replay { client, number: self.engine.number(&id).unwrap_or(0) },
        }
    }

    fn carry_out(&mut self, outputs: Vec<Output>) {
        for output in outputs {
            match output {
                Output::Disk(order) => self.disk.send(order).expect("the disk thread outlives its orders"),
                Output::Reply { client, reply } => {
                    let id = match reply {
                        Reply::Accepted { number, .. } => self.engine.id(number),
                        _ => String::new(),
                    };
                    // The client may have hung up.
                    if let Some(waiting) = self.waiting.remove(&client) {
                        let _ = waiting.send((reply, id));
                    }
                }
                Output::Send(delivery) => {
                    let call = Call { until: Instant::now() + self.timeout, delivery };
                    let caller = &self.callers[call.delivery.destination];
                    caller.send(call).expect("callers run as long as the service");
                }
                Output::Ready => {
                    let report = self.engine.report();
                    eprintln!("log read: {} segments, {} records", report.segments, report.records);
                    if let Some(cut) = &report.cut {
                        eprintln!("cut an unfinished write of {} bytes, segment {}", cut.bytes, cut.segment);
                    }
                    self.doors.take().expect("recovery ends once").open();
                }
                Output::Halt(halt) => stop(&halt),
            }
        }
    }
}

/// Status 1: starting again is the right thing to do. Status 2: it is useless,
/// someone must look at the disk.
fn stop(halt: &Halt) -> ! {
    match halt {
        Halt::Disk(error) => {
            eprintln!("stopped by a disk error: {error}");
            std::process::exit(1)
        }
        Halt::Damaged { segment, offset, flaw } => {
            eprintln!("segment {segment} is damaged at byte {offset} ({flaw:?}). See `relais inspect`.");
        }
        Halt::Missing { segment } => eprintln!("segment {segment} is missing"),
    }
    std::process::exit(2)
}

/// Orders are executed one after the other. The first failure ends the work: what
/// was asked next supposed that it had succeeded.
fn work_for_disk(mut disk: Disk, orders: Receiver<DiskOp>, answers: Sender<Message>) {
    for order in orders {
        let result = disk.execute(order).map_err(|error| error.to_string());
        let failed = result.is_err();
        if answers.send(Message::Disk(result)).is_err() || failed {
            // The disk and its lock stay until the engine has heard of it.
            loop {
                std::thread::park();
            }
        }
    }
}

fn work_for_destination(mut caller: Caller, calls: Receiver<Call>, answers: Sender<Message>) {
    for Call { delivery, until } in calls {
        // Behind a call that took too long: the engine has given this one up.
        if Instant::now() < until {
            let outcome = caller.call(&delivery, until);
            if answers.send(Message::Answer(delivery.attempt, outcome)).is_err() {
                return;
            }
        }
    }
}

struct Doors {
    listener: TcpListener,
    api: Api,
    body_bytes: usize,
}

impl Doors {
    fn open(self) {
        match self.listener.local_addr() {
            Ok(address) => println!("listening on {address}"),
            Err(error) => eprintln!("{error}"),
        }
        std::thread::spawn(move || self.listen());
    }

    fn listen(self) {
        let open = Arc::new(AtomicUsize::new(0));
        for stream in self.listener.incoming() {
            let Ok(stream) = stream else {
                // Out of file descriptors, most likely. Others will be freed.
                std::thread::sleep(Duration::from_millis(50));
                continue;
            };
            let (api, body_bytes, seat) = (self.api.clone(), self.body_bytes, Seat::take(&open));
            let conversation = move || {
                let crowded = seat.rank >= CONNECTIONS;
                let _ = converse(stream, body_bytes, |request| match crowded {
                    true => Response::error(503, "too many connections"),
                    false => api.answer(request),
                });
            };
            if std::thread::Builder::new().stack_size(256 << 10).spawn(conversation).is_err() {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

/// Counts a connection for as long as it exists.
struct Seat {
    open: Arc<AtomicUsize>,
    rank: usize,
}

impl Seat {
    fn take(open: &Arc<AtomicUsize>) -> Self {
        Self { open: open.clone(), rank: open.fetch_add(1, Ordering::Relaxed) }
    }
}

impl Drop for Seat {
    fn drop(&mut self) {
        self.open.fetch_sub(1, Ordering::Relaxed);
    }
}
