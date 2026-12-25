//! Without a live key the service sends a phone nothing about the work. The page
//! locks itself 5 minutes after the person left it. The service sees only
//! requests, so a key lives 30 seconds longer than that after each report that
//! the page is in front. All times are seconds of the wall clock, because
//! `Instant` stops while a Mac sleeps.

use crate::{html, os};

const ALIVE_SECONDS: u64 = 5 * 60 + 30;

struct LiveKey {
    phone: String,
    key: String,
    in_front: u64,
}

#[derive(Default)]
pub(crate) struct LiveKeys(Vec<LiveKey>);

impl LiveKey {
    fn is_live(&self, now: u64) -> bool {
        // A clock that was set back must not give a key more time.
        now.abs_diff(self.in_front) < ALIVE_SECONDS
    }
}

impl LiveKeys {
    fn find(&mut self, phone: &str, key: &str, now: u64) -> Option<&mut LiveKey> {
        self.0.retain(|live| live.is_live(now));
        self.0.iter_mut().find(|live| live.phone == phone && html::constant_time_eq(&live.key, key))
    }

    pub(crate) fn create(&mut self, phone: &str, now: u64) -> String {
        let key = os::token_urlsafe(32);
        self.0.push(LiveKey { phone: phone.to_string(), key: key.clone(), in_front: now });
        key
    }

    pub(crate) fn is_open(&self, phone: &str, key: &str, now: u64) -> bool {
        self.0.iter().any(|live| live.phone == phone && html::constant_time_eq(&live.key, key) && live.is_live(now))
    }

    /// For what a sandboxed file loads: a browser sends no key with it.
    pub(crate) fn is_in_use(&self, phone: &str, now: u64) -> bool {
        self.0.iter().any(|live| live.phone == phone && live.is_live(now))
    }

    /// Only this gives a key more time.
    pub(crate) fn report_in_front(&mut self, phone: &str, key: &str, now: u64) -> bool {
        self.find(phone, key, now).map(|live| live.in_front = now).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: u64 = 1_800_000_000;

    #[test]
    fn a_key_ends_by_the_wall_clock_unless_the_page_reports() {
        let mut keys = LiveKeys::default();
        let key = keys.create("pocket", START);
        assert!(keys.report_in_front("pocket", &key, START + 329));
        assert!(keys.report_in_front("pocket", &key, START + 329 + 329));
        assert!(!keys.report_in_front("pocket", &key, START + 329 + 329 + 330));
        assert!(!keys.report_in_front("pocket", &key, START + 329 + 329), "a clock that was set back does not bring it to life");
    }

    #[test]
    fn reading_gives_a_key_no_more_time() {
        let mut keys = LiveKeys::default();
        let key = keys.create("pocket", START);
        for second in (0..330).step_by(3) {
            assert!(keys.is_open("pocket", &key, START + second) && keys.is_in_use("pocket", START + second));
        }
        assert!(!keys.is_open("pocket", &key, START + 330) && !keys.is_in_use("pocket", START + 330));
        assert!(!keys.is_open("pocket", &key, START - 330), "a clock that was set back ends it too");
    }

    #[test]
    fn a_key_opens_only_the_files_of_its_own_phone() {
        let mut keys = LiveKeys::default();
        let key = keys.create("pocket", START);
        assert!(!keys.is_open("tablet", &key, START) && !keys.is_in_use("tablet", START));
        assert!(!keys.is_open("pocket", "", START) && !keys.is_open("pocket", &key[1..], START));
    }
}
