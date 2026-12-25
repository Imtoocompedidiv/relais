//! The settings file: one setting per line, `#` for comments.

use std::fmt::Display;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use engine::{Config, Destination, sign};

pub struct Settings {
    pub listen: String,
    pub data: PathBuf,
    /// What producers and operators must present.
    pub token: String,
    /// Certificate authorities to trust besides the public ones.
    pub trust: Option<PathBuf>,
    pub engine: Config,
    /// Address of each destination, in the order of the configuration.
    pub addresses: Vec<Address>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    pub secure: bool,
    pub host: String,
    pub port: u16,
    pub path: String,
}

impl Settings {
    pub fn read(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
        Self::parse(&text).map_err(|error| format!("{}, {error}", path.display()))
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let mut settings = Self {
            listen: "127.0.0.1:4310".into(),
            data: "relais-data".into(),
            token: String::new(),
            trust: None,
            engine: Config::default(),
            addresses: Vec::new(),
        };
        for (rank, line) in text.lines().enumerate() {
            let words: Vec<&str> = line.split('#').next().unwrap_or("").split_whitespace().collect();
            if let Some((name, values)) = words.split_first() {
                settings.set(name, values).map_err(|error| format!("line {}: {error}", rank + 1))?;
            }
        }
        if settings.token.len() < 24 {
            return Err("`token` must have at least 24 characters".into());
        }
        if settings.addresses.is_empty() {
            return Err("no `destination`".into());
        }
        Ok(settings)
    }

    fn set(&mut self, name: &str, values: &[&str]) -> Result<(), String> {
        let engine = &mut self.engine;
        match (name, values) {
            ("listen", [address]) => self.listen = address.to_string(),
            ("data", [path]) => self.data = path.into(),
            ("token", [token]) => self.token = token.to_string(),
            ("trust", [path]) => self.trust = Some(path.into()),
            ("destination", [name, address, secret]) => {
                if name.len() > 64
                    || !name.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
                {
                    return Err(format!(
                        "`{name}` is not a name: letters, digits, `-`, `_` and `.`, 64 at most"
                    ));
                }
                if engine.destinations.iter().any(|known| known.name == *name) {
                    return Err(format!("`{name}` is already a destination"));
                }
                let secret =
                    sign::secret(secret).ok_or("the secret must be `whsec_` and 24 to 64 bytes in base64")?;
                self.addresses.push(address.parse()?);
                engine.destinations.push(Destination { name: name.to_string(), secret });
            }
            ("timeout", [value]) => engine.timeout = duration(value)?,
            ("first-delay", [value]) => engine.first_delay = duration(value)?,
            ("longest-delay", [value]) => engine.longest_delay = duration(value)?,
            ("refusals", [value]) => engine.refusals = number(value, 1)?,
            ("patience", [value]) => engine.patience = duration(value)?,
            ("retention", [value]) => engine.retention = duration(value)?,
            ("lazy-sync", [value]) => engine.lazy_sync = duration(value)?,
            ("segment-size", [value]) => {
                engine.segment_bytes =
                    u32::try_from(size(value)?.max(4096)).map_err(|_| "4G is the limit")?;
            }
            ("log-size", [value]) => engine.log_bytes = size(value)?,
            ("memory", [value]) => engine.memory_bytes = size(value)? as usize,
            ("body-size", [value]) => engine.body_bytes = size(value)?.min(16 << 20) as usize,
            #[cfg(feature = "sabotage")]
            ("fault", [name]) => {
                let known = |fault: &engine::Sabotage| format!("{fault:?}").eq_ignore_ascii_case(name);
                engine.sabotage = Some(engine::Sabotage::ALL.into_iter().find(known).ok_or("unknown fault")?);
            }
            _ => return Err(format!("`{name}` is unknown, or has the wrong number of values")),
        }
        Ok(())
    }
}

fn number<T: FromStr + PartialOrd + Display>(text: &str, least: T) -> Result<T, String> {
    text.parse().ok().filter(|value| *value >= least).ok_or(format!("`{text}` is not a number from {least}"))
}

