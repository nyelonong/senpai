//! A phone asks to come in, and it is in only after a click on Allow in the
//! signed-in browser of the computer. The requests live in memory, so a restart
//! refuses all of them.

use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use crate::json::{self, Object, Value};
use crate::passkey::{self, Challenge, Passkey};
use crate::phone::{self, AddPage, Phones};
use crate::phone_lock::Moment;
use crate::phone_page::Caller;
use crate::pystr::PyStr;
use crate::{html, inbox, os};

const CARD_ALIVE: Duration = Duration::from_secs(10 * 60);
/// Chrome runs the timers of a background tab only once a minute.
const PAGE_ALIVE: Duration = Duration::from_secs(75);
const MAX_WAITING: usize = 4;
const MAX_ASKS_OF_DEVICE: usize = 5;
const MAX_ASKS: usize = 20;
const MAX_ASK_BYTES: usize = 8 << 10;
const ASK_PATH: &str = "/phone/ask";

const NOT_OPEN: &str = "Your computer does not wait for a phone. Open Phones there and click Add a phone.";
const NOT_ASKING: &str = "This phone does not ask any more, so nothing was added. Look at the numbers again.";

type Refusal = (u16, &'static str);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Standing {
    Waiting(u8),
    Allowed,
    Refused,
    Ended,
}

struct Ask {
    id: String,
    key: String,
    passkey: Passkey,
    caller: Caller,
    standing: Standing,
}

impl Ask {
    fn number(&self) -> Option<u8> {
        match self.standing {
            Standing::Waiting(number) => Some(number),
            _ => None,
        }
    }
}

struct Card {
    nonce: String,
    opened: Moment,
    page_seen: Moment,
    is_closed: bool,
    used_numbers: Vec<u8>,
    asks: Vec<Ask>,
}

impl Card {
    fn is_open(&self, now: Moment) -> bool {
        !self.is_closed && now.is_within(CARD_ALIVE, self.opened) && now.is_within(PAGE_ALIVE, self.page_seen)
    }

    fn close(&mut self) {
        self.is_closed = true;
        for ask in self.asks.iter_mut().filter(|ask| ask.number().is_some()) {
            ask.standing = Standing::Ended;
        }
    }

    fn waiting(&self) -> impl Iterator<Item = (&Ask, u8)> {
        self.asks.iter().filter_map(|ask| Some((ask, ask.number()?)))
    }

    /// A number is used once for each card, so a request that replaces another
    /// one never shows the number that the person already compared.
    fn new_number(&mut self) -> u8 {
        let is_new = |number: &u8| (10..100).contains(number) && !self.used_numbers.contains(number);
        let number = std::iter::repeat_with(|| os::random_bytes(16)).flatten().map(|byte| byte & 127).find(is_new).expect("fewer requests than numbers");
        self.used_numbers.push(number);
        number
    }

