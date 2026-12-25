//! One run of the real program.

use std::io::{BufRead, BufReader, Read};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

pub struct Program {
    child: Child,
    struck: bool,
}

/// The program built by `cargo build --release --package relais`.
pub fn default_path() -> String {
    format!("target/release/relais{}", std::env::consts::EXE_SUFFIX)
}

pub fn write_settings(directory: &Path, data: &Path, lines: &str) -> Result<PathBuf, String> {
    let file = directory.join("settings");
    let text = format!("listen 127.0.0.1:0\ntoken {}\ndata {}\n{lines}", crate::town::TOKEN, data.display());
    std::fs::write(&file, text).map_err(|error| format!("{}: {error}", file.display()))?;
    Ok(file)
}

impl Program {
    pub fn start(program: &str, settings: &Path) -> Result<Self, String> {
        let child = Command::new(program)
            .arg("serve")
            .arg(settings)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("{program}: {error}"))?;
        Ok(Self { child, struck: false })
    }

    /// Waits until recovery is over.
    pub fn address(&mut self) -> Result<SocketAddr, String> {
        let mut line = String::new();
        let mut output = BufReader::new(self.child.stdout.as_mut().expect("piped"));
        output.read_line(&mut line).map_err(|error| error.to_string())?;
        let address = line.trim().strip_prefix("listening on ").and_then(|address| address.parse().ok());
        match address {
            Some(address) => Ok(address),
            None => Err(format!("the service did not start: {}", self.end()?)),
        }
    }

    /// Kills the process without waiting for its end, which a frozen disk may
    /// delay.
    pub fn strike(&mut self) -> Result<(), String> {
        match self.child.try_wait() {
            Ok(None) => {
                self.struck = true;
                self.child.kill().map_err(|error| error.to_string())
            }
            Ok(Some(status)) => Err(format!("the service stopped on its own, {status}: {}", self.end()?)),
            Err(error) => Err(error.to_string()),
        }
    }

    /// Kills the process if it still runs, and returns what it had to say. A
    /// service that has stopped on its own is an error.
    pub fn kill(&mut self) -> Result<String, String> {
        let alone = self.child.try_wait().map_err(|error| error.to_string())?;
        let said = self.end()?;
        match alone.filter(|_| !self.struck) {
            None => Ok(said),
            Some(status) => Err(format!("the service stopped on its own, {status}: {said}")),
        }
    }

    /// SIGKILL on Unix, TerminateProcess on Windows: nothing the program could
    /// notice in either case.
    fn end(&mut self) -> Result<String, String> {
        self.child.kill().and_then(|()| self.child.wait()).map_err(|error| error.to_string())?;
        let mut said = String::new();
        self.child.stderr.as_mut().expect("piped").read_to_string(&mut said).ok();
        Ok(said)
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
