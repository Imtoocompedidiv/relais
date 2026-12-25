//! Shortens a failing life while it keeps failing in the same way, until no
//! single action and no pair of actions can be taken out of it.

use std::sync::Arc;

use crate::action::Action;
use crate::disk::Fate;
use crate::life::{Life, replay};
use crate::setup::Setup;

pub fn shrink(setup: &Arc<Setup>, life: Life) -> Life {
    let mut best = Attempts { setup, life };
    loop {
        let before = best.life.actions.clone();
        best.remove_runs();
        best.simplify();
        if best.life.actions.len() <= 60 {
            best.remove_pairs();
        }
        if best.life.actions == before {
            return best.life;
        }
    }
}

struct Attempts<'a> {
    setup: &'a Arc<Setup>,
    life: Life,
}

impl Attempts<'_> {
    /// Keeps `actions` if it breaks the same promise in fewer steps, or in as
    /// many steps when `simpler` says that it reads better.
    fn attempt(&mut self, actions: &[Action], simpler: bool) -> bool {
        let life = replay(self.setup, actions);
        let kind = |life: &Life| life.violation.map(|violation| (violation.promise, violation.reason));
        let (length, best) = (life.actions.len(), self.life.actions.len());
        let kept = kind(&life) == kind(&self.life) && (length < best || simpler && length == best);
        if kept {
            self.life = life;
        }
        kept
    }

    fn remove_runs(&mut self) {
        let mut size = self.life.actions.len() / 2;
        while size > 0 {
            let mut at = 0;
            while at < self.life.actions.len() {
                let mut actions = self.life.actions.clone();
                actions.drain(at..(at + size).min(self.life.actions.len()));
                if !self.attempt(&actions, false) {
                    at += size;
                }
            }
            size /= 2;
        }
    }

    fn remove_pairs(&mut self) {
        let mut first = 0;
        while first < self.life.actions.len() {
            let mut second = first + 1;
            while second < self.life.actions.len() {
                let mut actions = self.life.actions.clone();
                actions.remove(second);
                actions.remove(first);
                if !self.attempt(&actions, false) {
                    second += 1;
                }
            }
            first += 1;
        }
    }

    /// Replaces the details of an accident by the plainest that still do.
    fn simplify(&mut self) {
        for at in 0..self.life.actions.len() {
            let Some(&action) = self.life.actions.get(at) else { return };
            let plainer: Vec<Action> = match action {
                Action::Cut(fate) => plainer_fates(fate).into_iter().map(Action::Cut).collect(),
                Action::Kill(done) if done > 0 => vec![Action::Kill(0)],
                Action::DiskFails(kept) if kept > 0 => vec![Action::DiskFails(0)],
                Action::Sleep(duration) if duration != 1000 => vec![Action::Sleep(1000)],
                _ => Vec::new(),
            };
            for action in plainer {
                let mut actions = self.life.actions.clone();
                actions[at] = action;
                if self.attempt(&actions, true) {
                    break;
                }
            }
        }
    }
}

/// From the plainest: nothing survives, everything does, then one change at a time.
fn plainer_fates(fate: Fate) -> Vec<Fate> {
    let nothing = Fate::default();
    let everything = Fate { kept: u64::MAX, names: u8::MAX, ..nothing };
    let mut fates = vec![nothing, everything];
    fates.extend((1..=6).map(|count| Fate { kept: (1 << count) - 1, names: u8::MAX, ..nothing }));
    fates.extend([
        Fate { done: 0, ..fate },
        Fate { stale: false, ..fate },
        Fate { names: u8::MAX, ..fate },
        Fate { kept: u64::MAX, ..fate },
    ]);
    let rank = fates.iter().position(|plain| *plain == fate).unwrap_or(fates.len());
    fates.truncate(rank);
    fates
}
