use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream};
use std::os::fd::{FromRawFd, RawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use crate::error::{Error, Result};
use crate::json::Object;
use crate::pystr::PyStr;
use crate::{diag, html, inbox, os, phone, phone_page};

const PORT_FILE: &str = "address";
const LOGIN_FILE: &str = "login";
const DEFAULT_PORT: u16 = 7367;
const SOCKET_NAME: &str = "senpai";
const PHONE_SOCKET_NAME: &str = "senpai-phone";
const MANAGED: &str = "<!-- Managed by senpai address. Do not edit by hand. -->";
const KEY_HEADER: &str = "X-Senpai-Key";
/// Browsers try `::1` first for a name under `.localhost`. A program that
/// holds only that one would get the page, and the keys of the browsers.
const HOSTS: [IpAddr; 2] = [IpAddr::V6(Ipv6Addr::LOCALHOST), IpAddr::V4(Ipv4Addr::LOCALHOST)];
const TURN_AWAY: Duration = Duration::from_secs(2);
const LAUNCHD_WAIT: Duration = Duration::from_secs(10);
const NOTICE_PAGE: &str = include_str!("../assets/notice.html");
const SIGN_IN_SCRIPT: &str = include_str!("../assets/sign_in.js");
const NOTICE_POLICY: &str = "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";
const SIGNED_OUT: &str = "This browser is not signed in. Run `senpai open` in a terminal on this computer. When it opens nothing here, open the link that it prints.";

const USAGE: &str = "usage: senpai address [--port PORT | --check | --remove]\n";
const HELP: &str = "
Give the senpai page an address that stays the same, so you can bookmark it.
The system starts the service when you open the address, also after a restart
of the computer. Then run `senpai open` once to sign your browser in.

options:
  -h, --help   show this help message and exit
  --port PORT  the port of the address, 1024 to 65535 (default: 7367, or the one in use)
  --check      report whether the address is set up, without a change
  --remove     remove the address and sign every browser out
";

fn other(text: impl Into<String>) -> Error {
    Error::Other(text.into())
}

fn failed(what: &str, path: &Path, error: &std::io::Error) -> Error {
    other(format!("unable to {what} {}: {error}", path.display()))
}

pub(crate) fn host(port: u16) -> String {
    format!("senpai.localhost:{port}")
}

pub(crate) fn url(port: u16) -> String {
    format!("http://{}/", host(port))
}

fn read_optional(path: &Path) -> Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(failed("read", path, &error)),
    }
}

fn remove_optional(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(failed("remove", path, &error)),
        _ => Ok(()),
    }
}

fn saved_port(home: &Path) -> Option<u16> {
    std::fs::read_to_string(home.join(PORT_FILE)).ok()?.trim().parse().ok()
}

pub(crate) fn wake(home: &Path) -> Option<TcpStream> {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, saved_port(home)?));
    TcpStream::connect_timeout(&address, Duration::from_secs(1)).ok()
}

#[cfg(target_os = "macos")]
fn launchd_sockets(name: &str) -> Vec<RawFd> {
    extern "C" {
        fn launch_activate_socket(name: *const libc::c_char, fds: *mut *mut libc::c_int, count: *mut libc::size_t) -> libc::c_int;
    }
    let Ok(name) = std::ffi::CString::new(name) else { return Vec::new() };
    let (mut fds, mut count) = (std::ptr::null_mut(), 0);
    // SAFETY: on success launchd returns `count` descriptors in an array from
    // malloc, which is copied before it is freed.
    unsafe {
        if launch_activate_socket(name.as_ptr(), &mut fds, &mut count) != 0 || fds.is_null() {
            return Vec::new();
        }
        let sockets = std::slice::from_raw_parts(fds, count).to_vec();
        libc::free(fds.cast());
        sockets
    }
}

#[cfg(not(target_os = "macos"))]
fn launchd_sockets(_name: &str) -> Vec<RawFd> {
    Vec::new()
}

