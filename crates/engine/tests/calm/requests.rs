//! Answers to producers and operators.

use engine::record::event_size;
use engine::{Config, Input, Outcome, Reply};

use crate::machine::{Machine, SEGMENT, config};

fn submit(machine: &mut Machine, key: &[u8], body: &[u8]) -> Reply {
    machine.feed(Input::Submit { client: 0, destination: "shop".into(), key: key.into(), body: body.into() });
    *machine.replies.last().unwrap()
}

#[test]
fn keys_and_bodies_have_a_size() {
    let config = Config { body_bytes: 10, ..config() };
    let mut machine = Machine::new(1, config);
    let accepted = |number| Reply::Accepted { number, again: false };
    assert_eq!(submit(&mut machine, b"", b"body"), Reply::Invalid);
    assert_eq!(submit(&mut machine, &[b'k'; 256], b"body"), Reply::Invalid);
    assert_eq!(submit(&mut machine, b"k", &[b'b'; 11]), Reply::Invalid);
    assert_eq!(submit(&mut machine, &[b'k'; 255], b"body"), accepted(1));
    assert_eq!(submit(&mut machine, b"k", &[b'b'; 10]), accepted(2));
    assert_eq!(submit(&mut machine, b"no body", b""), accepted(3));
}

#[test]
fn a_status_says_who_is_at_fault() {
    let retry_after = Some(9);
    for (statuses, outcome) in [
        (vec![200, 202, 299], Outcome::Delivered),
        (vec![429, 502, 503, 504], Outcome::Unavailable { retry_after }),
        (vec![199, 300, 400, 410, 428, 430, 500, 501, 505], Outcome::Refused { retry_after }),
    ] {
        for status in statuses {
            assert_eq!(Outcome::from_status(status, retry_after), outcome, "{status}");
        }
    }
}

#[test]
fn a_key_belongs_to_one_body() {
    let mut machine = Machine::new(1, config());
    submit(&mut machine, b"k", b"one");
    for _ in 0..2 {
        assert_eq!(submit(&mut machine, b"k", b"two"), Reply::KeyReused);
        assert_eq!(submit(&mut machine, b"k", b"one"), Reply::Accepted { number: 1, again: true });
        machine.restart(config());
    }
    assert_eq!(machine.engine.event_count(), 1);
}

#[test]
fn an_event_may_fill_the_log_to_the_last_byte() {
    let mut machine = Machine::new(1, config());
    let limit = (machine.log() + event_size("shop".len(), 1, 4)) as u64;
    machine.restart(Config { log_bytes: limit, ..config() });
    assert_eq!(submit(&mut machine, b"k", b"body"), Reply::Full, "a restart takes a few bytes");

    let mut machine = Machine::new(1, Config { log_bytes: limit, ..config() });
    assert_eq!(submit(&mut machine, b"k", b"body!"), Reply::Full);
    assert_eq!(submit(&mut machine, b"k", b"body"), Reply::Accepted { number: 1, again: false });
}

#[test]
fn a_full_log_refuses_events_even_after_a_restart() {
    let limit = 3 * SEGMENT as usize;
    let config = || Config { log_bytes: limit as u64, ..config() };
    let mut machine = Machine::new(1, config());
    // Nothing is delivered, so nothing can be given back.
    (0..100).for_each(|rank| machine.submit("shop", rank));
    let accepted = machine.replies.iter().filter(|reply| matches!(reply, Reply::Accepted { .. })).count();
    assert!(machine.replies[accepted..].iter().all(|&reply| reply == Reply::Full));
    let event = event_size("shop".len(), 2, 200);
    assert!((limit - event..=limit).contains(&machine.log()), "{} bytes", machine.log());

    machine.restart(config());
    machine.submit("shop", 100);
    assert_eq!(machine.replies.last(), Some(&Reply::Full));
    machine.submit("shop", 0);
    assert_eq!(machine.replies.last(), Some(&Reply::Accepted { number: 1, again: true }));
}

#[test]
fn dead_letters_leave_memory_and_can_be_sent_again() {
    let mut machine = Machine::new(1, Config { refusals: 1, ..config() });
    for rank in 1..=20 {
        machine.submit("shop", rank);
        machine.answer(Outcome::Refused { retry_after: None });
    }
    machine.submit("shop", 21);
    assert!(machine.engine.dead_letters().eq(1..=20));
    assert_eq!(machine.engine.event_count(), 21);
    assert_eq!(machine.bodies_read_back, 0, "four bodies fit in memory, and one is enough");

    machine.feed(Input::Replay { client: 0, number: 7 });
    assert_eq!(machine.replies.last(), Some(&Reply::Replayed));
    machine.feed(Input::Replay { client: 0, number: 7 });
    assert_eq!(machine.replies.last(), Some(&Reply::NotDead));
    // It comes after what was waiting.
    for number in [21, 7] {
        assert_eq!(machine.calls[0].number, number);
        assert_eq!(*machine.calls[0].body, *format!("{number:0200}").as_bytes());
        machine.answer(Outcome::Delivered);
    }
    assert_eq!(machine.engine.dead_letters().count(), 19);
}

#[test]
fn a_destination_may_leave_the_configuration_and_come_back() {
    let mut machine = Machine::new(1, config());
    machine.submit("bank", 0);
    machine.submit("shop", 1);
    let mut alone = config();
    alone.destinations.remove(1);
    machine.restart(alone);
    assert_eq!(machine.engine.lanes().count(), 1);
    machine.submit("bank", 2);
    assert_eq!(machine.replies.last(), Some(&Reply::UnknownDestination));
    machine.answer(Outcome::Delivered);
    assert!(machine.calls.is_empty(), "nobody knows where the bank is");

    machine.restart(config());
    assert_eq!(machine.calls.len(), 1);
    assert_eq!((machine.calls[0].destination, machine.calls[0].number), (1, 1));
}
