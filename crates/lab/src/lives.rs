//! Campaigns in the simulator.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, mpsc};
use std::time::Instant;

use engine::Sabotage;
use simulator::{Life, Tally, live, live_and_shrink, write_actions};

use crate::options::Options;

type Outcome = Result<(), String>;

pub fn sabotage(name: &str) -> Result<Sabotage, String> {
    let known = |sabotage: &Sabotage| format!("{sabotage:?}").eq_ignore_ascii_case(name);
    Sabotage::ALL.into_iter().find(known).ok_or_else(|| format!("no fault is called {name}"))
}

/// A sabotaged engine may panic, which counts as a failure of its life. The
/// message would only hide the verdicts.
fn hush() {
    std::panic::set_hook(Box::new(|_| {}));
}

pub fn lives(options: &mut Options) -> Outcome {
    let from: u64 = options.get("from", 0)?;
    let count: u64 = options.get("count", 100_000)?;
    let threads: u64 = options.get("threads", 4)?;
    let write = options.text("write");
    options.done()?;
    hush();

    let start = Instant::now();
    let next = AtomicU64::new(from);
    let (sender, results) = mpsc::channel();
    let mut tally = Tally::default();
    let mut failures = Vec::new();
    std::thread::scope(|scope| {
        for _ in 0..threads {
            let (sender, next) = (sender.clone(), &next);
            scope.spawn(move || {
                loop {
                    // By blocks, so that threads rarely meet.
                    let block = next.fetch_add(256, Ordering::Relaxed);
                    if block >= from + count {
                        break;
                    }
                    let mut tally = Tally::default();
                    let mut failures = Vec::new();
                    for seed in block..(block + 256).min(from + count) {
                        let life = live(seed, None);
                        tally.add(&life.tally);
                        if life.violation.is_some() {
                            failures.push(seed);
                        }
                    }
                    if sender.send((tally, failures)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(sender);
        for (part, seeds) in results {
            tally.add(&part);
            failures.extend(seeds);
        }
    });
    let seconds = start.elapsed().as_secs_f64();

    println!(
        "{count} lives in {seconds:.1} s, {:.0} per second on {threads} threads",
        count as f64 / seconds
    );
    for (name, value) in tally.named() {
        println!("{value:>14}  {name}");
    }
    if let Some(path) = write {
        let mut fields = vec![
            format!("\"lives\": {count}"),
            format!("\"seconds\": {seconds:.1}"),
            format!("\"threads\": {threads}"),
        ];
        fields.extend(tally.named().map(|(name, value)| format!("\"{name}\": {value}")));
        std::fs::write(&path, format!("{{\n  {}\n}}\n", fields.join(",\n  ")))
            .map_err(|error| error.to_string())?;
    }
    failures.sort_unstable();
    for &seed in failures.iter().take(5) {
        tell(seed, None);
    }
    if failures.is_empty() { Ok(()) } else { Err(format!("{} lives broke a promise", failures.len())) }
}

/// One number for many lives. The WebAssembly build must find the same one.
pub fn digest(options: &mut Options) -> Outcome {
    let from: u64 = options.get("from", 0)?;
    let count: u64 = options.get("count", 5000)?;
    options.done()?;
    let fold = |sum: u64, seed| sum.rotate_left(7) ^ live(seed, None).digest;
    println!("{:016x}", (from..from + count).fold(0, fold));
    Ok(())
}

pub fn life(options: &mut Options) -> Outcome {
    let seed = options.word().ok_or("which life?")?.parse().map_err(|_| "a life is a number")?;
    let sabotage = options.text("fault").map(|name| sabotage(&name)).transpose()?;
    options.done()?;
    hush();
    tell(seed, sabotage);
    Ok(())
}

fn tell(seed: u64, sabotage: Option<Sabotage>) {
    let line = |life: &Life| {
        let verdict = life.violation.map_or("every promise kept".into(), |broken| {
            let event = broken.event.map(|event| format!(" for event {}", simulator::letter(event)));
            format!("{:?} is broken ({}){}", broken.promise, broken.reason, event.unwrap_or_default())
        });
        format!("{} steps, {verdict}\n  {}", life.actions.len(), write_actions(&life.actions))
    };
    let life = live(seed, sabotage);
    println!("life {seed}: {}", line(&life));
    println!("  digest {:016x}", life.digest);
    if let Some((_, short)) = live_and_shrink(seed, sabotage) {
        println!("shortened: {}", line(&short));
        if let Some(halt) = &short.halt {
            println!("  {halt:?}");
        }
    }
}

/// One campaign looks for a fault from a given seed on, as someone would who
/// does not know what to look for.
struct Hunt {
    lives: u64,
    steps: usize,
}

const GIVE_UP: u64 = 3_000_000;

fn hunt(sabotage: Sabotage, from: u64) -> Option<Hunt> {
    let seed = (from..from + GIVE_UP).find(|&seed| live(seed, Some(sabotage)).violation.is_some())?;
    let (_, short) = live_and_shrink(seed, Some(sabotage)).expect("a life is always the same");
    Some(Hunt { lives: seed - from + 1, steps: short.actions.len() })
}

pub fn faults(options: &mut Options) -> Outcome {
    let campaigns: u64 = options.get("campaigns", 20)?;
    let threads: u64 = options.get("threads", 4)?;
    let only = options.text("only").map(|name| sabotage(&name)).transpose()?;
    let write = options.text("write");
    options.done()?;
    hush();

    let chosen: Vec<_> =
        Sabotage::ALL.into_iter().filter(|known| only.is_none_or(|only| only == *known)).collect();
    let mut rows = Vec::new();
    let mut missed = Vec::new();
    println!("{:<24}{:>10}{:>10}{:>10}{:>10}", "fault", "median", "worst", "steps", "missed");
    for sabotage in chosen {
        let next = AtomicU64::new(0);
        let hunts = Mutex::new(Vec::new());
        std::thread::scope(|scope| {
            for _ in 0..threads {
                scope.spawn(|| {
                    loop {
                        let campaign = next.fetch_add(1, Ordering::Relaxed);
                        if campaign >= campaigns {
                            break;
                        }
                        // Far apart, so that no two campaigns share a life.
                        let hunt = hunt(sabotage, (campaign + 1) << 32);
                        hunts.lock().unwrap().push(hunt);
                    }
                });
            }
        });
        let hunts = hunts.into_inner().unwrap();
        let mut lives: Vec<u64> = hunts.iter().flatten().map(|hunt| hunt.lives).collect();
        lives.sort_unstable();
        let failed = hunts.len() - lives.len();
        let median = lives.get(lives.len() / 2).copied().unwrap_or(0);
        let worst = lives.last().copied().unwrap_or(0);
        let steps = hunts.iter().flatten().map(|hunt| hunt.steps).min().unwrap_or(0);
        println!("{:<24}{median:>10}{worst:>10}{steps:>10}{failed:>10}", format!("{sabotage:?}"));
        rows.push(format!(
            "  {{ \"fault\": \"{sabotage:?}\", \"campaigns\": {campaigns}, \"median\": {median}, \
             \"worst\": {worst}, \"steps\": {steps} }}"
        ));
        if failed > 0 {
            missed.push(format!("{sabotage:?}"));
        }
    }
    if let Some(path) = write {
        std::fs::write(&path, format!("[\n{}\n]\n", rows.join(",\n"))).map_err(|error| error.to_string())?;
    }
    if missed.is_empty() { Ok(()) } else { Err(format!("not always caught: {}", missed.join(", "))) }
}
