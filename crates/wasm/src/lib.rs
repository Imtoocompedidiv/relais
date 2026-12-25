//! What the page calls. Text goes in and out through one buffer: the page writes
//! in it before a call, and reads the answer in it after.

mod snapshot;

use std::sync::{Arc, Mutex, MutexGuard};

use engine::{Random, Sabotage};
use simulator::{Setup, Weather, World, draw, live, live_in, read_actions, shrink, write_actions};

/// An ordinary day: people send, the disk works, destinations answer. Accidents
/// come from the visitor, or from the life that is being shown.
const ORDINARY: Weather = Weather {
    length: u32::MAX,
    submit: 12,
    disk: 30,
    arrive: 24,
    elapse: 1,
    lose: 0,
    repeat: 0,
    sleep: 0,
    calendar: 0,
    mood: 0,
    replay: 0,
    kill: 0,
    cut: 0,
    disk_fails: 0,
    rot: 0,
};

struct Page {
    text: Vec<u8>,
    world: Option<World>,
}

static PAGE: Mutex<Page> = Mutex::new(Page { text: Vec::new(), world: None });

fn page() -> MutexGuard<'static, Page> {
    PAGE.lock().expect("nothing panics while it is held")
}

impl Page {
    fn say(&mut self, text: String) -> usize {
        self.text = text.into_bytes();
        self.text.len()
    }

    fn heard(&self) -> &str {
        std::str::from_utf8(&self.text).unwrap_or("")
    }
}

/// Rank of a fault in [`Sabotage::ALL`], or anything else for none.
fn fault(rank: u32) -> Option<Sabotage> {
    Sabotage::ALL.get(rank as usize).copied()
}

/// Makes room for a text of `length` bytes and says where to write it.
#[unsafe(no_mangle)]
pub extern "C" fn room(length: usize) -> *mut u8 {
    let mut page = page();
    page.text = vec![0; length];
    page.text.as_mut_ptr()
}

/// Where the last answer starts. Its length is what the call returned.
#[unsafe(no_mangle)]
pub extern "C" fn answer() -> *const u8 {
    page().text.as_ptr()
}

#[unsafe(no_mangle)]
pub extern "C" fn faults() -> usize {
    let names: Vec<_> = Sabotage::ALL.iter().map(|fault| format!("\"{fault:?}\"")).collect();
    page().say(format!("[{}]", names.join(",")))
}

/// Begins the life of a number.
#[unsafe(no_mangle)]
pub extern "C" fn begin(seed: u64, rank: u32) {
    let setup = Setup { weather: ORDINARY, ..Setup::small(seed, fault(rank)) };
    let mut world = World::new(Arc::new(setup));
    world.facts = Some(Vec::new());
    page().world = Some(world);
}

/// Does the actions written in the buffer. Returns how many made sense. Those
/// that name a message which is not on its way go to the nearest one, as they do
/// when a life is shortened: a life can be tried on another program.
///
/// The world is out of the page meanwhile: if a program that was broken on
/// purpose panics, this call never returns, and the page must still work.
#[unsafe(no_mangle)]
pub extern "C" fn act() -> u32 {
    let actions = read_actions(page().heard()).unwrap_or_default();
    let Some(mut world) = page().world.take() else { return 0 };
    let done = actions.into_iter().map(|action| world.apply(world.adapt(action)) as u32).sum();
    page().world = Some(world);
    done
}

/// What an ordinary day would bring next, as text. Empty when all is quiet, and
/// then the promises that were still to be kept are judged.
#[unsafe(no_mangle)]
pub extern "C" fn suggest() -> usize {
    let mut page = page();
    let Some(world) = &mut page.world else { return 0 };
    let mut random = Random::new(world.setup.seed ^ (world.step as u64) << 32 ^ world.digest);
    let action = draw(world, &mut random).map(|action| action.to_string());
    if action.is_none() {
        let verdict = world.promises.close(world.run);
        world.judge(verdict);
    }
    page.say(action.unwrap_or_default())
}

/// Everything there is to show, in JSON.
#[unsafe(no_mangle)]
pub extern "C" fn look() -> usize {
    let mut page = page();
    let Some(world) = &page.world else { return 0 };
    let text = snapshot::snapshot(world);
    page.say(text)
}

/// Looks for a life that breaks a promise among `count` of them. Returns how
/// many it had to live, the last one being the culprit, or 0.
#[unsafe(no_mangle)]
pub extern "C" fn hunt(from: u64, count: u32, rank: u32) -> u32 {
    let guilty = |k: &u32| {
        let seed = from + *k as u64;
        live_in(&Arc::new(Setup::small(seed, fault(rank))), seed).violation.is_some()
    };
    (0..count).find(guilty).map_or(0, |k| k + 1)
}

/// The number of steps of a failing life, then the shortest life found that
/// fails in the same way.
#[unsafe(no_mangle)]
pub extern "C" fn shorten(seed: u64, rank: u32) -> usize {
    let setup = Arc::new(Setup::small(seed, fault(rank)));
    let life = live_in(&setup, seed);
    let steps = life.actions.len();
    let short = if life.violation.is_some() { shrink(&setup, life).actions } else { Vec::new() };
    page().say(format!("{steps} {}", write_actions(&short)))
}

/// Folds the digests of many lives into one, to compare with the same sum made
/// by the native program.
#[unsafe(no_mangle)]
pub extern "C" fn digest(from: u64, count: u32) -> u64 {
    (from..from + count as u64).fold(0, |sum: u64, seed| sum.rotate_left(7) ^ live(seed, None).digest)
}
