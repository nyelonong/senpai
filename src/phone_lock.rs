//! Without a live key the service sends a phone nothing about the work. The page
//! locks itself 5 minutes after the person left it. The service sees only
//! requests, so a key lives 30 seconds longer than that after each report that
//! the page is in front.

use std::time::{Duration, Instant};

use crate::{html, os};

const KEY_ALIVE: Duration = Duration::from_secs(5 * 60 + 30);

/// `Instant` stops while a Mac sleeps, and a person can set the clock back, so
/// something is alive only while both say so.
#[derive(Clone, Copy)]
pub(crate) struct Moment {
    clock: u64,
    awake: Instant,
}

impl Moment {
    pub(crate) fn now() -> Self {
        Self { clock: os::unix_seconds(), awake: Instant::now() }
    }

    #[cfg(test)]
    pub(crate) fn new(clock: u64, awake: Instant) -> Self {
        Self { clock, awake }
    }

    pub(crate) fn is_within(self, alive: Duration, start: Self) -> bool {
        self.clock.abs_diff(start.clock) < alive.as_secs() && self.awake.duration_since(start.awake) < alive
    }
}

struct LiveKey {
    phone: String,
    key: String,
    in_front: Moment,
}

#[derive(Default)]
pub(crate) struct LiveKeys(Vec<LiveKey>);

impl LiveKeys {
    pub(crate) fn create(&mut self, phone: &str, now: Moment) -> String {
        self.0.retain(|live| now.is_within(KEY_ALIVE, live.in_front));
        let key = os::token_urlsafe(32);
        self.0.push(LiveKey { phone: phone.to_string(), key: key.clone(), in_front: now });
        key
    }

    pub(crate) fn is_open(&self, phone: &str, key: &str, now: Moment) -> bool {
        self.live_of(phone, now).any(|live| html::constant_time_eq(&live.key, key))
    }

    /// For what a sandboxed file loads: a browser sends no key with it.
    pub(crate) fn is_in_use(&self, phone: &str, now: Moment) -> bool {
        self.live_of(phone, now).next().is_some()
    }

    fn live_of<'a>(&'a self, phone: &'a str, now: Moment) -> impl Iterator<Item = &'a LiveKey> {
        self.0.iter().filter(move |live| live.phone == phone && now.is_within(KEY_ALIVE, live.in_front))
    }

    pub(crate) fn report_in_front(&mut self, phone: &str, key: &str, now: Moment) -> bool {
        self.0.retain(|live| now.is_within(KEY_ALIVE, live.in_front));
        let reported = self.0.iter_mut().find(|live| live.phone == phone && html::constant_time_eq(&live.key, key));
        reported.map(|live| live.in_front = now).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moments() -> impl Fn(u64, u64) -> Moment {
        let start = Instant::now();
        move |clock, awake| Moment::new(1_800_000_000 + clock, start + Duration::from_secs(awake))
    }

    #[test]
    fn a_key_ends_unless_the_page_reports() {
        let (mut keys, at) = (LiveKeys::default(), moments());
        let key = keys.create("pocket", at(0, 0));
        assert!(keys.report_in_front("pocket", &key, at(329, 329)));
        assert!(keys.report_in_front("pocket", &key, at(658, 658)));
        assert!(!keys.report_in_front("pocket", &key, at(988, 988)));
        assert!(!keys.report_in_front("pocket", &key, at(658, 988)), "nothing brings it back");
    }

    #[test]
    fn a_key_ends_while_the_computer_sleeps_or_its_clock_is_set_back() {
        let (mut keys, at) = (LiveKeys::default(), moments());
        let key = keys.create("pocket", at(1000, 0));
        assert!(keys.is_open("pocket", &key, at(1329, 1)) && !keys.is_open("pocket", &key, at(1330, 1)), "it slept");
        assert!(!keys.is_open("pocket", &key, at(1029, 330)) && !keys.is_in_use("pocket", at(1029, 330)), "a clock that was set back");
    }

    #[test]
    fn reading_gives_a_key_no_more_time() {
        let (mut keys, at) = (LiveKeys::default(), moments());
        let key = keys.create("pocket", at(0, 0));
        for second in (0..330).step_by(3) {
            assert!(keys.is_open("pocket", &key, at(second, second)) && keys.is_in_use("pocket", at(second, second)));
        }
        assert!(!keys.is_open("pocket", &key, at(330, 330)) && !keys.is_in_use("pocket", at(330, 330)));
    }

    #[test]
    fn a_key_opens_only_the_files_of_its_own_phone() {
        let (mut keys, at) = (LiveKeys::default(), moments());
        let key = keys.create("pocket", at(0, 0));
        assert!(!keys.is_open("tablet", &key, at(0, 0)) && !keys.is_in_use("tablet", at(0, 0)));
        assert!(!keys.is_open("pocket", "", at(0, 0)) && !keys.is_open("pocket", &key[1..], at(0, 0)));
    }

    #[test]
    fn a_question_ends_by_both_clocks() {
        let (at, alive) = (moments(), Duration::from_secs(120));
        assert!(at(119, 119).is_within(alive, at(0, 0)));
        assert!(!at(120, 1).is_within(alive, at(0, 0)) && !at(1, 120).is_within(alive, at(0, 0)));
    }
}
