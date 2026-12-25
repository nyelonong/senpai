use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::error::{Error, Result};
use crate::json::{self, Object, Value};
use crate::passkey::Passkey;
use crate::pystr::PyStr;
use crate::{address, diag, html, inbox, os, phone_page, phone_setup, process};

const LIST_FILE: &str = "phones";
const LOCK_FILE: &str = "phones.lock";
const LOCK_WAIT: Duration = Duration::from_secs(5);
const SETUP_LOCK_FILE: &str = "phones-setup.lock";
const SETUP_LOCK_WAIT: Duration = Duration::from_secs(60);
const HTTPS_PORT: u16 = 443;
const OTHER_HTTPS_PORT: u16 = 8443;
/// A browser takes a `__Host-` cookie only from a page with HTTPS, and sends it
/// only to that one name, but to each of its ports.
const COOKIE: &str = "__Host-senpai";
const COOKIE_SECONDS: u32 = 400 * 24 * 60 * 60;
pub(crate) const USER_HEADER: &str = "Tailscale-User-Login";
const CODE_LETTERS: &[u8] = b"23456789ABCDEFGHJKMNPQRSTUVWXYZ";
const CODE_LENGTH: usize = 6;
pub(crate) const CODE_MINUTES: u64 = 5;
const TAILSCALE_LIMIT: Duration = Duration::from_secs(15);
const ADD_PAGE: &str = include_str!("../assets/phone.html");
const ICON: &[u8] = include_bytes!("../assets/icon.png");
const MANIFEST: &str = r#"{"name":"senpai","short_name":"senpai","display":"standalone","start_url":"/","icons":[{"src":"/phone/icon.png","sizes":"180x180","type":"image/png"}]}"#;
const PAGE_POLICY: &str = "default-src 'none'; style-src 'unsafe-inline'; connect-src 'self'; img-src 'self'; manifest-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";
pub(crate) const NOT_ADDED: &str = "This phone is not added. On your computer, open Phones and click Add a phone. Then open this page again.";
pub(crate) const NEEDS_FACE_ID: &str = "This phone needs Face ID. On your computer, open Phones, disconnect this phone and add it again.";

const USAGE: &str = "usage: senpai phone add [NAME] [--port PORT] | list | remove NAME | remove --all\n";
const HELP: &str = "
Look at your work and decide from a phone, through your private Tailscale network.
The page can add a phone without a code: click Add a phone under Phones.

  add [NAME]     print a code for one more phone; it works once, for 5 minutes
    --port PORT  the port of the page, 1 to 65535 (default: 443, or the one in use)
  list           the phones, and which of them can decide
  remove NAME    end the access of one phone at once
  remove --all   end the access of every phone and take the setup back

The first `add` needs `senpai address`, and Tailscale on this computer with HTTPS
certificates turned on. It runs `tailscale serve`, so only devices in your own
network reach the page. When another page has port 443, choose another port in the
first `add`; it stays until `remove --all`.

A phone needs Face ID, a fingerprint or its passcode. It asks for it each time
that you open the page and after 5 minutes away, and again for each review that
you decide, question that you answer and program that you stop.
";

pub(crate) fn other(text: impl Into<String>) -> Error {
    Error::Other(text.into())
}

pub(crate) struct Phone {
    name: String,
    key: String,
    added: String,
    passkey: Option<Passkey>,
}

/// A browser writes the port in the origin and in the `Host` header, except
/// 443, and never in the name that a passkey is for.
#[derive(Clone, PartialEq)]
pub(crate) struct Host {
    name: String,
    port: u16,
}

impl Host {
    fn parse(text: &str) -> Option<Self> {
        let (name, port) = match text.split_once(':') {
            Some((name, port)) => (name, port.parse().ok().filter(|port| *port > 0)?),
            None => (text, HTTPS_PORT),
        };
        let host = Self { name: name.to_string(), port };
        (!name.is_empty() && host.to_string() == text).then_some(host)
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn origin(&self) -> String {
        format!("https://{self}")
    }
}

impl std::fmt::Display for Host {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self.port {
            HTTPS_PORT => f.write_str(&self.name),
            port => write!(f, "{}:{port}", self.name),
        }
    }
}

pub(crate) struct Phones {
    host: Host,
    phones: Vec<Phone>,
}

pub(crate) struct NewPhone {
    pub(crate) id: String,
    pub(crate) cookie: String,
}

