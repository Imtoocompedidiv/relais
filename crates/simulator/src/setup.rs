//! The circumstances of a life: how the service is configured, what producers
//! mean to send, and how rough the world is. All of it comes from the seed.

use std::sync::Arc;

use engine::{Config, Destination, Random, Sabotage};

#[derive(Clone)]
pub struct Planned {
    pub producer: u8,
    pub destination: u8,
    pub key: String,
    pub body: Arc<[u8]>,
    /// The destination always refuses this one.
    pub poison: bool,
}

pub struct Setup {
    pub config: Config,
    /// Bytes that reach the platter together. Real disks promise at least 512;
    /// smaller sectors tear records in more places.
    pub sector: usize,
    pub events: Vec<Planned>,
    pub producers: u8,
    /// The first start is already over when the life begins.
    pub settled: bool,
    /// Feeds the jitter of the engine.
    pub seed: u64,
    pub weather: Weather,
}

/// Weights of what may happen at each step. Every life draws its own, and most
/// lives lack some kinds of trouble altogether: faults that need a long quiet
/// stretch would otherwise never have it. The idea is known as swarm testing.
#[derive(Clone, Copy, Debug, Default)]
pub struct Weather {
    /// Steps before calm returns.
    pub length: u32,
    pub submit: u32,
    pub disk: u32,
    pub arrive: u32,
    pub lose: u32,
    pub repeat: u32,
    pub elapse: u32,
    pub sleep: u32,
    pub calendar: u32,
    pub mood: u32,
    pub replay: u32,
    pub kill: u32,
    pub cut: u32,
    pub disk_fails: u32,
    pub rot: u32,
}

/// Letters name events: A, B, C.
pub fn letter(event: u8) -> char {
    (b'A' + event) as char
}

fn secret(random: &mut Random) -> Vec<u8> {
    (0..24).map(|_| random.word() as u8).collect()
}

const PLACES: [&str; 3] = ["bank", "post", "shop"];

fn destinations(count: u8, random: &mut Random) -> Vec<Destination> {
    PLACES[..count as usize]
        .iter()
        .map(|&name| Destination { name: name.into(), secret: secret(random) })
        .collect()
}

impl Setup {
    /// A life of any kind. One in four is busy: many events, small segments and
    /// a short memory, so that the log is cleaned again and again.
    pub fn draw(seed: u64, sabotage: Option<Sabotage>) -> Self {
        let random = &mut Random::new(seed);
        let busy = random.once_in(4);
        let places = 1 + random.under(3) as u8;
        let producers = 1 + random.under(3) as u8;
        let poisonous = random.once_in(3);
        let count = if busy { 10 + random.under(17) } else { 2 + random.under(9) };
        let events = (0..count as u8).map(|event| {
            let size = if busy { 5 } else { [0, 5, 20, 80, 200][random.under(5) as usize] };
            Planned {
                producer: random.under(producers as u64) as u8,
                destination: random.under(places as u64) as u8,
                key: format!("k{}", letter(event)),
                body: format!("{}{}", letter(event), ".".repeat(random.under(size + 1) as usize))
                    .into_bytes()
                    .into(),
                poison: poisonous && random.once_in(3),
            }
        });
        let events: Vec<_> = events.collect();
        let config = Config {
            destinations: destinations(places, random),
            segment_bytes: 150 + random.under(if busy { 100 } else { 700 }) as u32,
            log_bytes: 1 << 20,
            memory_bytes: [0, 100, 10_000][random.under(3) as usize],
            body_bytes: 1000,
            timeout: 1000,
            first_delay: 100,
            longest_delay: 3000,
            refusals: 1 + random.under(4) as u16,
            patience: [5_000, 3_600_000][random.under(2) as usize],
            lazy_sync: [50, 700, 5_000][random.under(3) as usize],
            retention: if busy { 0 } else { [2_000, 3_600_000][random.under(2) as usize] },
            sabotage,
        };
        let mut some =
            |weight: u32| if random.once_in(2) { 0 } else { 1 + random.under(weight as u64) as u32 };
        let weather = Weather {
            submit: 10 + some(40),
            disk: 10 + some(90),
            arrive: 10 + some(60),
            lose: some(8),
            repeat: some(8),
            elapse: 2 + some(20),
            sleep: some(3),
            calendar: some(3),
            mood: some(8),
            replay: 4 * some(6),
            kill: some(6),
            cut: some(6),
            disk_fails: some(4),
            rot: some(30),
            length: 0,
        };
        let length = if busy { 100 + random.under(500) } else { 20 + random.under(180) };
        let weather = Weather { length: length as u32, ..weather };
        let sector = [8, 16, 32, 64, 512][random.under(5) as usize];
        let settled = !random.once_in(4);
        Self { config, sector, events, producers, settled, seed: random.word(), weather }
    }

    /// A life small enough to be looked at: a few short events, small sectors.
    pub fn small(seed: u64, sabotage: Option<Sabotage>) -> Self {
        let random = &mut Random::new(seed);
        // Half of these lives show several segments, and their cleaning.
        let narrow = random.once_in(2);
        let count = if narrow { 6 + random.under(5) } else { 3 + random.under(4) } as u8;
        let events = (0..count).map(|event| Planned {
            producer: random.under(2) as u8,
            destination: random.under(2) as u8,
            key: format!("k{}", letter(event)),
            body: format!("order {}", letter(event)).into_bytes().into(),
            poison: false,
        });
        let events = events.collect();
        let config = Config {
            destinations: destinations(2, random),
            segment_bytes: if narrow { 160 } else { 1 << 20 },
            log_bytes: 1 << 20,
            memory_bytes: 10_000,
            body_bytes: 1000,
            timeout: 1000,
            first_delay: 100,
            longest_delay: 3000,
            refusals: 2,
            patience: 3_600_000,
            lazy_sync: 700,
            retention: if narrow { 0 } else { 3_600_000 },
            sabotage,
        };
        let mut some = |weight: u32| if random.once_in(2) { 0 } else { weight };
        let weather = Weather {
            length: if narrow { 160 } else { 60 },
            submit: 20,
            disk: 60,
            arrive: 40,
            elapse: 4,
            lose: some(3),
            repeat: some(3),
            sleep: 0,
            calendar: 0,
            mood: some(3),
            replay: some(6),
            kill: some(3),
            cut: some(4),
            disk_fails: some(3),
            rot: some(20),
        };
        Self { config, sector: 16, events, producers: 2, settled: true, seed: random.word(), weather }
    }
}
