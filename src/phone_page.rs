//! What the page tells about the phones is only for the eye. A program on this
//! computer can write any of it, so no access may depend on it.

use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::os::unix::process::CommandExt;
use std::process::Command;
use std::sync::{mpsc, Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use crate::error::Result;
use crate::json::{self, Object, Value};
use crate::phone::{self, other, Phone, Phones};
use crate::phone_ask::Asks;
use crate::phone_lock::Moment;
use crate::phone_setup::Setup;
use crate::pystr::PyStr;
use crate::{address, diag, html, inbox, os};

const SEEN_FILE: &str = "phones-seen";
const SEEN_LOCK_FILE: &str = "phones-seen.lock";
const SEEN_LOCK_WAIT: Duration = Duration::from_secs(2);
pub(crate) const TAILSCALE_ENV: &str = "SENPAI_TAILSCALE";
/// The system starts the service without the `PATH` of the person.
const TAILSCALE_FOLDERS: [&str; 3] = ["/usr/local/bin", "/opt/homebrew/bin", "/Applications/Tailscale.app/Contents/MacOS"];
const LOOK_EVERY: Duration = Duration::from_secs(30);
const LOOK_EVERY_FOR_NEW_PHONE: Duration = Duration::from_secs(9);
const LOOK_LIMIT: Duration = Duration::from_secs(5);
const LOOK_WAIT: Duration = Duration::from_millis(300);
const MAX_AGENT_CHARS: usize = 300;

struct Visit {
    phone: String,
    seen: u64,
    is_exact: bool,
    tried_to_save: u64,
    ip: Option<IpAddr>,
    agent: String,
}

pub(crate) struct Caller {
    ip: Option<IpAddr>,
    other_ips: Vec<IpAddr>,
    agent: String,
    login: String,
}

impl Caller {
    /// Tailscale sets `X-Forwarded-For` to the address of the device, and
    /// drops the one that the sender wrote.
    fn of(request: &tiny_http::Request) -> Self {
        let short = |name| address::header(request, name).unwrap_or_default().chars().take(MAX_AGENT_CHARS).collect();
        let ip = address::header(request, "X-Forwarded-For").and_then(|ip| ip.parse().ok());
        Self { ip, other_ips: Vec::new(), agent: short("User-Agent"), login: short(phone::USER_HEADER) }
    }

    pub(crate) fn is_same_device(&self, other: &Self) -> bool {
        let has = |one: &Self, ip: Option<IpAddr>| ip.is_some_and(|ip| one.other_ips.contains(&ip));
        self.ip == other.ip || has(self, other.ip) || has(other, self.ip)
    }

    #[cfg(test)]
    pub(crate) fn at(ip: IpAddr) -> Self {
        Self { ip: Some(ip), other_ips: Vec::new(), agent: String::new(), login: String::new() }
    }
}

struct Device {
    ips: Vec<IpAddr>,
    name: String,
    system: String,
    login: Option<String>,
    is_online: bool,
}

enum Network {
    Unknown,
    Problem(&'static str),
    Known { own_login: Option<String>, devices: Vec<Device> },
}

struct Look {
    asked: Option<Instant>,
    network: Network,
}

pub(crate) struct Visits {
    visits: Mutex<Vec<Visit>>,
    look: Mutex<Look>,
}

fn text(object: &Value, name: &str) -> Option<String> {
    object.get(name).and_then(Value::as_pystr).map(PyStr::display)
}

fn load(home: &Path) -> Vec<Visit> {
    let saved = std::fs::read_to_string(home.join(SEEN_FILE)).ok().and_then(|raw| json::loads_str(&raw).ok());
    let visit = |saved: &Value| {
        let seen = saved.get("seen")?.as_int()?.try_into().ok()?;
        let ip = text(saved, "ip").and_then(|ip| ip.parse().ok());
        Some(Visit { phone: text(saved, "key")?, seen, is_exact: false, tried_to_save: seen, ip, agent: text(saved, "agent")? })
    };
    saved.as_ref().and_then(|saved| saved.get("phones")?.as_array()).map(|all| all.iter().filter_map(visit).collect()).unwrap_or_default()
}

/// The service and `senpai phone remove` both write the file. Each reads the
/// list of phones under this lock, so no write brings a removed phone back.
fn lock(home: &Path) -> Result<std::fs::File> {
    let lock = os::lock(&home.join(SEEN_LOCK_FILE), SEEN_LOCK_WAIT).map_err(|e| other(format!("unable to lock {SEEN_FILE}: {e}")))?;
    lock.ok_or_else(|| other(format!("another senpai writes {SEEN_FILE}")))
}

fn save(home: &Path, visits: &mut Vec<Visit>) -> Result<()> {
    let list = Phones::read(home).ok().flatten();
    visits.retain(|visit| list.iter().flat_map(Phones::all).any(|phone| phone.id() == visit.phone));
    let path = home.join(SEEN_FILE);
    if visits.is_empty() {
        let _ = std::fs::remove_file(path);
        return Ok(());
    }
    let saved = visits.iter().map(|visit| {
        let ip = visit.ip.map(|ip| ip.to_string());
        Value::Object(Object::new().with("key", visit.phone.as_str()).with("seen", Value::Int(visit.seen.into())).with("ip", ip).with("agent", visit.agent.as_str()))
    });
    phone::write_private(&path, Object::new().with("phones", saved.collect::<Vec<_>>()))
}

pub(crate) fn forget_removed(home: &Path) {
    if let Err(error) = lock(home).and_then(|_lock| save(home, &mut load(home))) {
        diag::write(&format!("senpai phone: {}\n", error.message()));
    }
}

pub(crate) fn summary() -> Object {
    match inbox::home().and_then(|home| Phones::read(&home)) {
        Ok(list) => Object::new().with("added", list.iter().flat_map(Phones::all).map(|phone| phone.added().into()).collect::<Vec<Value>>()),
        Err(_) => Object::new().with("damaged", true),
    }
}

pub(crate) fn serve_remove(request: tiny_http::Request, body: &[u8]) {
    let sent = std::str::from_utf8(body).ok().and_then(|sent| json::loads_str(sent).ok());
    let Some(name) = sent.as_ref().and_then(|sent| text(sent, "name")) else { return html::fail(request, 400, "give the name of a phone") };
    match phone::remove(&name) {
        Ok(()) => html::respond(request, 204, Vec::new(), ""),
        Err(error) => html::fail(request, 500, &error.message()),
    }
}

impl Visits {
    pub(crate) fn load(home: &Path) -> Arc<Self> {
        Arc::new(Self { visits: Mutex::new(load(home)), look: Mutex::new(Look { asked: None, network: Network::Unknown }) })
    }

    fn look(&self) -> MutexGuard<'_, Look> {
        self.look.lock().expect("the look at Tailscale")
    }

    /// A device has an address of each kind, IPv4 and IPv6.
    pub(crate) fn caller_of(&self, request: &tiny_http::Request) -> Caller {
        let caller = Caller::of(request);
        let other_ips = self.look().network.device(caller.ip).map(|device| device.ips.clone()).unwrap_or_default();
        Caller { other_ips, ..caller }
    }

    pub(crate) fn note(&self, request: &tiny_http::Request, phone: &Phone) {
        let now = os::unix_seconds();
        let Caller { ip, agent, .. } = Caller::of(request);
        let mut visits = self.visits.lock().expect("the visits");
        let before = visits.iter().position(|visit| visit.phone == phone.id()).map(|at| visits.swap_remove(at));
        let tried_to_save = before.map_or(0, |visit| visit.tried_to_save);
        let is_new_day = os::local_day(tried_to_save) != os::local_day(now);
        visits.push(Visit { phone: phone.id().to_string(), seen: now, is_exact: true, tried_to_save: if is_new_day { now } else { tried_to_save }, ip, agent });
        if !is_new_day {
            return;
        }
        if let Err(error) = inbox::home().and_then(|home| lock(&home).and_then(|_lock| save(&home, &mut visits))) {
            diag::write(&format!("senpai serve: {}\n", error.message()));
        }
    }

    /// Tailscale can hang, so no lock is held while it runs, and nobody waits
    /// longer than `LOOK_WAIT` for it.
    fn look_at_network(self: &Arc<Self>, every: Duration) {
        {
            let mut look = self.look();
            if look.asked.is_some_and(|asked| asked.elapsed() < every) {
                return;
            }
            look.asked = Some(Instant::now());
        }
        let (done, is_done) = mpsc::channel();
        let visits = Arc::clone(self);
        thread::spawn(move || {
            let network = ask_tailscale();
            visits.look().network = network;
            let _ = done.send(());
        });
        let _ = is_done.recv_timeout(LOOK_WAIT);
    }

    pub(crate) fn serve_list(self: &Arc<Self>, request: tiny_http::Request, here: Option<&str>) {
        match inbox::home().and_then(|home| Phones::read(&home)) {
            Ok(list) => html::respond_json(request, self.list_value(list.as_ref(), here, false)),
            Err(error) => html::fail(request, 500, &error.message()),
        }
    }

    pub(crate) fn serve_list_with_card(self: &Arc<Self>, request: tiny_http::Request, asks: &Asks, setup: &Setup) {
        match inbox::home().and_then(|home| Phones::read(&home)) {
            Ok(list) => {
                let answer = self.list_value(list.as_ref(), None, asks.is_open());
                let look = self.look();
                let card = asks.value(Moment::now(), |caller| caller.value(&look.network));
                let card = card.map(|card| Value::Object(card.with("online", look.network.phones_online())));
                let address = list.map(|list| format!("{}/", list.host().origin()));
                html::respond_json(request, answer.with("address", address).with("card", card).with("setup", setup.value()));
            }
            Err(error) => html::fail(request, 500, &error.message()),
        }
    }

    fn list_value(self: &Arc<Self>, list: Option<&Phones>, here: Option<&str>, waits_for_phone: bool) -> Object {
        let phones = list.map(Phones::all).unwrap_or_default();
        let has_address = {
            let visits = self.visits.lock().expect("the visits");
            visits.iter().any(|visit| visit.ip.is_some() && phones.iter().any(|phone| phone.id() == visit.phone))
        };
        if has_address || waits_for_phone {
            let is_nobody_there = waits_for_phone && self.look().network.phones_online().is_none_or(|phones| phones.is_empty());
            self.look_at_network(if is_nobody_there { LOOK_EVERY_FOR_NEW_PHONE } else { LOOK_EVERY });
        }
        let look = self.look();
        let visits = self.visits.lock().expect("the visits");
        let rows = phones.iter().map(|phone| {
            let visit = visits.iter().find(|visit| visit.phone == phone.id());
            let row = Object::new().with("name", phone.name()).with("added", phone.added()).with("acts", phone.passkey().is_some()).with("here", here == Some(phone.id()));
            Value::Object(row.with("used", visit.map(Visit::used_value)).with("device", visit.map(|visit| visit.device_value(&look.network))))
        });
        let problem = match look.network {
            Network::Problem(problem) if has_address => Some(problem.to_string()),
            _ => None,
        };
        let is_looking = has_address && matches!(look.network, Network::Unknown);
        Object::new().with("set_up", list.is_some()).with("phones", rows.collect::<Vec<_>>()).with("problem", problem).with("looking", is_looking)
    }
}

impl Visit {
    fn used_value(&self) -> Value {
        Value::Object(match self.is_exact {
            true => Object::new().with("minutes", Value::Int((os::unix_seconds().saturating_sub(self.seen) / 60).into())),
            false => Object::new().with("day", Value::Int(self.seen.into())),
        })
    }

    fn device_value(&self, network: &Network) -> Value {
        let account = network.device(self.ip).and_then(|device| device.login.as_ref()).filter(|login| network.is_own(login) == Some(false));
        Value::Object(device_object(self.ip, &self.agent, network).with("account", account.cloned()))
    }
}

fn device_object(ip: Option<IpAddr>, agent: &str, network: &Network) -> Object {
    let device = network.device(ip);
    Object::new()
        .with("kind", kind(agent, device.map(|device| device.system.as_str())))
        .with("model", device.and_then(|device| model(&device.name, &device.system)))
        .with("name", device.map(|device| device.name.clone()))
        .with("browser", browser(agent))
}

impl Caller {
    fn value(&self, network: &Network) -> Object {
        let is_own = network.is_own(&self.login).map(Value::Bool);
        Object::new().with("device", Value::Object(device_object(self.ip, &self.agent, network))).with("login", self.login.as_str()).with("own", is_own)
    }
}

impl Network {
    fn device(&self, ip: Option<IpAddr>) -> Option<&Device> {
        match self {
            Network::Known { devices, .. } => devices.iter().find(|device| ip.is_some_and(|ip| device.ips.contains(&ip))),
            _ => None,
        }
    }

    fn is_own(&self, login: &str) -> Option<bool> {
        match self {
            Network::Known { own_login: Some(own), .. } => Some(own == login),
            _ => None,
        }
    }

    fn phones_online(&self) -> Option<Vec<Value>> {
        let Network::Known { devices, .. } = self else { return None };
        Some(devices.iter().filter(|device| device.is_online && matches!(device.system.as_str(), "iOS" | "android")).map(|device| device.name.as_str().into()).collect())
    }
}

fn tailscale_program() -> Option<PathBuf> {
    match std::env::var(TAILSCALE_ENV) {
        Ok(path) if !path.trim().is_empty() => Some(PathBuf::from(path.trim())).filter(|path| os::is_program(path)),
        _ => os::programs("tailscale").chain(TAILSCALE_FOLDERS.iter().map(|folder| Path::new(folder).join("tailscale"))).find(|path| os::is_program(path)),
    }
}

pub(crate) fn give_tailscale(command: &mut Command) -> bool {
    let Some(program) = tailscale_program() else { return false };
    let own = program.parent().map(Path::to_path_buf);
    let before = std::env::var_os("PATH").unwrap_or_default();
    let Ok(path) = std::env::join_paths(own.into_iter().chain(std::env::split_paths(&before))) else { return false };
    command.env("PATH", path).env(AS_COMMAND_ENV, "1");
    true
}

/// The program inside the Tailscale app can open the app instead of an answer,
/// unless this is set.
const AS_COMMAND_ENV: &str = "TAILSCALE_BE_CLI";

fn ask_tailscale() -> Network {
    let Some(program) = tailscale_program() else { return Network::Problem("senpai did not find Tailscale, so the names of the devices are missing.") };
    let answer = inbox::run_helper(Command::new(program).args(["status", "--json"]).env(AS_COMMAND_ENV, "1").process_group(0), "tailscale", LOOK_LIMIT);
    let status = answer.ok().filter(|(is_good, _)| *is_good).and_then(|(_, printed)| json::loads_str(std::str::from_utf8(&printed).ok()?).ok());
    match status {
        Some(status) if status.get("BackendState").is_some_and(|state| state.is_str("Running")) => known_network(&status),
        Some(_) => Network::Problem("Tailscale is off on this computer, so the names of the devices are missing."),
        None => Network::Problem("Tailscale does not answer, so the names of the devices are missing."),
    }
}

fn known_network(status: &Value) -> Network {
    let login = |device: &Value| {
        let user = device.get("UserID")?.as_int()?;
        text(status.get("User")?.get(&user.to_string())?, "LoginName")
    };
    let device = |device: &Value| {
        let ips = device.get("TailscaleIPs")?.as_array()?.iter().filter_map(|ip| ip.as_pystr()?.display().parse().ok()).collect();
        let name = text(device, "DNSName")?.split('.').next()?.to_string();
        Some(Device { ips, name, system: text(device, "OS")?, login: login(device), is_online: matches!(device.get("Online"), Some(Value::Bool(true))) })
    };
    let peers = status.get("Peer").and_then(Value::as_object);
    Network::Known { own_login: status.get("Self").and_then(login), devices: peers.into_iter().flat_map(Object::iter).filter_map(|(_, peer)| device(peer)).collect() }
}

/// An iPad says that it is a Mac, and Tailscale calls both of Apple's `iOS`.
/// A device can report any text as its system, so only known ones are shown.
fn kind(agent: &str, system: Option<&str>) -> Option<&'static str> {
    let said = ["iPhone", "iPad", "Android"].into_iter().find(|name| agent.contains(name));
    said.or(match system {
        Some("iOS") => Some("iPhone or iPad"),
        Some("android") => Some("Android"),
        Some("macOS") => Some("Mac"),
        Some("windows") => Some("Windows"),
        Some("linux") => Some("Linux"),
        _ => None,
    })
}

