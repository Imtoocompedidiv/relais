//! Requests of producers and operators.

use std::sync::Arc;

use crate::config::Sabotage;
use crate::engine::{Engine, Event, Place, Step};
use crate::io::{Client, Reply};
use crate::journal::Then;
use crate::record::{self, Record};
use crate::sign::Sha256;

fn half(digest: [u8; 32]) -> [u8; 16] {
    digest[..16].try_into().expect("half of 32 bytes")
}

/// Name of an idempotency key. The length keeps `a`+`bc` and `ab`+`c` apart.
pub(crate) fn key_name(destination: &str, key: &[u8]) -> [u8; 16] {
    half(Sha256::of(&[&[destination.len() as u8], destination.as_bytes(), key]))
}

pub(crate) fn body_digest(body: &[u8]) -> [u8; 16] {
    half(Sha256::of(&[body]))
}

impl Engine {
    pub(crate) fn submit(&mut self, client: Client, destination: &str, key: &[u8], body: Arc<[u8]>) {
        let Some(lane) = self.lanes.iter().position(|lane| lane.configured && lane.name == destination)
        else {
            return self.reply(client, Reply::UnknownDestination);
        };
        if key.is_empty() || key.len() > 255 || body.len() > self.config.body_bytes {
            return self.reply(client, Reply::Invalid);
        }
        let (name, digest) = (key_name(destination, key), body_digest(&body));
        if let Some(&number) = self.keys.get(&name) {
            return self.known(client, number, digest);
        }
        let size = record::event_size(destination.len(), key.len(), body.len());
        if self.journal.log_bytes() + size as u64 > self.config.log_bytes {
            return self.reply(client, Reply::Full);
        }

        let number = self.next;
        self.next += 1;
        let date = self.now.date;
        let record = Record::Event {
            number,
            turn: number,
            date,
            refusals: 0,
            dead: false,
            destination,
            key,
            body: &body,
        };
        self.append_event(number, record.content(), Then::Accept(number));
        let early = self.config.broken(Sabotage::EarlySend);
        let event = Event {
            lane,
            turn: number,
            date,
            refusals: 0,
            step: Step::Writing,
            place: Place { size: size as u32, ..Place::default() },
            key: name,
            digest,
            body: (early || self.room_for(&body)).then_some(body),
            clients: vec![client],
        };
        self.remember(number, event);
        if early {
            self.lanes[lane].queue.insert(number, number);
            self.attend(lane);
        }
    }

    pub(crate) fn room_for(&self, body: &[u8]) -> bool {
        self.held + body.len() <= self.config.memory_bytes
    }

    /// The key was already used. If its event is still on its way to the disk,
    /// this request waits for it: an answer now would promise too much.
    fn known(&mut self, client: Client, number: u64, digest: [u8; 16]) {
        let eager = self.config.broken(Sabotage::EagerDuplicate);
        let event = self.events.get_mut(&number).expect("keys lead to known events");
        if event.digest != digest {
            self.reply(client, Reply::KeyReused);
        } else if event.step == Step::Writing && !eager {
            event.clients.push(client);
        } else {
            self.reply(client, Reply::Accepted { number, again: true });
        }
    }

    /// The event is durable. Only now may anyone hear of it.
    pub(crate) fn accepted(&mut self, number: u64) {
        let Some(event) = self.events.get_mut(&number) else { return };
        let (lane, turn) = (event.lane, event.turn);
        // A sabotaged engine may have sent it already.
        if event.step == Step::Writing {
            event.step = Step::Queued;
            self.lanes[lane].queue.insert(turn, number);
        }
        let clients = std::mem::take(&mut self.events.get_mut(&number).expect("just seen").clients);
        for (rank, client) in clients.into_iter().enumerate() {
            self.reply(client, Reply::Accepted { number, again: rank > 0 });
        }
        self.attend(lane);
    }

    /// Puts a dead letter back at the end of the queue of its destination.
    pub(crate) fn replay(&mut self, client: Client, number: u64) {
        let (turn, date) = (self.next, self.now.date);
        match self.events.get_mut(&number) {
            Some(event) if event.step == Step::Dead => {
                self.next += 1;
                (event.step, event.turn, event.date, event.refusals) = (Step::Reviving, turn, date, 0);
                self.append(&Record::Replayed { number, turn, date }, Then::Revive(number, client));
            }
            _ => self.reply(client, Reply::NotDead),
        }
    }

    pub(crate) fn revived(&mut self, number: u64, client: Client) {
        let event = self.events.get_mut(&number).expect("a dead letter is never forgotten");
        event.step = Step::Queued;
        let (lane, turn) = (event.lane, event.turn);
        self.lanes[lane].queue.insert(turn, number);
        self.reply(client, Reply::Replayed);
        self.attend(lane);
    }
}
