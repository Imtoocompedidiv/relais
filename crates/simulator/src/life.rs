//! From a number to a life: first the storm, drawn at random, then calm, during
//! which everything that was promised must come true.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use engine::{Halt, Random, Sabotage};

use crate::action::{Action, Kind, Mood};
use crate::disk::draw_fate;
use crate::promises::{Promise, Violation};
use crate::setup::Setup;
use crate::shrink::shrink;
use crate::world::{Tally, World};

/// More steps of calm than any life needs. Beyond, something goes round in circles.
const PATIENCE: u32 = 4000;

#[derive(Clone, Debug)]
pub struct Life {
    /// Everything that happened, up to the violation if there is one.
    pub actions: Vec<Action>,
    pub violation: Option<Violation>,
    pub halt: Option<Halt>,
    pub digest: u64,
    pub tally: Tally,
}

/// The life of a number.
pub fn live(seed: u64, sabotage: Option<Sabotage>) -> Life {
    live_in(&Arc::new(Setup::draw(seed, sabotage)), seed)
}

/// The life of a number in given circumstances.
pub fn live_in(setup: &Arc<Setup>, seed: u64) -> Life {
    let mut random = Random::new(!seed);
    let length = setup.weather.length;
    run(setup, |world| if world.step < length { draw(world, &mut random) } else { calm(world) })
}

/// Lives again what is written, skips what no longer makes sense, and lets calm
/// return at the end.
pub fn replay(setup: &Arc<Setup>, actions: &[Action]) -> Life {
    let mut written = actions.iter().copied();
    run(setup, |world| written.next().or_else(|| calm(world)))
}

/// A failing life and the shortest one found that fails in the same way.
pub fn live_and_shrink(seed: u64, sabotage: Option<Sabotage>) -> Option<(Life, Life)> {
    let life = live(seed, sabotage);
    life.violation?;
    let setup = Arc::new(Setup::draw(seed, sabotage));
    let short = shrink(&setup, life.clone());
    Some((life, short))
}

fn run(setup: &Arc<Setup>, mut next: impl FnMut(&World) -> Option<Action>) -> Life {
    let mut world = World::new(setup.clone());
    let mut actions = Vec::new();
    let lived = catch_unwind(AssertUnwindSafe(|| {
        while !world.finished() {
            let Some(action) = next(&world).map(|action| world.adapt(action)) else {
                let verdict = world.promises.close(world.run);
                world.judge(verdict);
                break;
            };
            if world.step > setup.weather.length + PATIENCE {
                world.judge(Err(Violation { promise: Promise::Available, event: None, reason: "endless" }));
                break;
            }
            actions.push(action);
            if !world.apply(action) {
                actions.pop();
            }
        }
    }));
    if lived.is_err() {
        world.judge(Err(Violation { promise: Promise::Available, event: None, reason: "panics" }));
    }
    let World { violation, halt, digest, tally, .. } = world;
    Life { actions, violation, halt, digest, tally }
}

/// One thing among all that could happen now.
pub fn draw(world: &World, random: &mut Random) -> Option<Action> {
    let weather = &world.setup.weather;
    let mut choices: Vec<(u32, Action)> = Vec::with_capacity(16);
    if !world.on {
        choices.push((20, Action::Restart));
        if !world.dark {
            choices.push((weather.cut, Action::Cut(draw_fate(random, 0))));
        } else if !world.rotten && world.disk.vouched() > 0 {
            let at = random.under(world.disk.vouched() as u64) as u16;
            choices.push((weather.rot, Action::Rot(at, random.under(8) as u8)));
        }
    } else {
        let waiting = world.disk.queue.len();
        if waiting > 0 {
            choices.push((weather.disk, Action::Disk));
            choices.push((weather.disk_fails, Action::DiskFails(random.word())));
        }
        if world.engine.next_wake().is_some() {
            choices.push((weather.elapse, Action::Elapse));
        }
        choices.push((weather.kill, Action::Kill(random.under(waiting as u64 + 1) as u8)));
        choices.push((weather.cut, Action::Cut(draw_fate(random, waiting))));
        choices.push((weather.sleep, Action::Sleep(random.under(5000) as u32)));
        choices.push((weather.calendar, Action::Shift(random.under(20) as i32 - 10)));
        choices.push((weather.calendar, Action::Freeze));
        if world.engine.dead_letters().next().is_some() {
            choices.push((weather.replay, Action::Replay));
        }
    }
    for producer in 0..world.setup.producers {
        // A few hundred requests in vain are for calm to judge.
        if let Some(event) = world.current(producer).filter(|&event| world.requests(event) < 200) {
            let waits = world
                .wire
                .iter()
                .any(|message| message.label.kind <= Kind::Receipt && message.label.event == event);
            // Patient producers wait for an answer. Some do not.
            choices
                .push((if waits { weather.submit / 10 } else { weather.submit }, Action::Submit(producer)));
        }
    }
    for message in &world.wire {
        choices.push((weather.arrive, Action::Arrive(message.label)));
        choices.push((weather.lose, Action::Lose(message.label)));
        choices.push((weather.repeat, Action::Repeat(message.label)));
    }
    if weather.mood > 0 {
        let destination = random.under(world.moods.len() as u64) as u8;
        let mood =
            [Mood::Well, Mood::Refusing, Mood::Overloaded, Mood::Unreachable][random.under(4) as usize];
        choices.push((weather.mood, Action::Mood(destination, mood)));
    }

    let total: u64 = choices.iter().map(|(weight, _)| *weight as u64).sum();
    if total == 0 {
        return calm(world);
    }
    let mut left = random.under(total);
    for (weight, action) in choices {
        match left.checked_sub(weight as u64) {
            Some(rest) => left = rest,
            None => return Some(action),
        }
    }
    unreachable!("the draw is under the total")
}

/// What happens when nothing goes wrong any more. `None` once all is quiet.
pub fn calm(world: &World) -> Option<Action> {
    if !world.on {
        return Some(Action::Restart);
    }
    if !world.disk.queue.is_empty() {
        return Some(Action::Disk);
    }
    if let Some(destination) = world.moods.iter().position(|mood| *mood != Mood::Well) {
        return Some(Action::Mood(destination as u8, Mood::Well));
    }
    if let Some(message) = world.wire.first() {
        return Some(Action::Arrive(message.label));
    }
    let producer = (0..world.setup.producers).find(|&producer| world.current(producer).is_some());
    producer.map(Action::Submit).or_else(|| world.engine.next_wake().map(|_| Action::Elapse))
}