fn systemd_sockets() -> (Vec<RawFd>, Vec<RawFd>) {
    let number = |name: &str| std::env::var(name).ok().and_then(|v| v.parse::<u32>().ok());
    if number("LISTEN_PID") != Some(std::process::id()) {
        return (Vec::new(), Vec::new());
    }
    let names = std::env::var("LISTEN_FDNAMES").unwrap_or_default();
    let mut names = names.split(':');
    let sockets = (3..).take(number("LISTEN_FDS").unwrap_or(0).min(8) as usize);
    let (phone, page) = sockets.partition(|_| names.next() == Some(PHONE_SOCKET_NAME));
    (page, phone)
}

pub(crate) struct Listeners {
    pub(crate) page: Vec<TcpListener>,
    pub(crate) phone: Option<TcpListener>,
}

impl Listeners {
    fn all(&self) -> impl Iterator<Item = &TcpListener> {
        self.page.iter().chain(&self.phone)
    }
}

fn own(sockets: Vec<RawFd>) -> Vec<TcpListener> {
    // SAFETY: the system passed these descriptors to this process, and nothing
    // else here uses them. Close-on-exec keeps the port out of its children.
    let listeners = sockets.into_iter().map(|socket| unsafe {
        libc::fcntl(socket, libc::F_SETFD, libc::FD_CLOEXEC);
        TcpListener::from_raw_fd(socket)
    });
    listeners.collect()
}

pub(crate) fn activated_listeners() -> Result<Listeners> {
    let (mut page, mut phone) = systemd_sockets();
    if page.is_empty() {
        (page, phone) = (launchd_sockets(SOCKET_NAME), launchd_sockets(PHONE_SOCKET_NAME));
    }
    // launchd passes a socket without an address when another program has the port.
    let is_door = |address: SocketAddr| address.ip() == Ipv4Addr::LOCALHOST && address.port() != 0;
    let phone = own(phone).into_iter().find(|listener| listener.local_addr().is_ok_and(is_door));
    let listeners = Listeners { page: own(page), phone };
    if listeners.page.is_empty() {
        return Err(other("only the system starts this; set it up with `senpai address`"));
    }
    let held = listeners.page.iter().filter_map(|listener| listener.local_addr().ok()).collect::<Vec<_>>();
    let home = inbox::home()?;
    let complete = held.len() == HOSTS.len() && HOSTS.iter().all(|host| held.contains(&SocketAddr::new(*host, held[0].port())));
    if !complete {
        let forgotten = forget_sign_ins(&home);
        turn_away(&listeners, "This address is not safe now", "Another program uses a part of it. End that program, or run <code>senpai address --port</code> with another port.");
        forgotten?;
        return Err(other(format!("another program uses a part of the address; this process got only {held:?}")));
    }
    if listeners.phone.is_none() {
        if let Err(error) = phone::forget_keys(&home) {
            turn_away(&listeners, "This address is not safe now", "Another program could have the keys of your phones, and senpai cannot remove them. Run <code>senpai phone remove --all</code>.");
            return Err(error);
        }
    }
    for listener in listeners.all() {
        listener.set_nonblocking(false).map_err(|e| other(e.to_string()))?;
    }
    Ok(listeners)
}

/// A program that held the port had the pages of the browsers, and with them
/// the key.
pub(crate) fn forget_sign_ins(home: &Path) -> Result<()> {
    let phones = phone::forget_keys(home);
    remove_optional(&home.join(LOGIN_FILE))?;
    phones
}

pub(crate) fn load_or_create_login_secret(home: &Path) -> Result<String> {
    let path = home.join(LOGIN_FILE);
    for _ in 0..2 {
        if let Some(secret) = read_optional(&path)?.filter(|secret| secret.len() >= 32) {
            return Ok(secret);
        }
        let secret = os::token_urlsafe(32);
        let staged = home.join(format!("{LOGIN_FILE}.{}", os::uuid4_hex()));
        let written = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&staged)
            .and_then(|mut file| file.write_all(secret.as_bytes()))
            .and_then(|()| std::fs::rename(&staged, &path));
        if let Err(error) = written {
            let _ = std::fs::remove_file(&staged);
            return Err(failed("write", &path, &error));
        }
    }
    Err(other(format!("unable to keep a sign-in secret in {}", path.display())))
}