    fn add(&mut self, key: String, passkey: Passkey, caller: Caller) -> Result<(), Refusal> {
        if self.asks.iter().any(|ask| ask.passkey.has_same_key(&passkey)) {
            return Err((409, "This request came in already. Try again."));
        }
        let is_same_device = |ask: &Ask| ask.caller.ip == caller.ip;
        if self.asks.len() >= MAX_ASKS || self.asks.iter().filter(|ask| is_same_device(ask)).count() >= MAX_ASKS_OF_DEVICE {
            return Err((429, "Too many requests came in. On your computer, click Cancel, then Add a phone."));
        }
        if self.waiting().filter(|(ask, _)| !is_same_device(ask)).count() >= MAX_WAITING {
            return Err((429, "Too many phones ask now. Refuse them on your computer, then try again."));
        }
        for ask in self.asks.iter_mut().filter(|ask| is_same_device(ask) && ask.number().is_some()) {
            ask.standing = Standing::Ended;
        }
        let standing = Standing::Waiting(self.new_number());
        self.asks.push(Ask { id: os::token_urlsafe(24), key, passkey, caller, standing });
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct Asks(Mutex<Option<Card>>);

impl Asks {
    fn lock(&self) -> MutexGuard<'_, Option<Card>> {
        self.0.lock().expect("the phones that ask")
    }

    fn open(&self, now: Moment) {
        let mut card = self.lock();
        if !card.as_ref().is_some_and(|card| card.is_open(now)) {
            *card = Some(Card { nonce: os::token_urlsafe(32), opened: now, page_seen: now, is_closed: false, used_numbers: Vec::new(), asks: Vec::new() });
        }
    }

    pub(crate) fn close(&self) {
        if let Some(card) = self.lock().as_mut() {
            card.close();
        }
    }

    pub(crate) fn is_open(&self) -> bool {
        self.nonce(Moment::now()).is_some()
    }

    fn nonce(&self, now: Moment) -> Option<String> {
        self.lock().as_ref().filter(|card| card.is_open(now)).map(|card| card.nonce.clone())
    }

    fn ask(&self, now: Moment, nonce: &str, key: String, passkey: Passkey, caller: Caller) -> Result<(), Refusal> {
        let mut card = self.lock();
        let card = card.as_mut().filter(|card| card.is_open(now) && card.nonce == nonce).ok_or((403, NOT_OPEN))?;
        card.add(key, passkey, caller)
    }

    pub(crate) fn standing(&self, key: Option<&str>, now: Moment) -> Standing {
        let card = self.lock();
        let ask = card.as_ref().zip(key).and_then(|(card, key)| card.asks.iter().find(|ask| html::constant_time_eq(&ask.key, key)));
        match ask.map(|ask| ask.standing) {
            Some(Standing::Waiting(_)) if !card.as_ref().is_some_and(|card| card.is_open(now)) => Standing::Ended,
            standing => standing.unwrap_or(Standing::Ended),
        }
    }

    fn stop(&self, key: &str) {
        let mut card = self.lock();
        let asks = card.iter_mut().flat_map(|card| &mut card.asks);
        for ask in asks.filter(|ask| ask.number().is_some() && html::constant_time_eq(&ask.key, key)) {
            ask.standing = Standing::Ended;
        }
    }

    /// Holds the requests until `add` wrote the phone, so a second click finds
    /// none, and a request that failed to come in still waits.
    fn allow(&self, now: Moment, id: &str, add: impl FnOnce(&str, &Passkey) -> Result<(), (u16, String)>) -> Result<(), (u16, String)> {
        let mut card = self.lock();
        let found = card.as_mut().filter(|card| card.is_open(now)).and_then(|card| {
            let at = card.asks.iter().position(|ask| ask.number().is_some() && html::constant_time_eq(&ask.id, id))?;
            Some((card, at))
        });
        let (card, at) = found.ok_or((409, NOT_ASKING.to_string()))?;
        add(&card.asks[at].key, &card.asks[at].passkey)?;
        card.asks[at].standing = Standing::Allowed;
        for ask in card.asks.iter_mut().filter(|ask| ask.number().is_some()) {
            ask.standing = Standing::Refused;
        }
        card.close();
        Ok(())
    }

    fn refuse(&self, id: &str) -> Result<(), Refusal> {
        let mut card = self.lock();
        let mut asks = card.iter_mut().flat_map(|card| &mut card.asks);
        let ask = asks.find(|ask| ask.number().is_some() && html::constant_time_eq(&ask.id, id)).ok_or((409, NOT_ASKING))?;
        ask.standing = Standing::Refused;
        Ok(())
    }

    /// The page that shows the card asks for it, and the card ends without that.
    pub(crate) fn value(&self, now: Moment, about: impl Fn(&Caller) -> Object) -> Option<Object> {
        let mut card = self.lock();
        let card = card.as_mut().filter(|card| card.is_open(now))?;
        card.page_seen = now;
        let asks = card.waiting().map(|(ask, number)| Value::Object(about(&ask.caller).with("id", ask.id.as_str()).with("number", Value::Int(number.into()))));
        Some(Object::new().with("asks", asks.collect::<Vec<_>>()))
    }
}

fn sent(body: &[u8]) -> Option<Value> {
    json::loads_str(std::str::from_utf8(body).ok()?).ok()
}

fn text(object: &Value, name: &str) -> Option<String> {
    object.get(name).and_then(Value::as_pystr).map(PyStr::display)
}

fn answer(request: tiny_http::Request, done: Result<(), (u16, String)>) {
    match done {
        Ok(()) => html::respond(request, 204, Vec::new(), ""),
        Err((status, message)) => html::fail(request, status, &message),
    }
}

/// The nonce stays one for the whole card: a page of another site cannot read
/// it, and a list of nonces would be a thing that a phone can fill.
pub(crate) fn serve_start(asks: &Asks, request: tiny_http::Request) {
    match asks.nonce(Moment::now()) {
        Some(nonce) => html::respond_json(request, Object::new().with("nonce", nonce)),
        None => html::fail(request, 403, NOT_OPEN),
    }
}

/// A phone that opens the page again while it asks sees its number again.
pub(crate) fn serve_page(asks: &Asks, request: tiny_http::Request) {
    let page = match asks.standing(phone::key_of(&request).as_deref(), Moment::now()) {
        Standing::Waiting(number) => AddPage::Waiting(number),
        _ if asks.is_open() => AddPage::Open,
        _ => AddPage::Closed,
    };
    phone::serve_add_page(request, page);
}

pub(crate) fn serve_ask(asks: &Asks, mut request: tiny_http::Request) {
    let body = match inbox::read_body(&mut request, MAX_ASK_BYTES) {
        Ok(body) => body,
        Err((status, message)) => return html::fail(request, status, message),
    };
    let Some(phones) = Phones::for_request(&request) else { return html::fail(request, 404, "not found") };
    if phones.signed_in(&request).is_some() {
        return html::fail(request, 409, "This phone is added already. Open senpai.");
    }
    let Some((sent, passkey)) = sent(&body).and_then(|sent| Passkey::parse(&sent).map(|passkey| (sent, passkey))) else {
        return html::fail(request, 400, "senpai cannot use this passkey");
    };
    let now = Moment::now();
    let Some(nonce) = asks.nonce(now).filter(|nonce| passkey::is_new_for(&sent, &Challenge::new(nonce, ASK_PATH, b""), phones.host())) else {
        return html::fail(request, 403, NOT_OPEN);
    };
    let new = phone::new_key();
    match asks.ask(now, &nonce, new.id, passkey, Caller::of(&request)) {
        Ok(()) => html::respond_with_cookie(request, &new.cookie),
        Err((status, message)) => html::fail(request, status, message),
    }
}

pub(crate) fn serve_wait(asks: &Asks, request: tiny_http::Request, phones: &Phones) {
    let answer = Object::new();
    let answer = match asks.standing(phone::key_of(&request).as_deref(), Moment::now()) {
        Standing::Allowed => answer.with("state", "in"),
        _ if phones.signed_in(&request).is_some() => answer.with("state", "in"),
        Standing::Waiting(number) => answer.with("state", "waiting").with("number", Value::Int(number.into())),
        Standing::Refused => answer.with("state", "refused"),
        Standing::Ended => answer.with("state", "ended"),
    };
    html::respond_json(request, answer);
}

pub(crate) fn serve_stop(asks: &Asks, request: tiny_http::Request) {
    if let Some(key) = phone::key_of(&request) {
        asks.stop(&key);
    }
    html::respond(request, 204, Vec::new(), "");
}

pub(crate) fn serve_open(asks: &Asks, request: tiny_http::Request, door: Option<u16>) {
    let list = inbox::home().and_then(|home| Phones::read(&home));
    match list {
        Ok(Some(_)) if door.is_some() => {
            asks.open(Moment::now());
            answer(request, Ok(()));
        }
        Ok(_) => html::fail(request, 409, "senpai has no address for a phone yet. Run `senpai phone add` in a terminal."),
        Err(error) => html::fail(request, 500, &error.message()),
    }
}

pub(crate) fn serve_cancel(asks: &Asks, request: tiny_http::Request) {
    asks.close();
    answer(request, Ok(()));
}

pub(crate) fn serve_allow(asks: &Asks, request: tiny_http::Request, body: &[u8]) {
    let Some((id, name)) = sent(body).and_then(|sent| Some((text(&sent, "id")?, text(&sent, "name")?))) else {
        return html::fail(request, 400, "give the id of a phone that asks, and a name");
    };
    answer(request, asks.allow(Moment::now(), &id, |key, passkey| phone::allow(name.trim(), key, passkey)));
}

pub(crate) fn serve_refuse(asks: &Asks, request: tiny_http::Request, body: &[u8]) {
    let Some(id) = sent(body).and_then(|sent| text(&sent, "id")) else { return html::fail(request, 400, "give the id of a phone that asks") };
    answer(request, asks.refuse(&id).map_err(|(status, message)| (status, message.to_string())));
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use p256::ecdsa::SigningKey;

    use super::*;

    fn moments() -> impl Fn(u64, u64) -> Moment {
        let start = Instant::now();
        move |clock, awake| Moment::new(1_800_000_000 + clock, start + Duration::from_secs(awake))
    }

    fn ask(asks: &Asks, now: Moment, seed: u8) -> Result<(), Refusal> {
        let point = SigningKey::from_slice(&[seed; 32]).unwrap().verifying_key().to_encoded_point(false);
        let point: String = point.as_bytes().iter().map(|byte| format!("{byte:02x}")).collect();
        let sent = Object::new().with("id", format!("{seed:02x}")).with("key", format!("3059301306072a8648ce3d020106082a8648ce3d030107034200{point}"));
        let nonce = asks.nonce(now).unwrap_or_default();
        let caller = Caller::at(std::net::Ipv4Addr::new(100, 64, 0, seed).into());
        asks.ask(now, &nonce, format!("key {seed}"), Passkey::parse(&Value::Object(sent)).unwrap(), caller)
    }

    fn id(asks: &Asks, now: Moment) -> String {
        let card = asks.value(now, |_| Object::new()).expect("an open card");
        text(&card.get("asks").unwrap().as_array().unwrap()[0], "id").unwrap()
    }

    fn look(asks: &Asks, now: Moment) -> bool {
        asks.value(now, |_| Object::new()).is_some()
    }

    #[test]
    fn a_card_ends_after_10_minutes_also_while_somebody_looks() {
        let (asks, at) = (Asks::default(), moments());
        assert_eq!(ask(&asks, at(0, 0), 1), Err((403, NOT_OPEN)));
        asks.open(at(0, 0));
        for second in (0..600).step_by(3) {
            assert!(look(&asks, at(second, second)));
        }
        asks.open(at(599, 599));
        assert_eq!(ask(&asks, at(599, 599), 1), Ok(()));
        let id = id(&asks, at(599, 599));
        assert_eq!(ask(&asks, at(600, 600), 2), Err((403, NOT_OPEN)), "a second click on Add a phone gives no more time");
        assert_eq!(asks.standing(Some("key 1"), at(600, 600)), Standing::Ended);
        assert!(asks.allow(at(600, 600), &id, |_, _| panic!("nobody comes in")).is_err() && !look(&asks, at(600, 600)));
    }

    #[test]
    fn a_card_ends_when_its_page_is_gone_or_the_computer_slept() {
        let (asks, at) = (Asks::default(), moments());
        for later in [at(74, 74), at(75, 1), at(1, 75)] {
            asks.close();
            asks.open(at(0, 0));
            assert_eq!(ask(&asks, at(0, 0), 1), Ok(()));
            let is_alive = later.is_within(PAGE_ALIVE, at(0, 0));
            assert_eq!(matches!(asks.standing(Some("key 1"), later), Standing::Waiting(_)), is_alive);
            assert_eq!(ask(&asks, later, 2).is_ok(), is_alive);
        }
    }

    #[test]
    fn a_phone_that_failed_to_come_in_still_waits() {
        let (asks, now) = (Asks::default(), moments()(0, 0));
        asks.open(now);
        ask(&asks, now, 1).unwrap();
        let id = id(&asks, now);
        assert_eq!(asks.allow(now, &id, |_, _| Err((500, "the disk is full".into()))), Err((500, "the disk is full".into())));
        assert!(matches!(asks.standing(Some("key 1"), now), Standing::Waiting(_)));
        assert_eq!(asks.allow(now, &id, |key, _| if key == "key 1" { Ok(()) } else { panic!("{key}") }), Ok(()));
        assert_eq!(asks.standing(Some("key 1"), now), Standing::Allowed);
        assert!(asks.allow(now, &id, |_, _| panic!("a second click")).is_err());
    }

    #[test]
    fn no_two_requests_of_a_card_have_the_same_number() {
        let (asks, now) = (Asks::default(), moments()(0, 0));
        asks.open(now);
        let mut numbers = Vec::new();
        for seed in 1..=20 {
            assert_eq!(ask(&asks, now, seed), Ok(()));
            let key = format!("key {seed}");
            let Standing::Waiting(number) = asks.standing(Some(&key), now) else { panic!("it waits") };
            assert!((10..100).contains(&number) && !numbers.contains(&number), "{number}");
            numbers.push(number);
            asks.stop(&key);
        }
        assert_eq!(ask(&asks, now, 21).unwrap_err().0, 429);
    }
}
