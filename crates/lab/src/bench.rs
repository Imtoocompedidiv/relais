//! Speed of the real program, every fsync included.

use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::options::Options;
use crate::program::{Program, default_path, write_settings};
use crate::town::Town;

/// How many times per second the disk can write 4 KiB and sync it. No service
/// that answers one event at a time after an honest fsync goes faster.
fn syncs_per_second(directory: &std::path::Path) -> std::io::Result<f64> {
    let path = directory.join("syncs");
    let mut file = std::fs::File::create(&path)?;
    let (start, mut count) = (Instant::now(), 0);
    while start.elapsed() < Duration::from_secs(3) {
        file.write_all(&[7; 4096])?;
        file.sync_data()?;
        count += 1;
    }
    let rate = count as f64 / start.elapsed().as_secs_f64();
    std::fs::remove_file(path)?;
    Ok(rate)
}

pub fn bench(options: &mut Options) -> Result<(), String> {
    let seconds: u64 = options.get("seconds", 10)?;
    let size: usize = options.get("size", 200)?;
    let program = options.text("program").unwrap_or_else(default_path);
    let directory = PathBuf::from(options.text("dir").unwrap_or("target/bench".into()));
    let write = options.text("write");
    options.done()?;

    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let syncs = syncs_per_second(&directory).map_err(|error| error.to_string())?;
    println!("the disk alone: {syncs:.0} fsyncs per second");
    println!("{:>11}{:>12}{:>10}{:>10}{:>10}", "connections", "events/s", "p50 ms", "p99 ms", "max ms");
    let mut rows = Vec::new();
    for connections in [1, 8, 64, 256] {
        // Destinations are not called: only the way in is measured here.
        let town = Town::build(0, 1);
        town.closing.store(true, Ordering::SeqCst);
        let data = directory.join(format!("data-{connections}"));
        let closed = "destination d http://127.0.0.1:9/ whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw";
        let settings = write_settings(&directory, &data, closed)?;
        let mut service = Program::start(&program, &settings)?;
        let address = service.address()?;
        let body = Arc::new("x".repeat(size));
        let delays = Arc::new(Mutex::new(Vec::new()));
        let start = Instant::now();
        let limit = start + Duration::from_secs(seconds);
        std::thread::scope(|scope| {
            for connection in 0..connections {
                let (town, body, delays) = (town.clone(), body.clone(), delays.clone());
                scope.spawn(move || {
                    let mut mine = Vec::new();
                    let mut line = None;
                    while Instant::now() < limit {
                        let key = format!("{connection}-{}", mine.len());
                        let asked = Instant::now();
                        let answer = town.ask(Some(address), &mut line, "POST", "/events/d", &key, &body);
                        if answer.is_none_or(|(status, _)| status != 202) {
                            break;
                        }
                        mine.push(asked.elapsed().as_micros() as u64);
                    }
                    delays.lock().unwrap().extend(mine);
                });
            }
        });
        let elapsed = start.elapsed().as_secs_f64();
        service.kill()?;
        let mut delays = std::mem::take(&mut *delays.lock().unwrap());
        delays.sort_unstable();
        let rate = delays.len() as f64 / elapsed;
        let at = |share: f64| delays[((delays.len() - 1) as f64 * share) as usize] as f64 / 1000.0;
        let (half, most, all) = (at(0.5), at(0.99), at(1.0));
        println!("{connections:>11}{rate:>12.0}{half:>10.2}{most:>10.2}{all:>10.2}");
        rows.push(format!(
            "    {{ \"connections\": {connections}, \"events_per_second\": {rate:.0}, \"p50_ms\": {half:.2}, \
             \"p99_ms\": {most:.2} }}"
        ));
    }
    let Some(path) = write else { return Ok(()) };
    let text = format!(
        "{{\n  \"fsyncs_per_second\": {syncs:.0},\n  \"body_bytes\": {size},\n  \"rows\": [\n{}\n  ]\n}}\n",
        rows.join(",\n")
    );
    std::fs::write(&path, text).map_err(|error| error.to_string())
}