fn with_unit(text: &str, units: &[(&str, u64)]) -> Option<u64> {
    let digits = text.len() - text.trim_start_matches(|digit: char| digit.is_ascii_digit()).len();
    let (value, unit) = text.split_at(digits);
    let factor = units.iter().find(|(name, _)| *name == unit)?.1;
    value.parse::<u64>().ok()?.checked_mul(factor)
}

/// Milliseconds.
fn duration(text: &str) -> Result<u64, String> {
    with_unit(text, &[("ms", 1), ("s", 1000), ("m", 60_000), ("h", 3_600_000), ("d", 86_400_000)])
        .ok_or(format!("`{text}` is not a duration such as 500ms, 20s, 5m, 6h or 3d"))
}

fn size(text: &str) -> Result<u64, String> {
    with_unit(text, &[("", 1), ("k", 1 << 10), ("M", 1 << 20), ("G", 1 << 30)])
        .ok_or(format!("`{text}` is not a size such as 4096, 256k, 8M or 4G"))
}

impl FromStr for Address {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let wrong = || format!("`{text}` is not an http or https address");
        let (scheme, rest) = text.split_once("://").ok_or_else(wrong)?;
        let secure = match scheme {
            "https" => true,
            "http" => false,
            _ => return Err(wrong()),
        };
        let slash = rest.find(['/', '?']).unwrap_or(rest.len());
        let (authority, path) = rest.split_at(slash);
        let default = if secure { 443 } else { 80 };
        let (host, port) = match authority.rsplit_once(':') {
            // The last colon of an IPv6 address without a port is inside brackets.
            Some((host, port)) if !port.ends_with(']') => (host, port.parse().map_err(|_| wrong())?),
            _ => (authority, default),
        };
        if host.is_empty() || host.contains('@') || !text.bytes().all(|byte| byte.is_ascii_graphic()) {
            return Err(wrong());
        }
        let path = if path.starts_with('/') { path.into() } else { format!("/{path}") };
        Ok(Self { secure, host: host.into(), port, path })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw";

    #[test]
    fn a_whole_file() {
        let text = format!(
            "# comment\nlisten 0.0.0.0:80\ntoken {}\ntimeout 1500ms # short\nsegment-size 1M\n\n\
             destination billing https://example.com:8443/hooks?x=1 {SECRET}\n",
            "t".repeat(24)
        );
        let settings = Settings::parse(&text).unwrap();
        assert_eq!((settings.listen.as_str(), settings.engine.timeout), ("0.0.0.0:80", 1500));
        assert_eq!(settings.engine.segment_bytes, 1 << 20);
        let address =
            Address { secure: true, host: "example.com".into(), port: 8443, path: "/hooks?x=1".into() };
        assert_eq!(settings.addresses, [address]);
        assert_eq!(settings.engine.destinations[0].secret.len(), 24);
    }

    #[test]
    fn mistakes_are_named() {
        let with = |line: &str| Settings::parse(&format!("token {}\n{line}", "t".repeat(24))).err().unwrap();
        assert!(with("tiemout 3s").starts_with("line 2: `tiemout` is unknown"));
        assert!(with("timeout 3").contains("not a duration"));
        assert!(with(&format!("destination a ftp://x {SECRET}")).contains("not an http"));
        assert!(with(&format!("destination a/b http://x {SECRET}")).contains("not a name"));
        assert!(with("destination a http://x whsec_abc").contains("the secret"));
        assert!(with("").contains("no `destination`"));
        assert!(Settings::parse("token short").err().unwrap().contains("24 characters"));
    }

    #[test]
    fn addresses() {
        let read = |text: &str| text.parse::<Address>().map(|at| (at.secure, at.host, at.port, at.path));
        assert_eq!(read("http://[::1]:5000"), Ok((false, "[::1]".into(), 5000, "/".into())));
        assert_eq!(read("http://[::1]/a"), Ok((false, "[::1]".into(), 80, "/a".into())));
        assert_eq!(read("https://h?q"), Ok((true, "h".into(), 443, "/?q".into())));
        assert!(read("https://user@h/").is_err());
        assert!(read("https://h:99999/").is_err());
        assert!(read("https:///x").is_err());
    }
}
