//! What producers and operators can ask over HTTP.

use std::sync::mpsc::{Sender, sync_channel};

use engine::{Circuit, Engine, Phase, Reply, Stage};

use crate::http::{Request, Response};
use crate::server::{Message, Order};

#[derive(Clone)]
pub struct Api {
    pub token: String,
    pub engine: Sender<Message>,
}

/// The engine only goes away with the whole process.
const LEAVING: &str = "the service is stopping";

impl Api {
    pub fn answer(&self, request: Request) -> Response {
        let path = request.path.clone();
        let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        // Supervisors have no token, and learn nothing else.
        if parts[..] == ["health"] {
            return self.ask(health);
        }
        if !self.admits(&request) {
            return Response::error(401, "the token is missing or wrong");
        }
        match (request.method.as_str(), &parts[..]) {
            ("POST", ["events", destination]) => self.submit(destination, request),
            ("GET", ["events", id]) => {
                let id = id.to_string();
                self.ask(move |engine| {
                    let number = engine.number(&id);
                    match number.and_then(|number| event(engine, number)) {
                        Some(json) => Response::new(200, json),
                        None => Response::error(404, "no such event"),
                    }
                })
            }
            ("POST", ["events", id, "replay"]) => match self.order(Order::Replay { id: id.to_string() }) {
                Some((Reply::Replayed, _)) => Response::new(202, "{\"replayed\":true}".into()),
                Some((Reply::NotDead, _)) => Response::error(409, "no dead letter has this identifier"),
                _ => Response::error(503, LEAVING),
            },
            ("GET", ["dead"]) => self.ask(|engine| {
                let events: Vec<_> =
                    engine.dead_letters().filter_map(|number| event(engine, number)).collect();
                Response::new(200, format!("[{}]", events.join(",")))
            }),
            ("GET", ["destinations"]) => self.ask(destinations),
            (_, ["events", ..] | ["dead"] | ["destinations"]) => Response::error(405, "not with this method"),
            _ => Response::error(404, "nothing here"),
        }
    }

    /// Compares every byte whatever happens, so that the time taken says nothing.
    fn admits(&self, request: &Request) -> bool {
        let given = request.head.field("authorization").and_then(|value| value.strip_prefix("Bearer "));
        let (given, token) = (given.unwrap_or("").as_bytes(), self.token.as_bytes());
        given.len() == token.len() && given.iter().zip(token).fold(0, |sum, (a, b)| sum | (a ^ b)) == 0
    }

    fn submit(&self, destination: &str, request: Request) -> Response {
        let Some(key) = request.head.field("idempotency-key") else {
            return Response::error(400, "send an idempotency-key");
        };
        let order = Order::Submit {
            destination: destination.into(),
            key: key.as_bytes().into(),
            body: request.body.into(),
        };
        match self.order(order) {
            Some((Reply::Accepted { again, .. }, id)) => {
                Response::new(202, format!("{{\"id\":\"{id}\",\"duplicate\":{again}}}"))
            }
            Some((Reply::KeyReused, _)) => {
                Response::error(422, "this idempotency-key was used with another body")
            }
            Some((Reply::UnknownDestination, _)) => Response::error(404, "no such destination"),
            Some((Reply::Invalid, _)) => Response::error(400, "the idempotency-key takes 1 to 255 bytes"),
            Some((Reply::Full, _)) => Response::error(503, "the log is full"),
            _ => Response::error(503, LEAVING),
        }
    }

    /// Waits for the engine to carry out an order. Nothing limits the wait: an
    /// event is accepted when it is on disk, and not before.
    fn order(&self, order: Order) -> Option<(Reply, String)> {
        let (sender, receiver) = sync_channel(1);
        self.engine.send(Message::Order(order, sender)).ok()?;
        receiver.recv().ok()
    }

    fn ask(&self, question: impl FnOnce(&Engine) -> Response + Send + 'static) -> Response {
        let (sender, receiver) = sync_channel(1);
        let question = move |engine: &Engine| drop(sender.send(question(engine)));
        let asked = self.engine.send(Message::Question(Box::new(question))).is_ok();
        asked.then(|| receiver.recv().ok()).flatten().unwrap_or_else(|| Response::error(503, LEAVING))
    }
}

fn health(engine: &Engine) -> Response {
    match engine.phase() {
        Phase::Ready => Response::new(200, "{\"ready\":true}".into()),
        _ => Response::new(503, "{\"ready\":false}".into()),
    }
}

fn event(engine: &Engine, number: u64) -> Option<String> {
    let status = engine.status(number)?;
    let state = match status.stage {
        Stage::Queued => "queued",
        Stage::Delivered => "delivered",
        Stage::Dead => "dead",
    };
    Some(format!(
        "{{\"id\":\"{}\",\"destination\":\"{}\",\"state\":\"{state}\",\"refusals\":{},\"date\":{}}}",
        engine.id(number),
        status.destination,
        status.refusals,
        status.date
    ))
}

fn destinations(engine: &Engine) -> Response {
    let lanes: Vec<_> = engine
        .lanes()
        .map(|lane| {
            let circuit = match lane.circuit {
                Circuit::Closed => "closed",
                Circuit::Open => "open",
                Circuit::Probing => "probing",
            };
            let next = lane.next_call.map_or("null".into(), |delay| delay.to_string());
            format!(
                "{{\"name\":\"{}\",\"circuit\":\"{circuit}\",\"queued\":{},\"next_call_in_ms\":{next}}}",
                lane.destination, lane.queued
            )
        })
        .collect();
    Response::new(200, format!("[{}]", lanes.join(",")))
}