fn browser(agent: &str) -> Option<String> {
    const MARKS: [(&str, &str); 8] = [
        ("SamsungBrowser/", "Samsung Internet"),
        ("EdgA/", "Edge"),
        ("EdgiOS/", "Edge"),
        ("CriOS/", "Chrome"),
        ("FxiOS/", "Firefox"),
        ("Firefox/", "Firefox"),
        ("Chrome/", "Chrome"),
        ("Version/", "Safari"),
    ];
    let (name, after) = MARKS.iter().find_map(|(mark, name)| Some((name, agent.split_once(mark)?.1)))?;
    let version: String = after.chars().take_while(char::is_ascii_digit).collect();
    Some(format!("{name} {version}"))
}

const FAMILIES: [(&str, &str, &str); 4] = [("iphone-", "iPhone", "iOS"), ("ipad-", "iPad", "iOS"), ("pixel-", "Pixel", "android"), ("galaxy-", "Galaxy", "android")];
const MODEL_WORDS: [(&str, &str); 14] = [
    ("pro", "Pro"),
    ("max", "Max"),
    ("plus", "Plus"),
    ("mini", "mini"),
    ("air", "Air"),
    ("ultra", "Ultra"),
    ("se", "SE"),
    ("fe", "FE"),
    ("x", "X"),
    ("xr", "XR"),
    ("xs", "XS"),
    ("z", "Z"),
    ("fold", "Fold"),
    ("flip", "Flip"),
];

