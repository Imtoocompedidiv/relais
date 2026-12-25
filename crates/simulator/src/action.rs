//! A life is a list of actions. Each one names what it acts on, so that it still
//! means the same thing when others are taken out of the list.

use std::fmt;
use std::str::FromStr;

use crate::disk::Fate;

/// A message on the network. `nth` counts the requests, or the calls, made for
/// the same event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Label {
    pub kind: Kind,
    pub event: u8,
    pub nth: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// From a producer to the service.
    Request,
    /// The answer to that producer.
    Receipt,
    /// From the service to a destination.
    Call,
    /// The answer of that destination.
    Answer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mood {
    Well,
    /// Answers 500 to everything.
    Refusing,
    /// Answers 503, and asks for some patience.
    Overloaded,
    /// Accepts no connection.
    Unreachable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// A producer sends its current event, for the first time or again.
    Submit(u8),
    Arrive(Label),
    Lose(Label),
    /// The message arrives, and a copy of it stays on the network.
    Repeat(Label),
    /// The disk carries out its oldest order.
    Disk,
    /// The disk fails its oldest order. The mask says what it did all the same.
    DiskFails(u64),
    /// Nothing happens until the next instant the service waits for.
    Elapse,
    /// The machine is frozen for some milliseconds while the world goes on.
    Sleep(u32),
    /// Its calendar is moved by some seconds.
    Shift(i32),
    /// Its calendar stops, or goes on.
    Freeze,
    Mood(u8, Mood),
    /// An operator replays the oldest dead letter.
    Replay,
    /// The process is killed after the disk has done so many more orders.
    Kill(u8),
    /// The power goes.
    Cut(Fate),
    /// One bit decays on the platter while the machine is off.
    Rot(u16, u8),
    Restart,
}

const KINDS: [(char, Kind); 4] =
    [('q', Kind::Request), ('r', Kind::Receipt), ('c', Kind::Call), ('a', Kind::Answer)];
const MOODS: [(char, Mood); 4] =
    [('w', Mood::Well), ('r', Mood::Refusing), ('o', Mood::Overloaded), ('u', Mood::Unreachable)];

fn sign<T: PartialEq + Copy>(table: &[(char, T)], value: T) -> char {
    table.iter().find(|(_, known)| *known == value).expect("the table is complete").0
}

/// Short text form, used in links and on the command line: one word per action.
impl fmt::Display for Action {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let label = |label: &Label| format!("{}{}.{}", sign(&KINDS, label.kind), label.event, label.nth);
        match self {
            Self::Submit(producer) => write!(f, "s{producer}"),
            Self::Arrive(to) => write!(f, "{}", label(to)),
            Self::Lose(to) => write!(f, "l{}", label(to)),
            Self::Repeat(to) => write!(f, "2{}", label(to)),
            Self::Disk => write!(f, "d"),
            Self::DiskFails(kept) => write!(f, "f{kept:x}"),
            Self::Elapse => write!(f, "e"),
            Self::Sleep(duration) => write!(f, "z{duration}"),
            Self::Shift(seconds) => write!(f, "t{seconds}"),
            Self::Freeze => write!(f, "i"),
            Self::Mood(destination, mood) => write!(f, "m{destination}{}", sign(&MOODS, *mood)),
            Self::Replay => write!(f, "p"),
            Self::Kill(done) => write!(f, "k{done}"),
            Self::Cut(Fate { done, kept, names, stale }) => {
                write!(f, "x{done:x}.{kept:x}.{names:x}.{}", *stale as u8)
            }
            Self::Rot(at, flip) => write!(f, "o{at}.{flip}"),
            Self::Restart => write!(f, "b"),
        }
    }
}

impl FromStr for Action {
    type Err = ();

    fn from_str(word: &str) -> Result<Self, ()> {
        fn number<T: FromStr>(text: &str) -> Result<T, ()> {
            text.parse().map_err(drop)
        }
        fn label(text: &str) -> Result<Label, ()> {
            let sign = text.chars().next().ok_or(())?;
            let kind = KINDS.iter().find(|(known, _)| *known == sign).ok_or(())?.1;
            let (event, nth) = text.get(1..).and_then(|rest| rest.split_once('.')).ok_or(())?;
            Ok(Label { kind, event: number(event)?, nth: number(nth)? })
        }
        let sign = word.chars().next().ok_or(())?;
        let rest = word.get(1..).ok_or(())?;
        Ok(match sign {
            's' => Self::Submit(number(rest)?),
            'q' | 'r' | 'c' | 'a' => Self::Arrive(label(word)?),
            'l' => Self::Lose(label(rest)?),
            '2' => Self::Repeat(label(rest)?),
            'd' => Self::Disk,
            'f' => Self::DiskFails(u64::from_str_radix(rest, 16).map_err(drop)?),
            'e' => Self::Elapse,
            'z' => Self::Sleep(number(rest)?),
            't' => Self::Shift(number(rest)?),
            'i' => Self::Freeze,
            'm' => {
                let (destination, mood) = rest.split_at_checked(rest.len().wrapping_sub(1)).ok_or(())?;
                let mood = MOODS.iter().find(|(known, _)| mood.starts_with(*known)).ok_or(())?.1;
                Self::Mood(number(destination)?, mood)
            }
            'p' => Self::Replay,
            'k' => Self::Kill(number(rest)?),
            'x' => {
                let mut parts = rest.split('.');
                let mut hex = || u64::from_str_radix(parts.next().ok_or(())?, 16).map_err(drop);
                let (done, kept, names, stale) = (hex()?, hex()?, hex()?, hex()?);
                Self::Cut(Fate { done: done as u8, kept, names: names as u8, stale: stale == 1 })
            }
            'o' => {
                let (at, flip) = rest.split_once('.').ok_or(())?;
                Self::Rot(number(at)?, number(flip)?)
            }
            'b' => Self::Restart,
            _ => return Err(()),
        })
    }
}

pub fn write_actions(actions: &[Action]) -> String {
    actions.iter().map(Action::to_string).collect::<Vec<_>>().join("~")
}

pub fn read_actions(text: &str) -> Option<Vec<Action>> {
    text.split('~').filter(|word| !word.is_empty()).map(|word| word.parse().ok()).collect()
}
