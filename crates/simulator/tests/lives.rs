//! The simulator is an instrument: these tests check the instrument.

use std::sync::Arc;

use engine::{Random, Reply, Sabotage};
use simulator::*;

#[test]
fn a_number_gives_one_life() {
    for seed in 0..300 {
        let (once, again) = (live(seed, None), live(seed, None));
        assert_eq!((once.digest, once.actions.len()), (again.digest, again.actions.len()), "life {seed}");
        // What is written of a life is enough to live it again.
        let text = write_actions(&once.actions);
        let actions = read_actions(&text).unwrap();
        assert_eq!(actions, once.actions, "life {seed}");
        let written = replay(&Arc::new(Setup::draw(seed, None)), &actions);
        assert_eq!(written.digest, once.digest, "life {seed}");
    }
}

#[test]
fn lives_reach_everything_that_matters_and_keep_every_promise() {
    let mut tally = Tally::default();
    for seed in 0..20_000 {
        let life = live(seed, None);
        assert_eq!(life.violation, None, "life {seed}: {}", write_actions(&life.actions));
        tally.add(&life.tally);
    }
    for (name, count) in tally.named() {
        assert!(count >= 100, "{name}: only {count} times");
    }
}

/// Two lives out of a hundred million in which the simulator accused the engine
/// wrongly. A delivered event had been forgotten and sent again while the
/// calendar went back, and the simulator still held it to the date of its
/// former life.
#[test]
fn an_event_sent_again_after_it_was_forgotten_is_not_held_to_its_past() {
    for seed in [5_010_035_111, 5_092_127_449] {
        assert_eq!(live(seed, None).violation, None, "life {seed}");
    }
}

/// Nor may its former life hide what becomes of it.
#[test]
fn an_event_sent_again_after_it_was_forgotten_must_be_delivered_again() {
    let mut setup = Setup::small(1, None);
    setup.config.retention = 0;
    let mut promises = Promises::new(Arc::new(setup));
    let accepted = |number| Reply::Accepted { number, again: false };
    let id = |number| format!("evt_{number}");
    promises.sent(0, 1);
    promises.replied(0, &accepted(1), id, 2).unwrap();
    promises.taken(0, "evt_1", 3).unwrap();
    assert_eq!(promises.close(1), Ok(()));
    promises.replied(0, &accepted(2), id, 4).unwrap();
    // A late copy of the first call says nothing of the new event.
    promises.taken(0, "evt_1", 5).unwrap();
    assert_eq!(promises.close(1).unwrap_err().reason, "undelivered");
    promises.taken(0, "evt_2", 6).unwrap();
    assert_eq!(promises.close(1), Ok(()));
}

/// The rarer faults are left to `lab faults`.
#[test]
fn frequent_faults_are_caught_and_their_lives_shortened() {
    let rare = [Sabotage::EarlyRemoval, Sabotage::ForgottenDead, Sabotage::ForgottenCounter];
    for fault in Sabotage::ALL.into_iter().filter(|fault| !rare.contains(fault)) {
        let (seed, (long, short)) = (0..3000)
            .find_map(|seed| live_and_shrink(seed, Some(fault)).map(|lives| (seed, lives)))
            .unwrap_or_else(|| panic!("{fault:?} was not caught"));
        let kind = |life: &Life| life.violation.map(|violation| (violation.promise, violation.reason));
        assert_eq!(kind(&long), kind(&short), "{fault:?}");
        assert!(short.actions.len() <= long.actions.len(), "{fault:?}");

        let setup = Arc::new(Setup::draw(seed, Some(fault)));
        assert_eq!(replay(&setup, &short.actions).digest, short.digest, "{fault:?}");
        for at in 0..short.actions.len() {
            let mut actions = short.actions.clone();
            actions.remove(at);
            let shorter = replay(&setup, &actions);
            let shorter = kind(&shorter) == kind(&short) && shorter.actions.len() < short.actions.len();
            assert!(!shorter, "{fault:?}: action {at} was useless");
        }
        // The same life does no harm to a sound engine.
        let sound = Arc::new(Setup::draw(seed, None));
        assert_eq!(replay(&sound, &short.actions).violation, None, "{fault:?}");
    }
}

/// Follows small lives without accidents, and at each step pulls the plug in
/// every possible way: any number of orders done unheard, any sectors kept, any
/// names kept, holes filled or not.
#[test]
fn every_power_cut_of_some_small_lives_is_survived() {
    let mut cuts = 0;
    for seed in 0..12 {
        let mut setup = Setup::small(seed, None);
        // Few enough for all combinations to be tried, many enough to tear records.
        setup.events.truncate(4);
        setup.sector = 40;
        setup.weather = Weather { length: 0, submit: 4, disk: 3, arrive: 4, elapse: 1, ..Weather::default() };
        let setup = Arc::new(setup);

        let mut random = Random::new(seed);
        let mut story = Vec::new();
        let mut world = World::new(setup.clone());
        while story.len() < 60 {
            try_every_cut(&setup, &world, &story, &mut cuts);
            let Some(action) = draw(&world, &mut random) else { break };
            assert!(world.apply(action));
            story.push(action);
        }
    }
    // The figure that the page and the README files give.
    let published = include_str!("../../../data/exhaustive.json");
    assert_eq!(published.trim(), format!("{{ \"cuts\": {cuts} }}"));
}

fn try_every_cut(setup: &Arc<Setup>, world: &World, story: &[Action], cuts: &mut u64) {
    for done in 0..=world.disk.queue.len() as u8 {
        let mut disk = world.disk.clone();
        (0..done).for_each(|_| drop(disk.work()));
        let (sectors, names) = (disk.exposed(), disk.namings.len());
        assert!(sectors <= 12 && names <= 4, "{sectors} sectors and {names} names are too many to try");
        for kept in 0..1u64 << sectors {
            for names in 0..1u8 << names {
                for stale in [false, true] {
                    let mut actions = story.to_vec();
                    actions.push(Action::Cut(Fate { done, kept, names, stale }));
                    let life = replay(setup, &actions);
                    assert_eq!(life.violation, None, "{}", write_actions(&life.actions));
                    *cuts += 1;
                }
            }
        }
    }
}

#[test]
fn drawn_fates_include_the_extremes() {
    let mut random = Random::new(1);
    let mut setup = Setup::small(1, None);
    setup.weather = Weather { length: 40, submit: 1, disk: 1, arrive: 1, cut: 1, ..Weather::default() };
    let setup = Arc::new(setup);
    let (mut nothing, mut everything) = (0, 0);
    for _ in 0..200 {
        let mut world = World::new(setup.clone());
        while world.on {
            let action = draw(&world, &mut random).unwrap();
            if let Action::Cut(fate) = action {
                nothing += (fate.kept == 0) as u32;
                everything += (fate.kept == u64::MAX) as u32;
            }
            world.apply(action);
        }
    }
    assert!(nothing > 10 && everything > 10);
}