pub(crate) fn header<'a>(request: &'a tiny_http::Request, name: &'static str) -> Option<&'a str> {
    let mut found = request.headers().iter().filter(|h| h.field.equiv(name)).map(|h| h.value.as_str());
    found.next().filter(|_| found.next().is_none())
}

pub(crate) fn is_for(request: &tiny_http::Request, port: u16) -> bool {
    header(request, "Host").is_some_and(|value| value.eq_ignore_ascii_case(&host(port)))
}

pub(crate) fn is_signed_in(request: &tiny_http::Request, secret: &str) -> bool {
    header(request, KEY_HEADER).is_some_and(|key| html::constant_time_eq(key, secret))
}

pub(crate) fn refuse_signed_out(request: tiny_http::Request) {
    html::fail(request, 401, SIGNED_OUT);
}

fn notice(title: &str, text: &str, script: &str) -> String {
    NOTICE_PAGE.replace("__SENPAI_TITLE__", title).replace("__SENPAI_TEXT__", text).replace("__SENPAI_SCRIPT__", script)
}

pub(crate) fn serve_sign_in_page(request: tiny_http::Request) {
    let nonce = os::token_urlsafe(24);
    let script = format!("<script nonce=\"{nonce}\">{SIGN_IN_SCRIPT}</script>");
    let page = notice("Signing in to senpai", "One moment.", &script);
    let policy = format!("{NOTICE_POLICY}; connect-src 'self'; script-src 'nonce-{nonce}'");
    html::respond_with_policy(request, 200, page.into_bytes(), "text/html; charset=utf-8", &policy);
}

pub(crate) fn turn_away_while_busy(listeners: &Listeners) {
    turn_away(listeners, "senpai is busy elsewhere", "Another senpai service has a review or a question waiting. Finish it, or run <code>senpai serve --stop</code>, then reload this page.");
}

/// The system starts a new process again and again for a connection that nobody
/// accepts, so each one gets an answer.
fn turn_away(listeners: &Listeners, title: &str, text: &str) {
    let page = notice(title, text, "");
    let answer = format!(
        "HTTP/1.1 503 Service Unavailable\r\nContent-Type: text/html; charset=utf-8\r\nContent-Security-Policy: {NOTICE_POLICY}\r\n\
         Cache-Control: no-store\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{page}",
        page.len()
    );
    for listener in listeners.all() {
        let _ = listener.set_nonblocking(true);
    }
    let deadline = Instant::now() + TURN_AWAY;
    while Instant::now() < deadline {
        for (mut stream, _) in listeners.all().filter_map(|listener| listener.accept().ok()) {
            let _ = stream.set_nonblocking(false);
            let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
            let _ = stream.read(&mut [0; 8192]);
            let _ = stream.write_all(answer.as_bytes());
        }
        thread::sleep(Duration::from_millis(50));
    }
}

enum Door {
    Keep,
    Open,
    Close,
}

/// A service with a folder of its own gets `HOME` too: it can set up the
/// phones, and must then find this file again. launchd gives any service the
/// `HOME` of the account.
fn environment(value: impl Fn(&str) -> Option<String>) -> String {
    let value = |name: &str| value(name).filter(|value| !value.is_empty());
    let home = value(inbox::HOME_ENV).map(|_| "HOME");
    let names = [inbox::HOME_ENV, inbox::IDLE_ENV, phone_page::TAILSCALE_ENV].into_iter().chain(home);
    names.filter_map(|name| Some(format!("<key>{name}</key><string>{}</string>", xml(&value(name)?)))).collect()
}

struct Agent {
    home: PathBuf,
    label: String,
    path: PathBuf,
}

impl Agent {
    fn new() -> Result<Self> {
        let home = inbox::home()?;
        let user = std::env::var_os("HOME").filter(|v| !v.is_empty()).map(PathBuf::from).ok_or_else(|| other("HOME is not set"))?;
        let label = match std::env::var_os(inbox::HOME_ENV).filter(|v| !v.is_empty()) {
            None => "senpai.address".to_string(),
            Some(_) => {
                let digest = Sha256::digest(os::realpath(&os::path_bytes(&home)));
                format!("senpai.address.{}", digest[..6].iter().map(|b| format!("{b:02x}")).collect::<String>())
            }
        };
        let path = user.join("Library/LaunchAgents").join(format!("{label}.plist"));
        Ok(Self { home, label, path })
    }