fn hash(key: &str) -> String {
    Sha256::digest(key.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn key_of(request: &tiny_http::Request) -> Option<String> {
    let cookies = address::header(request, "Cookie")?;
    cookies.split(';').find_map(|pair| pair.trim().strip_prefix(COOKIE)?.strip_prefix('=')).map(hash)
}

fn list_path(home: &Path) -> PathBuf {
    home.join(LIST_FILE)
}

fn read_raw(home: &Path) -> Result<Option<String>> {
    let path = list_path(home);
    match std::fs::read(&path) {
        Ok(raw) => Ok(Some(String::from_utf8_lossy(&raw).into_owned())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(other(format!("unable to read {}: {error}", path.display()))),
    }
}

pub(crate) fn write_private(path: &Path, value: Object) -> Result<()> {
    os::write_atomic(path, format!("{}\n", json::dumps(&Value::Object(value), json::DEFAULT)).as_bytes()).map_err(other)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).map_err(|e| other(format!("unable to protect {}: {e}", path.display())))
}

fn text(object: &Value, name: &str) -> Option<String> {
    object.get(name).and_then(Value::as_pystr).map(PyStr::display)
}

impl Phones {
    fn parse(raw: &str) -> Option<Self> {
        let list = json::loads_str(raw).ok()?;
        let phones = list.get("phones")?.as_array()?.iter().map(|phone| {
            let passkey = match phone.get("passkey") {
                Some(passkey) => Some(Passkey::parse(passkey)?),
                None => None,
            };
            Some(Phone { name: text(phone, "name")?, key: text(phone, "key")?, added: text(phone, "added")?, passkey })
        });
        Some(Self { host: Host::parse(&text(&list, "host")?)?, phones: phones.collect::<Option<_>>()? })
    }

    pub(crate) fn read(home: &Path) -> Result<Option<Self>> {
        let damaged = || other(format!("the list of phones is damaged, or its removal is not complete: {}; run `senpai phone remove --all`, then add your phones again", list_path(home).display()));
        read_raw(home)?.map(|raw| Self::parse(&raw).ok_or_else(damaged)).transpose()
    }

    fn write(&self, home: &Path) -> Result<()> {
        let phones = self.phones.iter().map(|phone| {
            let mut saved = Object::new().with("name", phone.name.as_str()).with("key", phone.key.as_str()).with("added", phone.added.as_str());
            if let Some(passkey) = &phone.passkey {
                saved.insert("passkey", passkey.to_value());
            }
            Value::Object(saved)
        });
        // The port stays a part of `host`: an older senpai would ignore a field
        // of its own, and share the page on port 443.
        let list = Object::new().with("host", self.host.to_string().as_str()).with("phones", phones.collect::<Vec<_>>());
        write_private(&list_path(home), list)
    }

    pub(crate) fn all(&self) -> &[Phone] {
        &self.phones
    }

    /// Tailscale removes a user header that the sender wrote, and adds its own
    /// only for a person in the private network, never for the internet.
    pub(crate) fn for_request(request: &tiny_http::Request) -> Option<Self> {
        let list = Self::read(&inbox::home().ok()?).ok()??;
        let is_here = address::header(request, "Host").is_some_and(|host| host.eq_ignore_ascii_case(&list.host.to_string()));
        let is_person = address::header(request, USER_HEADER).is_some_and(|user| !user.is_empty());
        (is_here && is_person).then_some(list)
    }

    pub(crate) fn signed_in(&self, request: &tiny_http::Request) -> Option<&Phone> {
        let key = key_of(request)?;
        self.phones.iter().find(|phone| html::constant_time_eq(&phone.key, &key))
    }

    pub(crate) fn host(&self) -> &Host {
        &self.host
    }

    pub(crate) fn owner_of_file_token(&self, token: &str, secret: &str) -> Option<&Phone> {
        self.phones.iter().find(|phone| html::constant_time_eq(&phone.file_token(secret), token))
    }
}

impl Phone {
    /// A browser sends no cookie for what a sandboxed file loads, so the
    /// address of the file must hold a secret, and it must end with the phone.
    pub(crate) fn file_token(&self, secret: &str) -> String {
        hash(&format!("{secret} {}", self.key))
    }

    pub(crate) fn id(&self) -> &str {
        &self.key
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn added(&self) -> &str {
        &self.added
    }

    pub(crate) fn passkey(&self) -> Option<&Passkey> {
        self.passkey.as_ref()
    }
}

fn lock(home: &Path) -> Result<std::fs::File> {
    let lock = os::lock(&home.join(LOCK_FILE), LOCK_WAIT).map_err(|e| other(format!("unable to lock the list of phones: {e}")))?;
    lock.ok_or_else(|| other("another senpai changes the list of phones; try again"))
}

pub(crate) fn lock_setup(home: &Path) -> Result<std::fs::File> {
    let lock = os::lock(&home.join(SETUP_LOCK_FILE), SETUP_LOCK_WAIT).map_err(|e| other(format!("unable to lock the setup of the phones: {e}")))?;
    lock.ok_or_else(|| other("another senpai changes the address or the phones; try again"))
}

fn change<T>(home: &Path, edit: impl FnOnce(Option<Phones>) -> Result<T>) -> Result<T> {
    let _lock = lock(home)?;
    edit(Phones::read(home)?)
}

/// A list that cannot be read counts too, so a removal does not pass it over.
pub(crate) fn is_set_up(home: &Path) -> bool {
    !matches!(std::fs::symlink_metadata(list_path(home)), Err(error) if error.kind() == std::io::ErrorKind::NotFound)
}

/// A program that held the port of the door had the requests of the phones,
/// and with them their keys.
pub(crate) fn forget_keys(home: &Path) -> Result<()> {
    if read_raw(home)?.is_none() {
        return Ok(());
    }
    let _lock = lock(home)?;
    match read_raw(home)?.as_deref().and_then(Phones::parse) {
        Some(list) if !list.phones.is_empty() => Phones { phones: Vec::new(), ..list }.write(home)?,
        _ => {}
    }
    phone_page::forget_removed(home);
    Ok(())
}

fn saved_host(home: &Path) -> Option<Host> {
    let list = json::loads_str(&read_raw(home).ok()??).ok()?;
    Host::parse(&text(&list, "host")?)
}

/// Keeps only the address of the page, which the rest of a removal needs. A
/// list without `phones` lets nobody in, and a code that still waits adds nobody.
fn end_access(home: &Path) -> Result<bool> {
    if !is_set_up(home) {
        return Ok(false);
    }
    let _lock = lock(home)?;
    let host = saved_host(home).map(|host| Object::new().with("host", host.to_string().as_str()));
    let list = json::dumps(&Value::Object(host.unwrap_or_default()), json::DEFAULT);
    os::write_atomic(&list_path(home), format!("{list}\n").as_bytes()).map_err(other)?;
    phone_page::forget_removed(home);
    Ok(true)
}

pub(crate) fn new_code() -> String {
    std::iter::repeat_with(|| os::random_bytes(CODE_LENGTH * 2))
        .flatten()
        .filter_map(|byte| CODE_LETTERS.get(usize::from(byte & 31)).copied())
        .take(CODE_LENGTH)
        .map(char::from)
        .collect()
}

pub(crate) fn serve_asset(request: tiny_http::Request, name: &str) {
    match name {
        "manifest.json" => html::respond(request, 200, MANIFEST.into(), "application/manifest+json"),
        "icon.png" => html::respond(request, 200, ICON.to_vec(), "image/png"),
        _ => html::fail(request, 404, "not found"),
    }
}

pub(crate) enum AddPage {
    Closed,
    Open,
    Waiting(u8),
    Again,
    NeedsFaceId,
}

pub(crate) fn serve_add_page(request: tiny_http::Request, kind: AddPage) {
    let nonce = os::token_urlsafe(24);
    let number = if let AddPage::Waiting(number) = kind { number.to_string() } else { String::new() };
    let (view, title) = match kind {
        AddPage::Closed => ("closed", ""),
        AddPage::Open => ("start", ""),
        AddPage::Waiting(_) => ("waiting", ""),
        AddPage::Again => ("again", "Add this phone again"),
        AddPage::NeedsFaceId => ("again", "This phone needs Face ID"),
    };
    let page = html::with_look(ADD_PAGE, "").replace("__SENPAI_ADD_VIEW__", view).replace("__SENPAI_ADD_TITLE__", title).replace("__SENPAI_ADD_NUMBER__", &number).replace("__SENPAI_NONCE__", &nonce);
    html::respond_with_policy(request, 200, page.into_bytes(), "text/html; charset=utf-8", &format!("{PAGE_POLICY}; script-src 'nonce-{nonce}'"));
}

/// The key opens nothing until a phone with its `id` is in the list.
pub(crate) fn new_key() -> NewPhone {
    let key = os::token_urlsafe(32);
    NewPhone { id: hash(&key), cookie: format!("{COOKIE}={key}; Max-Age={COOKIE_SECONDS}; Path=/; Secure; HttpOnly; SameSite=Strict") }
}

fn add_to_list(name: &str, id: &str, passkey: Option<Passkey>) -> Result<()> {
    let home = inbox::home()?;
    change(&home, |list| {
        let mut list = list.ok_or_else(|| other("the phones were removed"))?;
        refuse_used_name(&list, name)?;
        list.phones.push(Phone { name: name.to_string(), key: id.to_string(), added: os::utc_timestamp(), passkey });
        list.write(&home)
    })
}

pub(crate) fn add(name: &str) -> Result<NewPhone> {
    let new = new_key();
    add_to_list(name, &new.id, None)?;
    Ok(new)
}

pub(crate) fn allow(name: &str, id: &str, passkey: &Passkey) -> std::result::Result<(), (u16, String)> {
    if !is_name(name) {
        return Err((400, "Give the phone a name of 1 to 60 letters.".into()));
    }
    let list = inbox::home().and_then(|home| Phones::read(&home)).map_err(|error| (500, error.message()))?;
    if list.is_some_and(|list| list.phones.iter().any(|phone| phone.name == name)) {
        return Err((409, "Another phone has this name.".into()));
    }
    add_to_list(name, id, Some(passkey.clone())).map_err(|error| (500, error.message()))
}

pub(crate) fn add_passkey(id: &str, passkey: Passkey) -> Result<()> {
    let home = inbox::home()?;
    change(&home, |list| {
        let mut list = list.ok_or_else(|| other("the phones were removed"))?;
        let phone = list.phones.iter_mut().find(|phone| phone.key == id && phone.passkey.is_none());
        phone.ok_or_else(|| other("this phone was removed, or it has Face ID already"))?.passkey = Some(passkey);
        list.write(&home)
    })
}

fn refuse_used_name(list: &Phones, name: &str) -> Result<()> {
    if list.phones.iter().any(|phone| phone.name == name) {
        return Err(other(format!("a phone with the name {name} is added already; give this one another name, or remove that one first")));
    }
    Ok(())
}

/// `tailscale` can be a script that starts the real program. Both stay in the
/// group of this process, so what ends senpai ends them too.
fn tailscale(args: &[&str]) -> Result<String> {
    let program = os::programs("tailscale").next().ok_or_else(|| other("Tailscale is not installed on this computer: https://tailscale.com/download"))?;
    let name = format!("tailscale {}", args.join(" "));
    let (ok, output, errors) = inbox::run_within(Command::new(program).args(args).stderr(Stdio::piped()), &name, TAILSCALE_LIMIT, process::end_tree).map_err(other)?;
    if !ok {
        return Err(other(format!("{name} failed: {}", String::from_utf8_lossy(&errors).trim())));
    }
    Ok(String::from_utf8_lossy(&output).into_owned())
}

fn tailscale_json(args: &[&str]) -> Result<Value> {
    json::loads_str(&tailscale(args)?).map_err(|_| other(format!("tailscale {} did not print JSON", args.join(" "))))
}

struct Trouble {
    kind: &'static str,
    error: Error,
}

impl Trouble {
    fn new(kind: &'static str, text: impl Into<String>) -> Self {
        Self { kind, error: other(text) }
    }
}

impl From<Error> for Trouble {
    fn from(error: Error) -> Self {
        Self { kind: "other", error }
    }
}

impl From<Trouble> for Error {
    fn from(trouble: Trouble) -> Self {
        trouble.error
    }
}

type Checked<T> = std::result::Result<T, Trouble>;

fn network_name() -> Checked<String> {
    let status = tailscale_json(&["status", "--json"])?;
    if !status.get("BackendState").is_some_and(|state| state.is_str("Running")) {
        return Err(Trouble::new("off", "Tailscale is off on this computer; run `tailscale up` first"));
    }
    let name = status.get("Self").and_then(|own| text(own, "DNSName")).unwrap_or_default();
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    let certified = status.get("CertDomains").and_then(Value::as_array).is_some_and(|names| names.iter().any(|known| known.is_str(&name)));
    if name.is_empty() || !certified {
        return Err(Trouble::new("certificates", "this Tailscale network has no HTTPS certificates; turn them on at https://login.tailscale.com/admin/dns first"));
    }
    Ok(name)
}

fn proxy(door: u16) -> String {
    format!("http://127.0.0.1:{door}")
}

fn is_shared(door: u16) -> Result<bool> {
    Ok(tailscale(&["serve", "status", "--json"])?.contains(&format!("{}\"", proxy(door))))
}

enum Page {
    Free,
    Door { site: String, is_public: bool },
    Other,
}

fn shared_pages() -> Result<Value> {
    tailscale_json(&["serve", "status", "--json"])
}

fn page_at(shared: &Value, port: u16, door: u16) -> Page {
    let on_port = |pages: &Value| pages.get("TCP")?.get(&port.to_string()).map(|kind| matches!(kind.get("HTTPS"), Some(Value::Bool(true))));
    let running = shared.get("Foreground").and_then(Value::as_object);
    if running.into_iter().flat_map(Object::iter).any(|(_, pages)| on_port(pages).is_some()) {
        return Page::Other;
    }
    match on_port(shared) {
        None => return Page::Free,
        Some(false) => return Page::Other,
        Some(true) => {}
    }
    let sites = shared.get("Web").and_then(Value::as_object);
    let end = format!(":{port}");
    let mut sites = sites.into_iter().flat_map(Object::iter).filter(|(site, _)| site.display().ends_with(&end));
    let (Some((site, page)), None) = (sites.next(), sites.next()) else { return Page::Other };
    let handlers = page.get("Handlers").and_then(Value::as_object);
    let is_door = handlers.is_some_and(|all| all.len() == 1 && all.get("/").and_then(|root| root.get("Proxy")).is_some_and(|to| to.is_str(&proxy(door))));
    if !is_door {
        return Page::Other;
    }
    let site = site.display();
    let is_public = shared.get("AllowFunnel").and_then(|sites| sites.get(&site)).is_some_and(|on| !matches!(on, Value::Bool(false)));
    Page::Door { site, is_public }
}

fn ports(shared: &Value) -> impl Iterator<Item = u16> + '_ {
    let ports = shared.get("TCP").and_then(Value::as_object);
    ports.into_iter().flat_map(Object::iter).filter_map(|(port, _)| port.display().parse().ok())
}

/// Returns what the person must still do, when nothing here can tell whether
/// Tailscale shares the door. Only a door that senpai holds may end a page: a
/// program of the person can use the port after the address.
fn stop_sharing(port: Option<u16>, held: Option<u16>) -> Result<Option<Error>> {
    if os::programs("tailscale").next().is_none() {
        let advice = match port {
            Some(port) => format!("run `tailscale serve --https={port} off`"),
            None => "find the page for phones with `tailscale serve status`, and end it".to_string(),
        };
        return Ok(Some(other(format!("there is no `tailscale` here; if it is still installed, {advice}"))));
    }
    let shared = shared_pages()?;
    let Some(door) = held else { return left_as_it_is(&shared, port) };
    let port = port.or_else(|| ports(&shared).find(|port| matches!(page_at(&shared, *port, door), Page::Door { .. })));
    let ended = match port {
        Some(port) if matches!(page_at(&shared, port, door), Page::Door { .. }) => tailscale(&["serve", &format!("--https={port}"), "off"]).map(drop),
        _ => Ok(()),
    };
    if is_shared(door)? {
        return Err(other(format!(
            "Tailscale still sends requests to port {door}, the one for phones; see `tailscale serve status`, end only that entry, and try again"
        )));
    }
    ended.map(|()| None)
}

fn left_as_it_is(shared: &Value, port: Option<u16>) -> Result<Option<Error>> {
    let end = |page: u16| format!("if the page on port {page} was for phones, end it with `tailscale serve --https={page} off`");
    let (unknown, advice) = match address::phone_port().ok() {
        Some(guess) if !is_shared(guess)? => return Ok(None),
        Some(guess) => {
            let page = port.into_iter().chain(ports(shared)).find(|port| matches!(page_at(shared, *port, guess), Page::Door { .. }));
            let advice = page.map_or_else(|| format!("if an entry in `tailscale serve status` that uses port {guess} was for phones, end that one"), end);
            (format!("that port {guess} was its own"), advice)
        }
        None => {
            let is_free = port.map_or_else(|| ports(shared).next().is_none(), |port| matches!(page_at(shared, port, 0), Page::Free));
            if is_free {
                return Ok(None);
            }
            let advice = port.map_or_else(|| "if a page in `tailscale serve status` was for phones, end that one".to_string(), end);
            ("its own port for phones".to_string(), advice)
        }
    };
    Ok(Some(other(format!("senpai does not know {unknown}, so it left Tailscale as it is; {advice}"))))
}

pub(crate) fn door_of_service() -> Result<Option<u16>> {
    ask_for_door("phone-door")
}

fn ask_for_door(op: &str) -> Result<Option<u16>> {
    let reply = inbox::request_in_time(Object::new().with("op", op))?;
    Ok(reply.get("port").and_then(Value::as_int).and_then(|port| port.try_into().ok()))
}

fn open_door(host: &Host) -> Result<()> {
    let opened = door_of_service()?;
    let door = match opened {
        Some(door) => door,
        None => address::add_phone_door().and_then(|()| door_of_service())?.ok_or_else(|| other("the system did not open the port for phones"))?,
    };
    if matches!(page_at(&shared_pages()?, host.port, door), Page::Free) {
        tailscale(&["serve", "--bg", &format!("--https={}", host.port), &proxy(door)])?;
    }
    Ok(require_private(host, door, false)?)
}

/// Fails when a request for `host` would not come here, or could come from
/// outside the private network.
fn require_private(host: &Host, door: u16, can_choose: bool) -> Checked<()> {
    let port = host.port;
    match page_at(&shared_pages()?, port, door) {
        Page::Free => Ok(()),
        Page::Door { is_public: true, .. } => Err(Trouble::new("other", format!(
            "Tailscale Funnel shows port {port} of this computer to the internet; turn it off first with `tailscale funnel --https={port} off`"
        ))),
        Page::Door { site, .. } if site.eq_ignore_ascii_case(&format!("{}:{port}", host.name)) => Ok(()),
        Page::Door { .. } => Err(renamed().into()),
        Page::Other => {
            let (kind, choice) = if can_choose { ("port", ", or choose another port with `senpai phone add --port PORT`") } else { ("other", "") };
            Err(Trouble::new(kind, format!("Tailscale shows another page on port {port} of this computer; see `tailscale serve status`, and end that one first{choice}")))
        }
    }
}

fn renamed() -> Error {
    other("this computer had another Tailscale name when its phones were added; run `senpai phone remove --all`, then add them again")
}

fn request_code(name: &str) -> Result<String> {
    let reply = inbox::request_in_time(Object::new().with("op", "phone-code").with("name", name))?;
    let code = reply.get("code").and_then(Value::as_pystr).ok_or_else(|| other("the senpai service sent a malformed reply"))?;
    Ok(code.display())
}

fn port_from(typed: &str) -> Result<u16> {
    typed.parse().ok().filter(|port| *port > 0).ok_or_else(|| other("the port must be a number from 1 to 65535"))
}

/// A setup that was killed leaves a list that no phone uses and that Tailscale
/// does not share.
fn is_bound(list: &Phones, held: Option<u16>) -> Result<bool> {
    Ok(!list.phones.is_empty() || held.map_or(Ok(false), is_shared)?)
}

struct Plan {
    host: Host,
    is_first: bool,
}

fn plan(home: &Path, port: Option<u16>, held: Option<u16>) -> Checked<Plan> {
    let name = network_name()?;
    let list = match Phones::read(home)? {
        Some(list) if is_bound(&list, held)? => Some(list),
        _ => None,
    };
    let port = list.as_ref().map(|list| list.host.port).or(port).unwrap_or(HTTPS_PORT);
    let host = Host { name, port };
    if list.as_ref().is_some_and(|list| list.host != host) {
        return Err(renamed().into());
    }
    let door = held.map_or_else(address::phone_port, Ok)?;
    // Until senpai holds the door, a page that sends requests to it can belong
    // to another program, and this setup would take that page for its own.
    if held.is_none() && is_shared(door)? {
        let next = match list {
            Some(_) => "and try again",
            None => "or choose another port with `senpai address --port`",
        };
        return Err(Trouble::new(
            "other",
            format!("Tailscale shows a page that uses port {door}, which the page for phones needs; see `tailscale serve status`, end that page, {next}"),
        ));
    }
    require_private(&host, door, list.is_none())?;
    Ok(Plan { host, is_first: list.is_none() })
}

fn set_up<T>(_no_other_setup: &std::fs::File, home: &Path, port: Option<u16>, then: impl FnOnce() -> Result<T>) -> Result<(Host, T)> {
    let Plan { host, is_first } = plan(home, port, door_of_service()?)?;
    let is_first = change(home, |list| match list {
        Some(list) if !is_first || !list.phones.is_empty() => Ok(false),
        _ => Phones { host: host.clone(), phones: Vec::new() }.write(home).map(|()| true),
    })?;
    let done = open_door(&host).and_then(|()| then()).map_err(|error| match is_first.then(|| take_down(home, address::remove_phone_door)) {
        Some(Err(more)) => other(format!("{}; and the setup is not taken back: {}; run `senpai phone remove --all`", error.message(), more.message())),
        _ => error,
    })?;
    if !matches!(Phones::read(home), Ok(Some(_))) {
        return Err(other("a removal of the phones ran at the same time and ended this setup; when it is complete, run `senpai phone add` again"));
    }
    Ok((host, done))
}

/// The setup restarts the service, so this never runs inside it.
fn turn_on(port: Option<u16>) -> Result<()> {
    let home = inbox::ensure_home()?;
    let done = lock_setup(&home).and_then(|no_other_setup| set_up(&no_other_setup, &home, port, || Ok(())));
    let error = done.as_ref().err().map(Error::message);
    inbox::request_in_time(Object::new().with("op", phone_setup::REPORT_OP).with("error", error))?;
    done.map(drop)
}

fn free_port(shared: &Value) -> Option<u16> {
    (OTHER_HTTPS_PORT..OTHER_HTTPS_PORT + 100).find(|port| matches!(page_at(shared, *port, 0), Page::Free))
}

/// The service that asks can be of an older build, and would end for a question
/// of this one. So it says its `door` itself.
fn check_setup(door: &str, port: Option<u16>) -> Result<()> {
    let held = door.parse().ok();
    let checked = || -> Checked<Object> {
        if os::programs("tailscale").next().is_none() {
            return Err(Trouble::new("missing", "Tailscale is not installed on this computer"));
        }
        let Plan { host, is_first } = plan(&inbox::home()?, port, held)?;
        let is_shared = |door| Ok::<_, Error>(matches!(page_at(&shared_pages()?, host.port, door), Page::Door { .. }));
        let state = if !is_first && held.map_or(Ok(false), is_shared)? { "ready" } else { "off" };
        Ok(Object::new().with("state", state).with("address", format!("{}/", host.origin())))
    };
    inbox::print_json(match checked() {
        Ok(answer) => answer,
        Err(Trouble { kind, error }) => {
            let free = if kind == "port" { free_port(&shared_pages()?) } else { None };
            let number = |port: u16| Value::Int(port.into());
            Object::new().with("trouble", kind).with("text", error.message()).with("port", number(port.unwrap_or(HTTPS_PORT))).with("free", free.map(number))
        }
    });
    Ok(())
}

fn add_phone(name: &str, port: Option<u16>) -> Result<()> {
    let home = inbox::ensure_home()?;
    let no_other_setup = lock_setup(&home)?;
    let list = Phones::read(&home)?;
    if let Some(list) = &list {
        refuse_used_name(list, name)?;
        let used = list.host.port;
        let other_port = port.filter(|port| *port != used);
        let is_fixed = other_port.is_some() && is_bound(list, door_of_service()?)?;
        if let Some(port) = other_port.filter(|_| is_fixed) {
            return Err(other(format!(
                "the page for phones is on port {used}, and your phones open it there; to move it, run `senpai phone remove --all`, then add them again with `--port {port}`"
            )));
        }
    }
    let (host, code) = set_up(&no_other_setup, &home, port, || request_code(name))?;
    let page = format!("{}/", host.origin());
    diag::write(&format!(
        "senpai phone: open {page} in Safari on the phone, add it to the Home Screen, open it there, tap I have a code and type {code}. The code works once, for {CODE_MINUTES} minutes\n"
    ));
    inbox::print_json(Object::new().with("address", page.as_str()).with("code", code.as_str()).with("name", name));
    Ok(())
}

fn list_phones() -> Result<()> {
    let list = Phones::read(&inbox::home()?)?;
    let mut answer = Object::new();
    if let Some(list) = &list {
        answer.insert("address", format!("{}/", list.host.origin()).as_str().into());
    }
    let phones = list.iter().flat_map(|list| &list.phones);
    let phones = phones.map(|phone| Value::Object(Object::new().with("name", phone.name.as_str()).with("added", phone.added.as_str()).with("acts", phone.passkey.is_some())));
    inbox::print_json(answer.with("phones", phones.collect::<Vec<_>>()));
    Ok(())
}

pub(crate) fn remove(name: &str) -> Result<()> {
    let home = inbox::home()?;
    if !is_set_up(&home) {
        return Err(other("no phone is added"));
    }
    change(&home, |list| {
        let mut list = list.ok_or_else(|| other("no phone is added"))?;
        let count = list.phones.len();
        let names = list.phones.iter().map(|phone| phone.name.clone()).collect::<Vec<_>>().join(", ");
        list.phones.retain(|phone| phone.name != name);
        if list.phones.len() == count {
            return Err(other(format!("no phone has the name {name}; the phones are: {}", if names.is_empty() { "none" } else { &names })));
        }
        list.write(&home)
    })?;
    phone_page::forget_removed(&home);
    Ok(())
}

/// Any program can take the port of the door once `rest` frees it, so Tailscale
/// must have stopped sending phones there first.
fn take_down(home: &Path, rest: impl FnOnce(bool) -> Result<()>) -> Result<()> {
    let was_set_up = is_set_up(home) || address::may_have_phone_door();
    let (mut held, mut left) = (None, None);
    if was_set_up {
        held = ask_for_door("phone-end")?;
        left = stop_sharing(saved_host(home).map(|host| host.port), held)?;
    }
    rest(held.is_some())?;
    // Until here the list makes `add` refuse, because the setup is half gone.
    if is_set_up(home) {
        let _lock = lock(home)?;
        std::fs::remove_file(list_path(home)).map_err(|e| other(format!("unable to remove the list of phones: {e}")))?;
    }
    left.map_or(Ok(()), Err)
}

/// Each removal goes through here, so the phones lose their access before
/// anything that can fail or hang.
pub(crate) fn remove_with(has_more: impl FnOnce() -> bool, rest: impl FnOnce(bool) -> Result<()>) -> Result<()> {
    let had_phones = end_access(&inbox::home()?)?;
    if !had_phones && !has_more() {
        return Ok(());
    }
    let finish = || {
        let home = inbox::ensure_home()?;
        let _no_other_setup = lock_setup(&home)?;
        // An `add` that ran until now can have written a new list.
        end_access(&home)?;
        take_down(&home, rest)
    };
    finish().map_err(|error| match had_phones {
        true => other(format!("no phone has access any more, but the removal is not complete: {}", error.message())),
        false => error,
    })
}

fn remove_all() -> Result<()> {
    remove_with(|| true, address::remove_phone_door)?;
    list_phones()
}

/// Marks that change the direction of a line can make one name look like another.
fn is_name(name: &str) -> bool {
    let is_mark = |letter: char| matches!(letter, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    !name.trim().is_empty() && name.chars().count() <= 60 && !name.starts_with('-') && !name.chars().any(|letter| letter.is_control() || is_mark(letter))
}

pub fn main(argv: &[PyStr]) -> i32 {
    let args: Vec<String> = argv.iter().map(PyStr::display).collect();
    let done = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["-h" | "--help"] => {
            print!("{USAGE}{HELP}");
            Ok(())
        }
        ["add"] => add_phone("phone", None),
        ["add", name] if is_name(name) => add_phone(name, None),
        ["add", "--port", port] => port_from(port).and_then(|port| add_phone("phone", Some(port))),
        ["add", name, "--port", port] if is_name(name) => port_from(port).and_then(|port| add_phone(name, Some(port))),
        ["turn-on"] => turn_on(None),
        ["turn-on", "--port", port] => port_from(port).and_then(|port| turn_on(Some(port))),
        ["turn-on", "--check", door] => check_setup(door, None),
        ["turn-on", "--check", door, "--port", port] => port_from(port).and_then(|port| check_setup(door, Some(port))),
        ["list"] => list_phones(),
        ["remove", "--all"] => remove_all(),
        ["remove", name] if !name.is_empty() && !name.starts_with('-') => remove(name).and_then(|()| list_phones()),
        _ => {
            eprintln!("{USAGE}senpai phone: error: unrecognized arguments");
            return crate::EXIT_ERROR;
        }
    };
    match done {
        Ok(()) => crate::EXIT_OK,
        Err(error) => {
            diag::write(&format!("senpai phone: {}\n", error.message()));
            crate::EXIT_ERROR
        }
    }
}
