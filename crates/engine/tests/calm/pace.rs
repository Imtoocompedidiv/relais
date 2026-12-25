//! The space that the engine takes, and how long it waits.

use engine::{Circuit, Config, Outcome};

use crate::machine::{Machine, SEGMENT, config};

#[test]
fn space_and_memory_are_given_back() {
    let mut machine = Machine::new(1, config());
    let mut longest = 0;
    for rank in 0..5000 {
        machine.submit("shop", rank);
        if rank % 700 == 0 {
            machine.restart(config());
        }
        machine.answer(Outcome::Delivered);
        longest = longest.max(machine.log());
    }
    assert_eq!(machine.replies.len(), 5000);
    // The log starts to shrink when more than half of it is useless, with a
    // margin of two segments, and one segment is being filled meanwhile.
    assert!(longest < 5 * SEGMENT as usize, "{longest} bytes");
    let shortest = *machine.removals.iter().min().unwrap();
    assert!(shortest > 3 * SEGMENT as usize, "{shortest} bytes: too small a log to be worth cleaning");
    assert!(machine.engine.event_count() < 100);
    assert_eq!(machine.bodies_read_back, 0, "four bodies fit in memory, and one is enough");
}

#[test]
fn bodies_that_do_not_fit_in_memory_come_back_from_the_log() {
    let mut machine = Machine::new(1, config());
    (0..12).for_each(|rank| machine.submit("shop", rank));
    for rank in 0..12 {
        assert_eq!(*machine.calls[0].body, *format!("{rank:0200}").as_bytes());
        machine.answer(Outcome::Delivered);
    }
    assert_eq!(machine.bodies_read_back, 7, "the first five stayed in memory");
}

/// Waits before each new call to a destination that fails eight times.
fn waits(seed: u64, first: u64, longest: u64, outcome: Outcome) -> Vec<u64> {
    let config = Config { first_delay: first, longest_delay: longest, refusals: 99, ..config() };
    let mut machine = Machine::new(seed, config);
    machine.submit("shop", 0);
    let mut waits = Vec::new();
    for _ in 0..8 {
        machine.answer(outcome);
        assert!(machine.calls.is_empty());
        let lane = machine.engine.lanes().next().unwrap();
        let silent = matches!(outcome, Outcome::Unavailable { .. });
        assert_eq!(lane.circuit, if silent { Circuit::Open } else { Circuit::Closed });
        let wait = lane.next_call.expect("a call is planned");
        machine.sleep(wait - 1);
        assert!(machine.calls.is_empty(), "called too early");
        machine.sleep(1);
        assert_eq!(machine.calls.len(), 1, "called too late");
        let lane = machine.engine.lanes().next().unwrap();
        assert_eq!(lane.next_call, None, "the call has left");
        waits.push(wait);
    }
    waits
}

#[test]
fn delays_double_up_to_a_limit() {
    for outcome in [Outcome::Refused { retry_after: None }, Outcome::Unavailable { retry_after: None }] {
        for seed in 0..50 {
            let expected = [1000, 2000, 4000, 8000, 9000, 9000, 9000, 9000];
            for (wait, longest) in waits(seed, 1000, 9000, outcome).into_iter().zip(expected) {
                assert!((longest / 2..=longest).contains(&wait), "{wait} ms instead of {longest}");
            }
        }
    }
}

#[test]
fn the_second_half_of_a_delay_is_drawn_at_random() {
    let refused = Outcome::Refused { retry_after: None };
    let mut seen: Vec<_> = (0..50).flat_map(|seed| waits(seed, 4, 4, refused)).collect();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen, [2, 3, 4]);
}

#[test]
fn a_destination_may_ask_for_more_time() {
    let asks = |delay| Outcome::Unavailable { retry_after: Some(delay) };
    assert_eq!(waits(1, 10, 5000, asks(3000))[0], 3000);
    assert_eq!(waits(1, 10, 5000, asks(60_000))[0], 5000, "within reason");
    assert!(waits(1, 1000, 5000, asks(1))[0] >= 500);
}