    fn text(&self, port: u16, has_door: bool) -> Result<String> {
        let exe = std::env::current_exe().map_err(|e| other(format!("unable to locate senpai: {e}")))?;
        let utf8 = |path: &Path| path.to_str().map(xml).ok_or_else(|| other(format!("the path is not UTF-8: {}", path.display())));
        let environment = environment(|name| std::env::var(name).ok());
        let socket = |host: IpAddr, port: u16| {
            let family = if host.is_ipv4() { "IPv4" } else { "IPv6" };
            format!(
                "<dict><key>SockNodeName</key><string>{host}</string><key>SockServiceName</key><string>{port}</string>\
                 <key>SockFamily</key><string>{family}</string></dict>"
            )
        };
        let sockets = HOSTS.map(|host| socket(host, port)).concat();
        let phone_door = match has_door {
            true => format!("<key>{PHONE_SOCKET_NAME}</key><array>{}</array>", socket(Ipv4Addr::LOCALHOST.into(), door_for(port)?)),
            false => String::new(),
        };
        Ok(format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
{MANAGED}
<plist version="1.0">
<dict>
  <key>Label</key><string>{}</string>
  <key>ProgramArguments</key><array><string>{}</string><string>serve</string><string>--activated</string></array>
  <key>EnvironmentVariables</key><dict>{environment}</dict>
  <key>StandardErrorPath</key><string>{}</string>
  <key>ThrottleInterval</key><integer>1</integer>
  <key>Sockets</key><dict><key>{SOCKET_NAME}</key><array>{sockets}</array>{phone_door}</dict>
</dict>
</plist>
"#,
            self.label,
            utf8(&exe)?,
            utf8(&self.home.join(inbox::LOG_FILE))?,
        ))
    }

    fn installed(&self) -> Result<Option<String>> {
        let text = read_optional(&self.path)?;
        if text.as_ref().is_some_and(|text| !text.contains(MANAGED)) {
            return Err(other(format!("{} was not written by senpai; move it away first", self.path.display())));
        }
        Ok(text)
    }

    fn target(&self) -> String {
        format!("{}/{}", domain(), self.label)
    }

    fn is_loaded(&self) -> bool {
        launchctl(&["print", &self.target()]).is_ok()
    }

    /// launchd ends a job after `bootout` returns, and refuses a new one with
    /// the same label until then.
    fn unload(&self) -> Result<()> {
        let deadline = Instant::now() + LAUNCHD_WAIT;
        while self.is_loaded() {
            let _ = launchctl(&["bootout", &self.target()]);
            if Instant::now() >= deadline {
                return Err(other(format!("launchd did not end {}", self.label)));
            }
            thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    }

    fn state(&self) -> Result<(&'static str, Option<u16>)> {
        let (installed, port) = (self.installed()?, saved_port(&self.home));
        let has_door = phone::is_set_up(&self.home) && installed.as_deref().and_then(asked_door).is_some();
        Ok(match (installed, port) {
            (None, None) => ("missing", None),
            (Some(text), Some(port)) if text == self.text(port, has_door)? && self.is_loaded() => {
                let works = inbox::wait_for_address(&url(port)).is_ok() || inbox::is_running();
                (if works { "current" } else { "blocked" }, Some(port))
            }
            (_, port) => ("stale", port),
        })
    }

    fn install(&self, wanted: Option<u16>, door: Door) -> Result<()> {
        let installed = self.installed()?;
        let asked = installed.as_deref().and_then(asked_door);
        let before = installed.zip(saved_port(&self.home));
        let old = saved_port(&self.home).or(asked.and_then(|door| door.checked_sub(1)));
        let port = wanted.or(old).unwrap_or(DEFAULT_PORT);
        if (phone::is_set_up(&self.home) || asked.is_some()) && old.is_some_and(|old| old != port) {
            return Err(other("your phones use this port; run `senpai phone remove --all` first, and add them again after the change"));
        }
        let has_door = match door {
            Door::Keep => phone::is_set_up(&self.home) && asked.is_some() && asked == port.checked_add(1),
            Door::Open => true,
            Door::Close => false,
        };
        let text = self.text(port, has_door)?;
        let _no_other_start = inbox::lock_start(&inbox::ensure_home()?)?;
        let worked = match &before {
            Some((_, old)) => self.is_loaded() && inbox::wait_for_address(&url(*old)).is_ok(),
            None => false,
        };
        if worked && before.as_ref().is_some_and(|(_, old)| *old != port) {
            require_free(port)?;
        }
        inbox::stop_when_idle()?;
        if !worked {
            self.unload()?;
            forget_sign_ins(&self.home)?;
            require_free(port)?;
        }
        let Err(error) = self.load(&text, port).and_then(|()| inbox::wait_for_address(&url(port))) else { return Ok(()) };
        let undone = match &before {
            Some((text, port)) => self.load(text, *port).and_then(|()| inbox::wait_for_address(&url(*port))),
            None => self.remove(),
        };
        Err(match undone {
            Ok(()) if before.is_some() => other(format!("{}; the old address works as before", error.message())),
            Ok(()) => error,
            Err(more) => other(format!("{}; and the change could not be undone: {}", error.message(), more.message())),
        })
    }

    fn load(&self, text: &str, port: u16) -> Result<()> {
        self.unload()?;
        let folder = self.path.parent().unwrap_or(Path::new("/"));
        std::fs::create_dir_all(folder).map_err(|e| failed("create", folder, &e))?;
        std::fs::write(&self.path, text).map_err(|e| failed("write", &self.path, &e))?;
        let file = self.home.join(PORT_FILE);
        std::fs::write(&file, format!("{port}\n")).map_err(|e| failed("write", &file, &e))?;
        let path = self.path.to_str().ok_or_else(|| other("the path of the agent file is not UTF-8"))?;
        launchctl(&["bootstrap", &domain(), path]).map_err(|e| other(format!("launchd refused the address: {e}")))
    }

    fn remove(&self) -> Result<()> {
        self.installed()?;
        self.unload()?;
        for path in [&self.path, &self.home.join(PORT_FILE), &self.home.join(LOGIN_FILE)] {
            remove_optional(path)?;
        }
        Ok(())
    }
}