/// Tailscale tells no model, but a phone that nobody renamed has it in its
/// name there. A second `iphone` gets the name `iphone-1`, so one digit is no
/// model, except of a Pixel.
fn model(name: &str, system: &str) -> Option<String> {
    let (rest, family) = FAMILIES.iter().find_map(|(start, family, of)| Some((name.strip_prefix(start).filter(|_| *of == system)?, *family)))?;
    let word = |part: &str| MODEL_WORDS.iter().find(|(plain, _)| *plain == part).map(|(_, shown)| shown.to_string());
    let mut parts = rest.split('-');
    let first = parts.next()?;
    let is_number = first.len() <= 3 && first.contains(|c: char| c.is_ascii_digit()) && (first.len() > 1 || family == "Pixel");
    let first = word(first).or_else(|| is_number.then(|| if first.starts_with(|c: char| c.is_ascii_digit()) { first.to_string() } else { first.to_ascii_uppercase() }))?;
    let shown: Vec<String> = [family.to_string(), first].into_iter().chain(parts.map_while(word)).collect();
    Some(shown.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_comes_only_from_a_name_that_holds_one() {
        for (name, system, shown) in [
            ("iphone-15-plus", "iOS", Some("iPhone 15 Plus")),
            ("iphone-15-plus-1", "iOS", Some("iPhone 15 Plus")),
            ("iphone-16e", "iOS", Some("iPhone 16e")),
            ("iphone-se", "iOS", Some("iPhone SE")),
            ("iphone-15-of-ada", "iOS", Some("iPhone 15")),
            ("ipad-air", "iOS", Some("iPad Air")),
            ("pixel-8-pro", "android", Some("Pixel 8 Pro")),
            ("galaxy-s24-ultra", "android", Some("Galaxy S24 Ultra")),
            ("galaxy-z-fold", "android", Some("Galaxy Z Fold")),
            ("iphone", "iOS", None),
            ("iphone-1", "iOS", None),
            ("iphone-of-ada", "iOS", None),
            ("adas-iphone-15", "iOS", None),
            ("iphone-15", "linux", None),
            ("localhost", "iOS", None),
            ("", "iOS", None),
        ] {
            assert_eq!(model(name, system).as_deref(), shown, "{name}");
        }
    }

    #[test]
    fn a_kind_and_a_browser_come_from_what_the_browser_says() {
        let from_home_screen = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_7 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148";
        let ipad = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15";
        let android = "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36";
        for (agent, system, shown_kind, shown_browser) in [
            (from_home_screen, Some("iOS"), Some("iPhone"), None),
            (from_home_screen, None, Some("iPhone"), None),
            (ipad, Some("iOS"), Some("iPhone or iPad"), Some("Safari 26")),
            (ipad, None, None, Some("Safari 26")),
            (android, None, Some("Android"), Some("Chrome 131")),
            ("", Some("windows"), Some("Windows"), None),
            ("", Some("iPhone 15 Pro · your Tailscale account"), None, None),
            ("", None, None, None),
        ] {
            assert_eq!((kind(agent, system), browser(agent).as_deref()), (shown_kind, shown_browser), "{agent}");
        }
    }
}
