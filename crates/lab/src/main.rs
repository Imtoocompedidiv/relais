//! Workbench of the project: campaigns in the simulator, ordeals of the real
//! program, measurements.

mod lives;
mod options;

use options::Options;

const USAGE: &str = "\
lab lives [--from N] [--count N] [--threads N] [--write FILE]
    Lives through so many seeds with the engine as it is. Fails on a broken promise.
lab faults [--campaigns N] [--threads N] [--only NAME] [--write FILE]
    Breaks the engine on purpose, one rule at a time, and counts the lives that
    the simulator needs to notice.
lab life SEED [--fault NAME]
    Tells one life, then the shortest one that fails in the same way.";

fn main() {
    let mut options = Options::from_env();
    let outcome = match options.word().as_deref() {
        Some("lives") => lives::lives(&mut options),
        Some("faults") => lives::faults(&mut options),
        Some("life") => lives::life(&mut options),
        _ => Err(USAGE.into()),
    };
    if let Err(message) = outcome {
        eprintln!("{message}");
        std::process::exit(1);
    }
}
