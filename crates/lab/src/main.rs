//! Workbench of the project: campaigns in the simulator, ordeals of the real
//! program, measurements.

mod bench;
mod kill;
mod lives;
mod options;
mod plug;
mod program;
mod town;

use options::Options;

const USAGE: &str = "\
lab lives [--from N] [--count N] [--threads N] [--write FILE]
    Lives through so many seeds with the engine as it is. Fails on a broken promise.
lab faults [--campaigns N] [--threads N] [--only NAME] [--write FILE]
    Breaks the engine on purpose, one rule at a time, and counts the lives that
    the simulator needs to notice.
lab life SEED [--fault NAME]
    Tells one life, then the shortest one that fails in the same way.
lab digest [--from N] [--count N]
    Folds so many lives into one number.
lab kill [--kills N] [--seed N] [--program FILE] [--fault NAME] [--dir DIR] [--write FILE]
    Kills the real program so many times while it works, and checks its promises.
lab plug [--cuts N] [--seed N] [--program FILE] [--fault NAME] [--dir DIR] [--write FILE]
    Does the same with power cuts. Linux only, needs sudo, losetup and dmsetup.
lab bench [--seconds N] [--size BYTES] [--program FILE] [--dir DIR] [--write FILE]
    Measures how fast the real program accepts events.";

fn main() {
    let mut options = Options::from_env();
    let outcome = match options.word().as_deref() {
        Some("lives") => lives::lives(&mut options),
        Some("faults") => lives::faults(&mut options),
        Some("life") => lives::life(&mut options),
        Some("digest") => lives::digest(&mut options),
        Some("kill") => kill::kill(&mut options),
        Some("plug") => plug::plug(&mut options),
        Some("bench") => bench::bench(&mut options),
        _ => Err(USAGE.into()),
    };
    if let Err(message) = outcome {
        eprintln!("{message}");
        std::process::exit(1);
    }
}