/// The port for phones that launchd was asked for. Only the service knows
/// whether senpai got it.
fn asked_door(text: &str) -> Option<u16> {
    let (_, sockets) = text.split_once(&phone_socket_key())?;
    sockets.split_once("<key>SockServiceName</key><string>")?.1.split_once('<')?.0.parse().ok()
}

fn phone_socket_key() -> String {
    format!("<key>{PHONE_SOCKET_NAME}</key>")
}

fn door_for(port: u16) -> Result<u16> {
    port.checked_add(1).ok_or_else(|| other("no port is left for phones after 65535; choose a lower one with `senpai address --port`"))
}

pub(crate) fn phone_port() -> Result<u16> {
    let port = saved_port(&inbox::home()?).ok_or_else(|| other("a phone needs the fixed address; run `senpai address` first"))?;
    door_for(port)
}

pub(crate) fn add_phone_door() -> Result<()> {
    let door = phone_port()?;
    let used = TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, door)), Duration::from_secs(1)).is_ok();
    if used {
        return Err(other(format!("another program uses port {door}, which the page for phones needs; end that program, or choose another port with `senpai address --port`")));
    }
    Agent::new()?.install(None, Door::Open)
}

pub(crate) fn may_have_phone_door() -> bool {
    match Agent::new().and_then(|agent| agent.installed()) {
        Ok(text) => text.is_some_and(|text| text.contains(&phone_socket_key())),
        Err(_) => true,
    }
}

