//! The real program, killed again and again on a real file system.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use engine::Random;

use crate::options::Options;
use crate::program::{Program, default_path, write_settings};
use crate::town::Town;

/// Small segments and a short memory of keys, so that the log is always being
/// closed, copied and removed when the process dies.
pub const SETTINGS: &str = "segment-size 32k\nretention 5s\nfirst-delay 5ms\nlongest-delay 40ms\n\
                            timeout 2s\nlazy-sync 20ms\nrefusals 60000\n";

/// The numbers by which an ordeal is judged, printed and kept.
pub fn publish(write: Option<String>, rows: &[(&str, u64)]) -> Result<(), String> {
    for (name, value) in rows {
        println!("{value:>10}  {name}");
    }
    let Some(path) = write else { return Ok(()) };
    let fields: Vec<_> = rows.iter().map(|(name, value)| format!("  \"{name}\": {value}")).collect();
    std::fs::write(&path, format!("{{\n{}\n}}\n", fields.join(",\n"))).map_err(|error| error.to_string())
}

pub fn drain(town: &Town, address: SocketAddr) -> Result<(), String> {
    town.closing.store(true, Ordering::SeqCst);
    let limit = Instant::now() + Duration::from_secs(300);
    let mut line = None;
    loop {
        let lanes = town.ask(Some(address), &mut line, "GET", "/destinations", "", "");
        let (_, lanes) = lanes.ok_or("the service does not answer")?;
        if lanes.matches("\"queued\":0,").count() == crate::town::DESTINATIONS {
            return Ok(());
        }
        if Instant::now() > limit {
            return Err(format!("the queues do not empty: {lanes}"));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub fn fault_line(options: &mut Options) -> String {
    options.text("fault").map(|name| format!("fault {name}\n")).unwrap_or_default()
}

pub fn kill(options: &mut Options) -> Result<(), String> {
    let kills: u64 = options.get("kills", 1000)?;
    let seed: u64 = options.get("seed", 1)?;
    let program = options.text("program").unwrap_or_else(default_path);
    let directory = PathBuf::from(options.text("dir").unwrap_or("target/ordeal".into()));
    let fault = fault_line(options);
    let write = options.text("write");
    options.done()?;

    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let town = Town::build(8, seed);
    let settings = write_settings(
        &directory,
        &directory.join("data"),
        &format!("{SETTINGS}{fault}{}", town.settings()),
    )?;
    let mut random = Random::new(seed);
    let (mut early, mut unfinished) = (0, 0);
    let start = Instant::now();
    for round in 0..kills {
        if round > 0 && round % 500 == 0 {
            eprintln!("{round} kills in {} s", start.elapsed().as_secs());
        }
        let mut service = Program::start(&program, &settings)?;
        // One in five dies while it starts, or even before.
        if random.once_in(5) {
            std::thread::sleep(Duration::from_micros(random.under(8000)));
            early += 1;
        } else {
            let address = service.address().map_err(|error| format!("after {round} kills, {error}"))?;
            town.question(address).map_err(|error| format!("after {round} kills, {error}"))?;
            town.open(Some(address));
            std::thread::sleep(Duration::from_micros(random.under(60_000)));
            town.open(None);
        }
        let said = service.kill().map_err(|error| format!("after {round} kills, {error}"))?;
        unfinished += said.contains("unfinished write") as u64;
    }
    let mut service = Program::start(&program, &settings)?;
    let address = service.address()?;
    town.question(address)?;
    town.open(Some(address));
    drain(&town, address)?;
    let tally = town.close()?;
    service.kill()?;
    publish(
        write,
        &[
            ("kills", kills),
            ("kills_while_starting", early),
            ("unfinished_writes_cut", unfinished),
            ("events_accepted", tally.accepted as u64),
            ("deliveries", tally.deliveries),
            ("repeated_deliveries", tally.repeated),
            ("seconds", start.elapsed().as_secs()),
        ],
    )
}
