//! Real power cuts, without the electrician. A killed process loses nothing that
//! it has written, because the system still holds it: SIGKILL cannot tell a
//! program that calls fsync from one that never does. Here the ext4 file system
//! of the service lives in an image behind a device-mapper target. To cut the
//! power, the device is frozen while the service works, the image is copied, and
//! the next run starts from the copy: whatever the system had not yet written
//! is lost, as it would be with the memory of the machine.
//!
//! What the volatile cache of the drive itself might lose or reorder is not
//! covered. The simulator covers it.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use engine::Random;

use crate::kill::{SETTINGS, drain, fault_line, publish};
use crate::options::Options;
use crate::program::{Program, default_path, write_settings};
use crate::town::Town;

const NAME: &str = "relais-ordeal";
const IMAGE_BYTES: u64 = 64 << 20;

fn run(program: &str, words: &[&str]) -> Result<String, String> {
    let output = Command::new(program).args(words).output().map_err(|error| format!("{program}: {error}"))?;
    if !output.status.success() {
        return Err(format!("{program} {}: {}", words.join(" "), String::from_utf8_lossy(&output.stderr)));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().into())
}

fn root(words: &[&str]) -> Result<String, String> {
    run("sudo", words)
}

/// An ext4 file system in an image, mounted through a device that can freeze.
struct Machine {
    image: PathBuf,
    place: PathBuf,
    device: String,
}

impl Machine {
    fn boot(image: &Path, place: &Path) -> Result<Self, String> {
        let device = root(&["losetup", "--find", "--show", &image.display().to_string()])?;
        let table = format!("0 {} linear {device} 0", IMAGE_BYTES / 512);
        root(&["dmsetup", "create", NAME, "--table", &table])?;
        // Replays the journal of the file system, as after a power cut.
        root(&["mount", &format!("/dev/mapper/{NAME}"), &place.display().to_string()])?;
        Ok(Self { image: image.into(), place: place.into(), device })
    }

    /// Copies what is on the disk at this instant. Writes under way have ended,
    /// and none begins before `thaw`.
    fn freeze(&self, copy: &Path) -> Result<(), String> {
        root(&["dmsetup", "suspend", "--noflush", "--nolockfs", NAME])?;
        run("cp", &["--sparse=always", &self.image.display().to_string(), &copy.display().to_string()])?;
        Ok(())
    }

    fn thaw(&self) -> Result<(), String> {
        root(&["dmsetup", "resume", NAME]).map(drop)
    }

    fn shut(self) -> Result<(), String> {
        root(&["umount", &self.place.display().to_string()])?;
        root(&["dmsetup", "remove", "--retry", NAME])?;
        root(&["losetup", "--detach", &self.device]).map(drop)
    }
}

pub fn plug(options: &mut Options) -> Result<(), String> {
    let cuts: u64 = options.get("cuts", 100)?;
    let seed: u64 = options.get("seed", 1)?;
    let program = options.text("program").unwrap_or_else(default_path);
    let directory = PathBuf::from(options.text("dir").unwrap_or("target/power".into()));
    let fault = fault_line(options);
    let write = options.text("write");
    options.done()?;

    let _ = std::fs::remove_dir_all(&directory);
    let place = directory.join("disk");
    std::fs::create_dir_all(&place).map_err(|error| error.to_string())?;
    let (image, copy) = (directory.join("image"), directory.join("copy"));
    let file = std::fs::File::create(&image).map_err(|error| error.to_string())?;
    file.set_len(IMAGE_BYTES).map_err(|error| error.to_string())?;
    run("mkfs.ext4", &["-q", "-F", "-E", "root_owner", &image.display().to_string()])?;

    let town = Town::build(8, seed);
    let settings =
        write_settings(&directory, &place.join("data"), &format!("{SETTINGS}{fault}{}", town.settings()))?;
    let mut random = Random::new(seed);
    let mut unfinished = 0;
    let start = Instant::now();
    for round in 0..cuts {
        if round > 0 && round % 50 == 0 {
            eprintln!("{round} power cuts in {} s", start.elapsed().as_secs());
        }
        let after = |error: String| format!("after {round} power cuts, {error}");
        let machine = Machine::boot(&image, &place)?;
        let mut service = Program::start(&program, &settings)?;
        let work = service.address().and_then(|address| {
            town.question(address)?;
            town.open(Some(address));
            Ok(())
        });
        if work.is_ok() {
            std::thread::sleep(Duration::from_millis(5 + random.under(400)));
            machine.freeze(&copy)?;
            // An answer that left before this point spoke of an fsync that had
            // ended before the freeze. Dead before the thaw, the process cannot
            // send another one.
            service.strike()?;
            town.open(None);
            machine.thaw()?;
        }
        let said = service.kill();
        machine.shut()?;
        work.map_err(after)?;
        unfinished += said.map_err(after)?.contains("unfinished write") as u64;
        std::fs::rename(&copy, &image).map_err(|error| error.to_string())?;
    }
    let machine = Machine::boot(&image, &place)?;
    let mut service = Program::start(&program, &settings)?;
    let tally = service.address().and_then(|address| {
        town.question(address)?;
        town.open(Some(address));
        drain(&town, address)?;
        town.close()
    });
    let said = service.kill();
    machine.shut()?;
    let tally = tally.map_err(|error| format!("after {cuts} power cuts, {error}"))?;
    unfinished += said?.contains("unfinished write") as u64;
    publish(
        write,
        &[
            ("cuts", cuts),
            ("unfinished_writes_cut", unfinished),
            ("events_accepted", tally.accepted as u64),
            ("deliveries", tally.deliveries),
            ("repeated_deliveries", tally.repeated),
            ("seconds", start.elapsed().as_secs()),
        ],
    )
}