pub(crate) fn remove_phone_door(is_held: bool) -> Result<()> {
    let agent = Agent::new()?;
    match agent.installed()? {
        Some(text) if is_held || text.contains(&phone_socket_key()) => agent.install(None, Door::Close),
        _ => Ok(()),
    }
}

/// Looks for a listener instead of binding the port: connections that closed a
/// moment ago would refuse a bind, though launchd can still use the port.
fn require_free(port: u16) -> Result<()> {
    let used = HOSTS.iter().any(|host| TcpStream::connect_timeout(&SocketAddr::new(*host, port), Duration::from_secs(1)).is_ok());
    if used {
        return Err(other(format!("another program uses port {port}; choose another one with --port")));
    }
    Ok(())
}

fn xml(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn domain() -> String {
    // SAFETY: getuid has no preconditions.
    format!("gui/{}", unsafe { libc::getuid() })
}

fn launchctl(args: &[&str]) -> std::result::Result<(), String> {
    let done = Command::new("/bin/launchctl").args(args).stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    if done.status.success() {
        return Ok(());
    }
    Err(String::from_utf8_lossy(&done.stderr).trim().to_string())
}

enum Action {
    Install(Option<u16>),
    Check,
    Remove,
}

fn parse(argv: &[PyStr]) -> Option<Action> {
    let args: Vec<String> = argv.iter().map(PyStr::display).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => Some(Action::Install(None)),
        ["--port", port] => port.parse().ok().filter(|port| *port >= 1024).map(|port| Action::Install(Some(port))),
        ["--check"] => Some(Action::Check),
        ["--remove"] => Some(Action::Remove),
        _ => None,
    }
}

fn run(action: Action) -> Result<i32> {
    let agent = Agent::new()?;
    match action {
        Action::Install(_) if !cfg!(target_os = "macos") => {
            return Err(other("this system is not supported yet; the address needs macOS"));
        }
        Action::Install(port) => {
            let _no_other_setup = phone::lock_setup(&inbox::ensure_home()?)?;
            agent.install(port, Door::Keep)?;
            if phone::is_set_up(&agent.home) && matches!(phone::door_of_service(), Ok(None)) {
                diag::write("senpai address: your phones cannot open the page now; run `senpai phone add` to add them again\n");
            }
            diag::write("senpai address: run `senpai open` to sign your browser in, then bookmark the address\n");
        }
        Action::Remove => phone::remove_with(
            || !matches!(agent.installed(), Ok(None)) || saved_port(&agent.home).is_some(),
            |_| {
                let _no_other_start = inbox::lock_start(&agent.home)?;
                inbox::stop_when_idle()?;
                agent.remove()
            },
        )?,
        Action::Check => {}
    }
    let (state, port) = agent.state()?;
    let mut answer = Object::new();
    if let Some(port) = port {
        answer.insert("address", url(port).as_str().into());
    }
    inbox::print_json(answer.with("state", state));
    let good = !matches!(action, Action::Check) || state == "current";
    Ok(if good { crate::EXIT_OK } else { crate::EXIT_NOT_APPROVED })
}

pub fn main(argv: &[PyStr]) -> i32 {
    if matches!(argv, [flag] if *flag == "-h" || *flag == "--help") {
        print!("{USAGE}{HELP}");
        return crate::EXIT_OK;
    }
    let Some(action) = parse(argv) else {
        eprintln!("{USAGE}senpai address: error: unrecognized arguments");
        return crate::EXIT_ERROR;
    };
    run(action).unwrap_or_else(|error| {
        diag::write(&format!("senpai address: {}\n", error.message()));
        crate::EXIT_ERROR
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_service_with_its_own_folder_gets_the_home_of_the_person() {
        let person = |name: &str| (name == "HOME").then(|| "/home/ada".to_string());
        assert_eq!(environment(person), "");
        assert_eq!(environment(|name| if name == inbox::HOME_ENV { Some(String::new()) } else { person(name) }), "");
        let own = environment(|name| if name == inbox::HOME_ENV { Some("/shop".to_string()) } else { person(name) });
        assert_eq!(own, "<key>SENPAI_HOME</key><string>/shop</string><key>HOME</key><string>/home/ada</string>");
    }
}
