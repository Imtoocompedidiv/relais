use std::path::Path;
use std::process::ExitCode;

use relais::settings::Settings;
use relais::{inspect, server};

const USAGE: &str = "\
relais serve FILE     starts the service described by a settings file
relais inspect DIR    prints the log kept in a directory, record by record";

fn main() -> ExitCode {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let outcome = match words[..] {
        ["serve", file] => Settings::read(Path::new(file)).and_then(server::serve),
        ["inspect", directory] => inspect::inspect(Path::new(directory)),
        _ => Err(USAGE.into()),
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
