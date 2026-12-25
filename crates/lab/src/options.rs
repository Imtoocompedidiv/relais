//! Command line: words, then `--name value` pairs.

use std::str::FromStr;

pub struct Options(Vec<String>);

impl Options {
    pub fn from_env() -> Self {
        Self(std::env::args().skip(1).collect())
    }

    /// Next word that is not an option.
    pub fn word(&mut self) -> Option<String> {
        (self.0.first().is_some_and(|word| !word.starts_with("--"))).then(|| self.0.remove(0))
    }

    pub fn text(&mut self, name: &str) -> Option<String> {
        let at = self.0.iter().position(|word| word.strip_prefix("--") == Some(name))?;
        self.0.remove(at);
        (at < self.0.len()).then(|| self.0.remove(at))
    }

    pub fn get<T: FromStr>(&mut self, name: &str, default: T) -> Result<T, String> {
        match self.text(name) {
            Some(text) => text.parse().map_err(|_| format!("--{name} {text}: not a valid value")),
            None => Ok(default),
        }
    }

    /// Everything must have been understood.
    pub fn done(&self) -> Result<(), String> {
        if self.0.is_empty() { Ok(()) } else { Err(format!("unknown: {}", self.0.join(" "))) }
    }
}
