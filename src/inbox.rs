//! The on-demand inbox: one local service that shows every pending review and
//! question from every agent session on one browser page.
//!
//! The service only queues, shows and relays. The reviewer process still
//! builds the payload, and the client still fingerprints, rechecks and writes
//! the ledger, so a service that misbehaves or dies can never approve
//! anything: its clients see the connection close and fail with exit 2.
//!
//! Messages are single lines of JSON over a Unix socket in a private
//! directory. A client that disconnects withdraws its item.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::address;
use crate::diag;
use crate::documents;
use crate::error::{os_error, Error, Result};
use crate::html::{self, Prepared, Session, TalkAction, Visitor};
use crate::screenshots::Screenshots;
use crate::json::{self, Object, Value};
use crate::os;
use crate::outcome::{self, Outcomes};
use crate::passkey::{self, Challenge, Passkey};
use crate::phone;
use crate::phone_ask::{self, Asks};
use crate::phone_setup::{self, Setup};
use crate::phone_lock::{LiveKeys, Moment};
use crate::phone_page::{self, Visits};
use crate::pystr::{py_strip, PyStr};
use crate::result::ReviewResult;
use crate::reviewer::{self, Starter, Woken};
use crate::talk::{self, Heard};
use crate::work_page;

pub(crate) const HOME_ENV: &str = "SENPAI_HOME";
const INBOX_ENV: &str = "SENPAI_INBOX";
pub(crate) const IDLE_ENV: &str = "SENPAI_SERVE_IDLE";
pub(crate) const LOG_FILE: &str = "serve.log";
const NO_BROWSER_ENV: &str = "HTML_REVIEW_NO_BROWSER";
const URL_FILE_ENV: &str = "HTML_REVIEW_URL_FILE";
const SURFACE_ENV: &str = "SENPAI_SURFACE";
const TERMINAL_BROWSER_ENV: &str = "SENPAI_TERMINAL_BROWSER";
const IDLE_SECONDS: f64 = 600.0;
const START_WAIT: Duration = Duration::from_secs(10);
const ANSWER_WAIT: Duration = Duration::from_secs(5);
const HELPER_LIMIT: Duration = Duration::from_secs(20);
const PAGE_ALIVE: Duration = Duration::from_secs(8);
/// Chrome runs the timers of a background tab only once a minute.
const QUIET_PAGE_ALIVE: Duration = Duration::from_secs(75);
const SIGN_IN_LINK_ALIVE: Duration = Duration::from_secs(300);
const MAX_MESSAGE_BYTES: u64 = 256 << 20;
const PHONE_CODE_TRIES: u32 = 5;
const PHONE_CHALLENGE_ALIVE: Duration = Duration::from_secs(120);
const PASSKEY_HEADER: &str = "Senpai-Passkey";
const UNLOCKED_HEADER: &str = "Senpai-Unlocked";
const NOT_CONFIRMED: &str = "This confirmation is used or too old. Look at the page before you try again.";
const LOCKED: &str = "senpai is locked. Open it on this phone and unlock it.";
const MAX_ANSWER_BYTES: usize = 1 << 20;
/// `sockaddr_un.sun_path` holds 104 bytes on macOS, including the final NUL.
const MAX_SOCKET_PATH: usize = 104;

/// Reviews go through the inbox unless `SENPAI_INBOX` turns it off.
pub fn enabled() -> bool {
    let value = std::env::var(INBOX_ENV).unwrap_or_default();
    !matches!(py_strip(&value).to_lowercase().as_str(), "0" | "false" | "no" | "off")
}

// ---------------------------------------------------------------------------
// files
// ---------------------------------------------------------------------------

pub(crate) fn home() -> Result<PathBuf> {
    if let Some(value) = std::env::var_os(HOME_ENV).filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(value));
    }
    let user_home = std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .ok_or_else(|| Error::Other("HOME is not set; set SENPAI_HOME".into()))?;
    let user_home = PathBuf::from(user_home);
    if cfg!(target_os = "macos") {
        return Ok(user_home.join("Library/Application Support/senpai"));
    }
    let state = std::env::var_os("XDG_STATE_HOME").filter(|v| !v.is_empty()).map(PathBuf::from);
    Ok(state.unwrap_or_else(|| user_home.join(".local/state")).join("senpai"))
}

/// The service directory, private to this user.
pub(crate) fn ensure_home() -> Result<PathBuf> {
    let dir = home()?;
    let failure = |e: std::io::Error| Error::Other(format!("unable to prepare {}: {e}", dir.display()));
    std::fs::create_dir_all(&dir).map_err(failure)?;
    let metadata = std::fs::metadata(&dir).map_err(failure)?;
    // SAFETY: geteuid has no preconditions.
    if metadata.uid() != unsafe { libc::geteuid() } {
        return Err(Error::Other(format!("{} belongs to another user", dir.display())));
    }
    if metadata.mode() & 0o077 != 0 {
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).map_err(failure)?;
    }
    Ok(dir)
}

fn socket_path() -> Result<PathBuf> {
    Ok(home()?.join("senpai.sock"))
}

/// Identifies the installed binary, so a client never talks to a service
/// built from different code.
fn build_id() -> String {
    let stamp = std::env::current_exe()
        .and_then(std::fs::metadata)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| format!("{}.{:09}", d.as_secs(), d.subsec_nanos()))
        .unwrap_or_default();
    format!("{}+{stamp}", env!("CARGO_PKG_VERSION"))
}

// ---------------------------------------------------------------------------
// messages
// ---------------------------------------------------------------------------

pub(crate) fn read_message(reader: &mut impl BufRead) -> std::io::Result<Option<Value>> {
    let mut line = Vec::new();
    reader.take(MAX_MESSAGE_BYTES).read_until(b'\n', &mut line)?;
    if line.is_empty() {
        return Ok(None);
    }
    if !line.ends_with(b"\n") {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "incomplete message"));
    }
    json::loads(&PyStr::decode_surrogateescape(&line))
        .map(Some)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e.0))
}

pub(crate) fn write_message(stream: &mut impl Write, value: &Value) -> std::io::Result<()> {
    let mut line = json::dumps(value, json::COMPACT);
    line.push('\n');
    stream.write_all(line.as_bytes())?;
    stream.flush()
}

fn text_field(object: &Object, key: &str) -> Option<PyStr> {
    object.get(key).and_then(Value::as_pystr).cloned()
}

// ---------------------------------------------------------------------------
// client side
// ---------------------------------------------------------------------------

fn spawn_service(dir: &std::path::Path) -> Result<()> {
    spawn_apart(dir, |command| {
        command.arg("serve");
    })
}

pub(crate) fn spawn_apart(dir: &std::path::Path, prepare: impl FnOnce(&mut Command)) -> Result<()> {
    let exe = std::env::current_exe().map_err(|e| Error::Launcher(format!("unable to locate senpai: {e}")))?;
    let log_path = dir.join(LOG_FILE);
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(&log_path)
        .map_err(|e| Error::Launcher(format!("unable to open {}: {e}", log_path.display())))?;
    let log_err = log.try_clone().map_err(|e| Error::Launcher(e.to_string()))?;
    let mut command = Command::new(exe);
    prepare(command.current_dir("/").stdin(Stdio::null()).stdout(log).stderr(log_err));
    // SAFETY: setsid is async-signal-safe and touches no Rust state. The new
    // session keeps the service out of the reviewer's process group, which the
    // client kills when the review ends, and a setup out of the group of the
    // service, which launchd ends with it.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = command.spawn().map_err(|e| Error::Launcher(format!("unable to start senpai: {e}")))?;
    thread::spawn(move || child.wait());
    Ok(())
}

fn peer_uid(stream: &UnixStream) -> std::io::Result<libc::uid_t> {
    use std::os::fd::AsRawFd;
    #[cfg(target_os = "linux")]
    {
        let mut credentials: libc::ucred = unsafe { std::mem::zeroed() };
        let mut size = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
        // SAFETY: getsockopt writes at most `size` bytes into `credentials`.
        let status = unsafe {
            libc::getsockopt(
                stream.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_PEERCRED,
                (&mut credentials as *mut libc::ucred).cast(),
                &mut size,
            )
        };
        if status != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(credentials.uid)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let (mut uid, mut gid): (libc::uid_t, libc::gid_t) = (0, 0);
        // SAFETY: getpeereid only writes the two out-parameters.
        if unsafe { libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(uid)
    }
}

fn same_user(stream: &UnixStream) -> bool {
    // SAFETY: geteuid has no preconditions.
    peer_uid(stream).is_ok_and(|uid| uid == unsafe { libc::geteuid() })
}

/// Connects only to a service run by this user, whatever owns the socket path.
fn connect(socket: &std::path::Path) -> std::io::Result<UnixStream> {
    let stream = UnixStream::connect(socket)?;
    if !same_user(&stream) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "the inbox socket is served by another user",
        ));
    }
    Ok(stream)
}

/// Only the holder may start a service. Dropping the file releases it.
pub(crate) fn lock_start(dir: &std::path::Path) -> Result<std::fs::File> {
    let path = dir.join("serve.lock");
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(&path)
        .map_err(|e| Error::Launcher(format!("unable to open {}: {e}", path.display())))?;
    use std::os::fd::AsRawFd;
    // SAFETY: flock on a descriptor this function owns.
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) } != 0 {
        return Err(Error::Launcher(format!("unable to lock {}", path.display())));
    }
    Ok(lock)
}

/// Connects to the service, starting it first when none is running. A lock
/// file makes concurrent clients start at most one service.
fn connect_or_start(at_address: bool) -> Result<UnixStream> {
    let dir = ensure_home()?;
    let socket = dir.join("senpai.sock");
    if socket.as_os_str().len() >= MAX_SOCKET_PATH {
        return Err(Error::Launcher(format!(
            "the inbox socket path is too long for this system: {}; set {HOME_ENV} to a shorter directory",
            socket.display()
        )));
    }
    match connect(&socket) {
        Ok(stream) => return Ok(stream),
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            return Err(Error::Launcher(format!("{error}: {}", socket.display())))
        }
        Err(_) => {}
    }
    let _lock = lock_start(&dir)?;
    if let Ok(stream) = connect(&socket) {
        return Ok(stream);
    }
    if at_address && address::wake(&dir).is_some() {
        let deadline = Instant::now() + START_WAIT / 2;
        while Instant::now() < deadline {
            // Again each time: a service that ends at this moment can take the connection with it.
            let _waiting = address::wake(&dir);
            if let Ok(stream) = connect(&socket) {
                return Ok(stream);
            }
            thread::sleep(Duration::from_millis(50));
        }
        address::forget_sign_ins(&dir)?;
    }
    spawn_service(&dir)?;
    let deadline = Instant::now() + START_WAIT;
    loop {
        match connect(&socket) {
            Ok(stream) => return Ok(stream),
            Err(_) if Instant::now() < deadline => thread::sleep(Duration::from_millis(50)),
            Err(error) => {
                return Err(Error::Launcher(format!(
                    "the senpai service did not start ({}); see {}",
                    os_error(&error, None),
                    dir.join(LOG_FILE).display()
                )))
            }
        }
    }
}

/// `service` said that it stops. Its end closes the connection, and until then
/// it still takes requests of the page, though its socket file is gone.
fn wait_for_exit(mut service: BufReader<UnixStream>) {
    set_wait(service.get_ref(), Duration::from_secs(5));
    let _ = service.read_to_end(&mut Vec::new());
}

/// Sends one request and returns its first reply with the open connection.
/// A service that closes before replying showed nothing, so it is safe to
/// retry; a service from another build restarts once it is idle. The fixed
/// address always starts the build that set it up, so after two restarts this
/// build starts a service of its own.
fn exchange(message: Object) -> Result<(BufReader<UnixStream>, Object)> {
    exchange_within(message, None)
}

fn exchange_within(message: Object, wait: Option<Duration>) -> Result<(BufReader<UnixStream>, Object)> {
    let message = Value::Object(message.with("build", build_id()));
    let mut last = String::from("the senpai service closed the connection before accepting the request");
    let mut restarts = 0;
    for _ in 0..4 {
        let stream = connect_or_start(restarts < 2)?;
        if let Some(wait) = wait {
            set_wait(&stream, wait);
        }
        let mut writer = stream.try_clone().map_err(|e| Error::Launcher(e.to_string()))?;
        if let Err(error) = write_message(&mut writer, &message) {
            last = format!("unable to reach the senpai service: {}", os_error(&error, None));
            thread::sleep(Duration::from_millis(200));
            continue;
        }
        let mut reader = BufReader::new(stream);
        match read_message(&mut reader) {
            Ok(Some(Value::Object(reply))) => {
                match reply.get("error").and_then(Value::as_pystr) {
                    Some(code) if code == "restart" => {
                        wait_for_exit(reader);
                        restarts += 1;
                        continue;
                    }
                    Some(text) => return Err(Error::Launcher(text.display())),
                    None => return Ok((reader, reply)),
                }
            }
            Ok(Some(_)) => return Err(Error::Launcher("the senpai service sent a malformed reply".into())),
            Err(error) if is_timeout(&error) => return Err(no_answer()),
            Ok(None) | Err(_) => thread::sleep(Duration::from_millis(200)),
        }
    }
    Err(Error::Launcher(last))
}

/// One request that needs no further reply, such as the terminal UI's.
pub fn request(message: Object) -> Result<Object> {
    exchange(message).map(|(_, reply)| reply)
}

pub(crate) fn request_in_time(message: Object) -> Result<Object> {
    exchange_within(message, Some(ANSWER_WAIT)).map(|(_, reply)| reply)
}

/// Starts no service, because an open review lives only in the one that runs.
pub(crate) fn talk_to_running_service(message: Object) -> Result<Option<(BufReader<UnixStream>, Object)>> {
    let Ok(mut stream) = connect(&socket_path()?) else { return Ok(None) };
    let failure = |e: std::io::Error| Error::Launcher(format!("unable to reach the senpai service: {}", os_error(&e, None)));
    write_message(&mut stream, &Value::Object(message.with("build", build_id()))).map_err(failure)?;
    let mut reader = BufReader::new(stream);
    match read_message(&mut reader).map_err(failure)? {
        Some(Value::Object(reply)) => match reply.get("error").and_then(Value::as_pystr) {
            // Only a service without an open review says this.
            Some(error) if error == "restart" => Ok(None),
            Some(error) => Err(Error::Launcher(error.display())),
            None => Ok(Some((reader, reply))),
        },
        _ => Err(Error::Launcher("the senpai service stopped".into())),
    }
}

const NOTIFY_WAIT: Duration = Duration::from_secs(2);

/// Starts no service and waits for no answer. The message is an array, because
/// a service of an older build drops one, but stops for an object when it is idle.
pub(crate) fn notify_service(op: &str, message: Object) {
    let Some(mut stream) = socket_path().ok().filter(|_| enabled()).and_then(|socket| connect(&socket).ok()) else { return };
    let _ = stream.set_write_timeout(Some(NOTIFY_WAIT));
    let _ = write_message(&mut stream, &Value::Array(vec![op.into(), Value::Object(message)]));
}

/// macOS refuses this only for a connection that the service closed, and a read
/// there ends at once.
fn set_wait(stream: &UnixStream, wait: Duration) {
    let _ = stream.set_read_timeout(Some(wait));
}

fn is_timeout(error: &std::io::Error) -> bool {
    matches!(error.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut)
}

fn no_answer() -> Error {
    Error::Launcher("the senpai service does not answer; end its process `senpai serve`, then try again".into())
}

/// Where a new item is brought to the person's attention.
enum Surface {
    Browser,
    Rex(Option<String>),
    Tern,
    Quiet,
}

fn tern_pane() -> Option<String> {
    std::env::var("TERN_PANE").ok().filter(|v| !v.trim().is_empty())
}

pub(crate) fn parse_rex_block(value: &PyStr) -> Result<&str> {
    let block = value.as_str().filter(|block| block.strip_prefix("block:").is_some_and(|id| {
        id.len() == 36 && id.bytes().enumerate().all(|(index, ch)| {
            if matches!(index, 8 | 13 | 18 | 23) { ch == b'-' } else { ch.is_ascii_hexdigit() }
        })
    }));
    block.ok_or_else(|| Error::Usage("--rex-block needs a full Rex block ID (block:UUID)".into()))
}

fn surface(browser: bool, explicit_rex: Option<&str>) -> Surface {
    let setting = std::env::var(SURFACE_ENV).unwrap_or_default();
    let setting = py_strip(&setting).to_lowercase();
    if setting == "none" {
        return Surface::Quiet;
    }
    if let Some(block) = explicit_rex {
        return Surface::Rex(Some(block.to_owned()));
    }
    let rex_block = || std::env::var("REX_BLOCK").ok().filter(|v| !v.trim().is_empty());
    let browser_or_quiet = if browser { Surface::Browser } else { Surface::Quiet };
    match setting.as_str() {
        "browser" => browser_or_quiet,
        "rex" => Surface::Rex(rex_block()),
        "tern" => Surface::Tern,
        _ if tern_pane().is_some() => Surface::Tern,
        _ => rex_block().map_or(browser_or_quiet, |block| Surface::Rex(Some(block))),
    }
}

/// Opens `senpai tui --item ID` in a split beside the agent's Rex pane.
/// Failure is reported, never fatal: the item still waits in the inbox.
fn open_rex_split(block: &str, id: &Value) -> std::result::Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let id = match id {
        Value::Int(id) => id.to_string(),
        _ => return Err("the service did not name the item".into()),
    };
    let mut command = Command::new("rex");
    command.args([
        "split", "-s", block, "-b", block, "--split=right", "--focus=false", "--label", "senpai", "--shell=none", "--",
    ]);
    // The split runs with Rex's environment, not this process's, so the
    // service location is passed on explicitly.
    if let Some(home) = std::env::var_os(HOME_ENV).filter(|v| !v.is_empty()) {
        let mut assignment = std::ffi::OsString::from(format!("{HOME_ENV}="));
        assignment.push(home);
        command.arg("/usr/bin/env").arg(assignment);
    }
    let mut child = command
        .arg(exe)
        .args(["tui", "--item", &id])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("unable to run rex: {e}"))?;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => return Err(format!("rex split exited with {status}")),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(50)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("rex split did not finish".into());
            }
            Err(error) => return Err(error.to_string()),
        }
    }
}

/// Runs a helper command for at most `limit` and returns whether it
/// succeeded and what it printed. At the limit, a command that has a process
/// group of its own ends with all that it started.
pub(crate) fn run_helper(command: &mut Command, name: &str, limit: Duration) -> std::result::Result<(bool, Vec<u8>), String> {
    let end = |child: u32| {
        // SAFETY: nobody waited for the child yet, so no other process or group
        // can have its id. Without a group of its own this only returns ESRCH.
        unsafe {
            libc::killpg(child as libc::pid_t, libc::SIGKILL);
        }
    };
    run_within(command.stderr(Stdio::null()), name, limit, end).map(|(ok, output, _)| (ok, output))
}

/// Also returns the errors when `command` pipes them. At the limit, `end` gets
/// the id of the child before anybody waits for it.
pub(crate) fn run_within(command: &mut Command, name: &str, limit: Duration, end: impl Fn(u32)) -> std::result::Result<(bool, Vec<u8>, Vec<u8>), String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("unable to run {name}: {e}"))?;
    let mut stdout = child.stdout.take().ok_or_else(|| format!("{name} has no output"))?;
    let stderr = child.stderr.take();
    let (sender, receiver) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let (mut buffer, mut errors) = (Vec::new(), Vec::new());
        let _ = stdout.read_to_end(&mut buffer);
        let _ = stderr.map(|mut stderr| stderr.read_to_end(&mut errors));
        let _ = sender.send((buffer, errors));
    });
    let deadline = Instant::now() + limit;
    let gave_up = |child: &mut std::process::Child| {
        end(child.id());
        let _ = child.kill();
        let _ = child.wait();
        Err(format!("{name} did not answer"))
    };
    // A process that the helper leaves running can hold the output open. The
    // output comes first, because the id of the child is free after its status.
    let Ok((output, errors)) = receiver.recv_timeout(limit) else { return gave_up(&mut child) };
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok((status.success(), output, errors)),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(5)),
            Ok(None) => return gave_up(&mut child),
            Err(error) => return Err(format!("unable to wait for {name}: {error}")),
        }
    }
}

/// Runs `tern browser OP` and returns its `ok` answer.
fn tern_browser(op: Object) -> std::result::Result<Value, String> {
    let request = json::dumps(&Value::Object(op), json::COMPACT);
    let (_, output) = run_helper(Command::new("tern").args(["browser", &request, "--timeout", "15"]), "tern browser", HELPER_LIMIT)?;
    let answer = std::str::from_utf8(&output)
        .ok()
        .and_then(|text| json::loads_str(text.trim()).ok())
        .and_then(|value| value.as_object().cloned())
        .ok_or("tern browser gave no answer")?;
    if let Some(error) = answer.get("error").and_then(Value::as_object) {
        let message = text_field(error, "message").or_else(|| text_field(error, "kind"));
        return Err(message.map(|m| m.display()).unwrap_or_else(|| "tern browser failed".into()));
    }
    answer.get("ok").cloned().ok_or_else(|| "tern browser gave no answer".into())
}

fn block_text(value: &Value) -> Option<String> {
    match value {
        Value::Int(n) => Some(n.to_string()),
        Value::Str(s) => Some(s.display()),
        _ => None,
    }
}

/// Opens `url` in a Tern browser block docked beside the agent's pane and
/// returns the block, so it can be closed once the item is done.
fn open_tern_page(url: &str) -> std::result::Result<Value, String> {
    let pane = tern_pane().ok_or("TERN_PANE is not set")?;
    let owner = pane.trim().parse::<i128>().map(Value::Int).unwrap_or_else(|_| Value::from(pane.trim()));
    let opened = tern_browser(
        Object::new().with("op", "open").with("owner", owner).with("url", url).with("how", "beside"),
    )?;
    let block = match &opened {
        Value::Object(answer) => answer.get("block").cloned(),
        Value::Int(_) | Value::Str(_) => Some(opened.clone()),
        _ => None,
    }
    .ok_or("tern did not name the browser block")?;
    remember(&Shown::Tern(block.clone()));
    let wanted = block_text(&block)
        .ok_or("tern named the browser block oddly")
        .inspect_err(|_| close_shown(&Shown::Tern(block.clone())))?;
    // Tern has answered ok without showing a block when opening beside a
    // split, so the block is looked up before the page counts as shown. A
    // block that fails the check is closed, so the fallback is the only copy.
    let listed = tern_browser(Object::new().with("op", "blocks")).inspect_err(|_| close_shown(&Shown::Tern(block.clone())))?;
    let blocks = match &listed {
        Value::Array(blocks) => blocks.clone(),
        Value::Object(answer) => answer.get("blocks").and_then(Value::as_array).cloned().unwrap_or_default(),
        _ => Vec::new(),
    };
    if !blocks.iter().any(|b| b.get("block").and_then(block_text).as_deref() == Some(wanted.as_str())) {
        close_shown(&Shown::Tern(block.clone()));
        return Err("tern answered without opening the page".into());
    }
    Ok(block)
}

fn close_tern_page(block: &Value) {
    let _ = tern_browser(Object::new().with("op", "close").with("block", block.clone()));
}

/// A pane this process opened to show an item, closed once the item is done.
#[derive(Clone, Debug, PartialEq)]
enum Shown {
    Tern(Value),
    Rex(String),
}

/// What is shown now, so an early exit can still close it.
static SHOWN: Mutex<Option<Shown>> = Mutex::new(None);

fn remember(shown: &Shown) {
    *SHOWN.lock().unwrap_or_else(|e| e.into_inner()) = Some(shown.clone());
}

fn close_shown(shown: &Shown) {
    match shown {
        Shown::Tern(block) => close_tern_page(block),
        Shown::Rex(block) => {
            let target = json::dumps(&Value::Object(Object::new().with("block_id", block.as_str())), json::COMPACT);
            let _ = run_helper(Command::new("rex").args(["api", "call", "-s", block, "block.close", &target]), "rex", HELPER_LIMIT);
        }
    }
    let mut current = SHOWN.lock().unwrap_or_else(|e| e.into_inner());
    if current.as_ref() == Some(shown) {
        *current = None;
    }
}

/// The terminal-browser program that shows the real page in a Rex pane:
/// `SENPAI_TERMINAL_BROWSER` (a path, or `none`), else `terminal-browser` on
/// `PATH`.
fn terminal_browser() -> Option<PathBuf> {
    match std::env::var(TERMINAL_BROWSER_ENV).ok().map(|v| v.trim().to_string()) {
        Some(value) if value.eq_ignore_ascii_case("none") => None,
        Some(value) if !value.is_empty() => Some(PathBuf::from(value)).filter(|p| os::is_program(p)),
        _ => os::programs("terminal-browser").next(),
    }
}

/// Starts terminal-browser (`$1`) on the page (`$2`) once Rex shows the pane.
/// Until then Rex reports 24x80 cells of a placeholder 8x16 pixels.
/// terminal-browser takes the later change to the real cell size for a
/// terminal font zoom and zooms the page to match. A pane can stay hidden for
/// hours, so the shell waits for the signal of a new size (WINCH) and looks
/// only every 5 seconds, for a signal that came just before the wait.
const OPEN_WHEN_SHOWN: &str =
    r#"trap : WINCH; while [ "$(stty size 2>/dev/null)" = "24 80" ]; do sleep 5 & wait $!; kill $! 2>/dev/null; done; exec "$1" open "$2""#;

/// Moves a loopback page to a host of its own under `.localhost`, which
/// Chromium resolves to loopback. terminal-browser follows every change of
/// the terminal's cell size with a page zoom, and Chromium keeps the zoom
/// per host, so on a shared host one review's zoom opens every later one.
fn private_host(url: &str, label: &str) -> String {
    match url.strip_prefix("http://127.0.0.1:") {
        Some(rest) => format!("http://r{label}.localhost:{rest}"),
        None => url.to_string(),
    }
}

/// Opens `url` with terminal-browser in a Rex split beside the agent's pane.
fn open_rex_page(block: &str, program: &std::path::Path, url: &str) -> std::result::Result<Shown, String> {
    let url = private_host(url, &os::uuid4_hex()[..16]);
    let mut command = Command::new("rex");
    command
        .args(["split", "-s", block, "-b", block, "--split=right", "--focus=false", "--label", "senpai"])
        .args(["--shell=none", "--json", "--", "/bin/sh", "-c", OPEN_WHEN_SHOWN, "sh"])
        .arg(program)
        .arg(url);
    let (ok, output) = run_helper(&mut command, "rex split", HELPER_LIMIT)?;
    let created = std::str::from_utf8(&output).ok().and_then(|t| json::loads_str(t.trim()).ok());
    let pane = created
        .as_ref()
        .and_then(|c| c.get("block_ids"))
        .and_then(Value::as_array)
        .and_then(|ids| ids.first())
        .and_then(Value::as_pystr)
        .map(PyStr::display)
        .ok_or("rex split did not create a pane")?;
    let shown = Shown::Rex(pane.clone());
    remember(&shown);
    if !ok {
        close_shown(&shown);
        return Err("rex split failed".into());
    }
    // Scope the check to the new pane's session even if the anchor has closed or moved.
    thread::sleep(Duration::from_millis(1500));
    let (_, listing) = run_helper(Command::new("rex").args(["block", "ls", "-s", &pane, "--json"]), "rex", HELPER_LIMIT)
        .inspect_err(|_| close_shown(&shown))?;
    let listed = std::str::from_utf8(&listing).ok().and_then(|t| json::loads_str(t.trim()).ok());
    let alive = listed
        .as_ref()
        .and_then(|l| l.get("blocks"))
        .and_then(Value::as_array)
        .is_some_and(|blocks| blocks.iter().any(|b| b.get("block_id").and_then(Value::as_pystr).is_some_and(|id| *id == pane.as_str())));
    if !alive {
        close_shown(&shown);
        return Err("the browser pane closed right away".into());
    }
    Ok(shown)
}

/// Shows a new item where `surface` says. `page` is the web page to show:
/// the review page, or the inbox for a question. In Rex the page opens with
/// terminal-browser when it is installed, else `senpai tui`. Anything that
/// fails falls back to the browser when it is allowed. Returns the pane to
/// close once the item is done.
fn present(surface: Surface, browser: bool, id: &Value, page: &str, inbox: &str, producer: &str) -> Option<Shown> {
    let failed = |place: &str, error: String| {
        diag::write(&format!("{producer}: unable to open the review in {place} ({error})\n"));
        if browser {
            html::open_browser(inbox);
        }
    };
    match surface {
        Surface::Rex(Some(block)) => {
            if let Some(program) = terminal_browser() {
                match open_rex_page(&block, &program, page) {
                    Ok(shown) => return Some(shown),
                    Err(error) => diag::write(&format!(
                        "{producer}: unable to open the page in Rex ({error}); using the terminal view\n"
                    )),
                }
            }
            if let Err(error) = open_rex_split(&block, id) {
                failed("Rex", error);
            }
            None
        }
        Surface::Rex(None) => {
            failed("Rex", "REX_BLOCK is not set".into());
            None
        }
        Surface::Tern => match open_tern_page(page) {
            Ok(block) => Some(Shown::Tern(block)),
            Err(error) => {
                failed("Tern", error);
                None
            }
        },
        Surface::Browser | Surface::Quiet => None,
    }
}

fn answer_key() -> Option<PyStr> {
    let written = std::fs::read_to_string(std::env::var_os(reviewer::ANSWER_KEY_FILE_ENV)?).ok()?;
    json::loads_str(&written).ok()?.as_pystr().cloned()
}

fn url_file() -> Option<Vec<u8>> {
    std::env::var_os(URL_FILE_ENV).map(|v| os::path_bytes(std::path::Path::new(&v)))
}

/// Ends this process, closing any pane it opened, when it is asked to stop
/// (SIGINT/SIGTERM, which the returned guard turns into a flag) or, with
/// `watch_parent`, when the client that started it is gone, even if it was
/// killed outright. Its connection then closes and the inbox withdraws the
/// item.
fn exit_when_done(watch_parent: bool) -> reviewer::SignalGuard {
    let guard = reviewer::SignalGuard::install(&[libc::SIGINT, libc::SIGTERM]);
    let starter = watch_parent.then(Starter::find);
    thread::spawn(move || {
        let look_every = starter.as_ref().map(|_| Starter::LOOK_EVERY);
        while !starter.as_ref().is_some_and(Starter::is_gone) && reviewer::wait(None, look_every) != Woken::Interrupted {}
        // A second interrupt while the pane closes ends the process at once.
        // SAFETY: restores the default disposition; no handler state is shared.
        unsafe {
            libc::signal(libc::SIGINT, libc::SIG_DFL);
            libc::signal(libc::SIGTERM, libc::SIG_DFL);
        }
        let shown = SHOWN.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(shown) = shown {
            close_shown(&shown);
        }
        std::process::exit(crate::EXIT_ERROR);
    });
    guard
}

/// Puts a prepared review in the inbox and waits for the person's decision.
/// The page limits apply as on a one-off page: past `lifetime`, or past `idle`
/// without the page ever being opened, the review is cancelled.
pub fn submit_review(prepared: &Prepared, browser: bool, lifetime: f64, idle: f64, rex_block: Option<&str>) -> Result<ReviewResult> {
    let browser = browser && rex_block.is_none();
    let surface = surface(browser, rex_block);
    let mut message = Object::new()
        .with("op", "submit")
        .with("mode", prepared.mode)
        .with("review_id", &prepared.review_id)
        .with("client", reviewer::client_pid())
        .with("document", prepared.document.clone())
        .with("title", &prepared.title)
        .with("places", Value::Array(prepared.places.iter().map(Value::from).collect()))
        .with("payload", prepared.payload.clone())
        .with("browser", matches!(surface, Surface::Browser))
        .with("answer_key", answer_key())
        .with("lifetime", Value::Float(lifetime))
        .with("idle", Value::Float(idle));
    if let Some(screenshots) = &prepared.screenshots {
        message.insert("screenshots", screenshots.to_wire());
    }
    let _stop = exit_when_done(true);
    let (mut reader, reply) = exchange(message)?;
    let url = text_field(&reply, "url").map(|u| u.display()).unwrap_or_default();
    let inbox = text_field(&reply, "inbox").map(|u| u.display()).unwrap_or_default();
    diag::write(&format!("{}: review page {url}\n", html::PRODUCER));
    diag::write(&format!("{}: inbox {inbox}\n", html::PRODUCER));
    let url_file = url_file();
    html::publish_url(url_file.as_deref(), &url);
    let id = reply.get("id").unwrap_or(&Value::Null);
    let shown = present(surface, browser, id, &url, &inbox, html::PRODUCER);
    let message = read_message(&mut reader);
    html::withdraw_url(url_file.as_deref());
    if let Some(shown) = shown {
        close_shown(&shown);
    }
    let stopped = || Error::Other("the senpai service stopped before a decision; no approval was returned".into());
    let Ok(Some(Value::Object(reply))) = message else {
        return Err(stopped());
    };
    let Some(result) = reply.get("result").and_then(Value::as_object) else {
        return Err(stopped());
    };
    let decision = text_field(result, "decision").map(|d| d.display()).ok_or_else(stopped)?;
    let annotations = result.get("annotations").and_then(Value::as_array).cloned().ok_or_else(stopped)?;
    Ok(ReviewResult { decision, annotations, review_id: prepared.review_id.clone() })
}

// ---------------------------------------------------------------------------
// the service
// ---------------------------------------------------------------------------

struct Ask {
    options: Vec<PyStr>,
    answer: Mutex<Option<Value>>,
    answered: Condvar,
}

impl Ask {
    fn settle(&self, value: Value) -> bool {
        let mut answer = self.answer.lock().expect("ask state");
        if answer.is_some() {
            return false;
        }
        *answer = Some(value);
        self.answered.notify_all();
        true
    }

    fn wait(&self) -> Value {
        let mut answer = self.answer.lock().expect("ask state");
        while answer.is_none() {
            answer = self.answered.wait(answer).expect("ask state");
        }
        answer.clone().expect("answered")
    }
}

enum Found {
    Review(Arc<Session>, &'static str, PyStr, String),
    Question(Arc<Ask>, PyStr, String),
}

enum Kind {
    Review { session: Arc<Session>, mode: &'static str },
    Question(Arc<Ask>),
}

struct Item {
    id: u64,
    /// A random secret per item. Ids restart with the service; the key does
    /// not, so a decision from the terminal reaches only the item it showed.
    key: String,
    title: PyStr,
    places: Vec<PyStr>,
    created: Instant,
    kind: Kind,
    limits: Limits,
}

#[derive(Clone, Copy, Default)]
struct Limits {
    lifetime: Option<Duration>,
    idle: Option<Duration>,
}

struct Inbox {
    items: Vec<Item>,
    connections: usize,
    last_activity: Instant,
    open_page: Option<OpenPage>,
    sign_in_codes: Vec<(String, Instant)>,
    phone_code: Option<PhoneCode>,
    new_phone: Option<NewPhone>,
    phone_challenges: Vec<PhoneChallenge>,
    phone_keys: LiveKeys,
    next_id: u64,
}

#[derive(Clone, Copy, PartialEq)]
enum PageKind {
    Visible,
    Hidden,
    Review,
}

#[derive(Clone, Copy)]
struct OpenPage {
    until: Instant,
    kind: PageKind,
}

impl OpenPage {
    fn new(kind: PageKind) -> Self {
        let alive = if kind == PageKind::Visible { PAGE_ALIVE } else { QUIET_PAGE_ALIVE };
        Self { until: Instant::now() + alive, kind }
    }

    fn from_report(query: &str) -> Option<Self> {
        match query {
            "page=visible" => Some(Self::new(PageKind::Visible)),
            "page=review" => Some(Self::new(PageKind::Review)),
            "page=hidden" => Some(Self::new(PageKind::Hidden)),
            _ => None,
        }
    }
}

impl Inbox {
    fn open_page_or_start(&mut self) -> Option<OpenPage> {
        let open = self.open_page.filter(|page| Instant::now() < page.until);
        if open.is_none() {
            self.open_page = Some(OpenPage::new(PageKind::Visible));
        }
        open
    }
}

struct PhoneCode {
    code: String,
    name: String,
    made: Instant,
    misses: u32,
}

struct NewPhone {
    id: String,
    code: String,
    code_made: Instant,
}

impl NewPhone {
    fn can_get_passkey(&self, now: Instant) -> bool {
        now.duration_since(self.code_made) < Duration::from_secs(phone::CODE_MINUTES * 60)
    }
}

struct PhoneChallenge {
    phone: String,
    nonce: String,
    made: Moment,
}

impl PhoneCode {
    fn is_alive(&self, now: Instant) -> bool {
        self.misses < PHONE_CODE_TRIES && now.duration_since(self.made) < Duration::from_secs(phone::CODE_MINUTES * 60)
    }
}

struct FixedAddress {
    port: u16,
    login: String,
}

struct Service {
    token: String,
    /// The token for the files of tasks. A script in such a file can read its
    /// own address, so that address must not hold `token`.
    file_token: String,
    url: String,
    fixed: Option<FixedAddress>,
    phone_port: Option<u16>,
    visits: Arc<Visits>,
    asks: Asks,
    setup: Setup,
    build: String,
    socket: PathBuf,
    socket_id: Option<(u64, u64)>,
    idle: Duration,
    inbox: Mutex<Inbox>,
    outcomes: Outcomes,
    ends: talk::Ends,
}

impl Service {
    fn base_url(&self) -> &str {
        self.url.trim_end_matches(&format!("{}/", self.token))
    }
}

fn file_id(path: &std::path::Path) -> Option<(u64, u64)> {
    std::fs::symlink_metadata(path).ok().map(|m| (m.dev(), m.ino()))
}

impl Service {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inbox> {
        self.inbox.lock().expect("inbox state")
    }

    /// Exits. Callers that decided the service is idle still hold the inbox
    /// lock, so no item can be accepted between that decision and the exit.
    /// The socket is removed only while it is still this service's own.
    fn shutdown(&self) -> ! {
        if self.socket_id.is_some() && file_id(&self.socket) == self.socket_id {
            let _ = std::fs::remove_file(&self.socket);
        }
        diag::write("senpai serve: stopped\n");
        std::process::exit(crate::EXIT_OK);
    }

    fn for_setup(&self) -> phone_setup::Computer<'_> {
        phone_setup::Computer { asks: &self.asks, setup: &self.setup, door: self.phone_port, waiting: self.lock().items.len() }
    }

    fn keep_running(&self) {
        self.lock().last_activity = Instant::now();
    }

    fn create_sign_in_link(&self, fixed: &FixedAddress) -> String {
        let code = os::token_urlsafe(24);
        self.lock().sign_in_codes.push((code.clone(), Instant::now()));
        format!("{}sign-in/{code}", address::url(fixed.port))
    }

    fn use_sign_in_code(&self, code: &str) -> bool {
        let mut inbox = self.lock();
        inbox.sign_in_codes.retain(|(_, made)| made.elapsed() < SIGN_IN_LINK_ALIVE);
        let found = inbox.sign_in_codes.iter().position(|(known, _)| html::constant_time_eq(known, code));
        found.map(|index| inbox.sign_in_codes.remove(index)).is_some()
    }

    fn create_phone_code(&self, name: String) -> String {
        let code = phone::new_code();
        self.lock().phone_code = Some(PhoneCode { code: code.clone(), name, made: Instant::now(), misses: 0 });
        code
    }

    fn use_phone_code(&self, typed: &str) -> Option<PhoneCode> {
        let mut inbox = self.lock();
        let mut waiting = inbox.phone_code.take().filter(|code| code.is_alive(Instant::now()))?;
        if html::constant_time_eq(&waiting.code, &typed.trim().to_ascii_uppercase()) {
            return Some(waiting);
        }
        waiting.misses += 1;
        inbox.phone_code = Some(waiting);
        None
    }

    fn can_get_passkey(&self, phone: &phone::Phone) -> bool {
        let is_new = |new: &NewPhone| new.id == phone.id() && new.can_get_passkey(Instant::now());
        phone.passkey().is_none() && self.lock().new_phone.as_ref().is_some_and(is_new)
    }

    /// A page on another port of the same computer name gets the cookie of the
    /// phone, but not the code. One wrong try ends the chance, so nobody can guess.
    fn knows_code(&self, typed: &str) -> bool {
        let new = &mut self.lock().new_phone;
        let is_right = new.as_ref().is_some_and(|new| html::constant_time_eq(&new.code, &typed.trim().to_ascii_uppercase()));
        if !is_right {
            *new = None;
        }
        is_right
    }

    fn create_challenge(&self, phone: &phone::Phone) -> String {
        let (nonce, now) = (os::token_urlsafe(32), Moment::now());
        let challenges = &mut self.lock().phone_challenges;
        challenges.retain(|waiting| waiting.phone != phone.id() && now.is_within(PHONE_CHALLENGE_ALIVE, waiting.made));
        challenges.push(PhoneChallenge { phone: phone.id().to_string(), nonce: nonce.clone(), made: now });
        nonce
    }

    fn take_challenge(&self, phone: &phone::Phone, path: &str, body: &[u8]) -> Option<Challenge> {
        let (now, challenges) = (Moment::now(), &mut self.lock().phone_challenges);
        challenges.retain(|waiting| now.is_within(PHONE_CHALLENGE_ALIVE, waiting.made));
        let found = challenges.iter().position(|waiting| waiting.phone == phone.id())?;
        Some(Challenge::new(&challenges.swap_remove(found).nonce, path, body))
    }

    fn add(&self, title: PyStr, places: Vec<PyStr>, kind: Kind, limits: Limits) -> u64 {
        let mut inbox = self.lock();
        inbox.next_id += 1;
        let id = inbox.next_id;
        let key = match &kind {
            Kind::Review { session, .. } => session.token().to_string(),
            Kind::Question(_) => os::token_urlsafe(24),
        };
        inbox.items.push(Item { id, key, title, places, created: Instant::now(), kind, limits });
        id
    }

    fn remove(&self, id: u64) {
        let mut inbox = self.lock();
        inbox.items.retain(|item| item.id != id);
        inbox.last_activity = Instant::now();
    }

    /// Brings a new item to the person's attention. An open page shows it, with a notification
    /// where the system has one, so only a hidden page without a notification needs a new tab.
    fn announce(self: &Arc<Self>, browser: bool, title: &PyStr) {
        if !browser {
            return;
        }
        let open = self.lock().open_page_or_start();
        let is_shown = open.is_some_and(|page| notify(&title.display()) || page.kind != PageKind::Hidden);
        if is_shown {
            return;
        }
        let Some(mut browser) = html::start_browser(&self.url) else { return self.close_page() };
        let service = Arc::clone(self);
        thread::spawn(move || {
            if !browser.wait().is_ok_and(|status| status.success()) {
                service.close_page();
            }
        });
    }

    fn close_page(&self) {
        self.lock().open_page = None;
    }

    fn items_value(&self, with_keys: bool) -> Value {
        let inbox = self.lock();
        let items: Vec<Value> = inbox
            .items
            .iter()
            .map(|item| {
                let base = Object::new()
                    .with("id", Value::Int(item.id as i128))
                    .with("title", &item.title)
                    .with("places", Value::Array(item.places.iter().map(Value::from).collect()))
                    .with("age", Value::Int(item.created.elapsed().as_secs() as i128));
                Value::Object(match &item.kind {
                    Kind::Review { session, mode } => base
                        .with("kind", *mode)
                        .with("url", format!("/{}/", session.token()))
                        .with("left", seconds_left(item, session).map_or(Value::Null, |s| Value::Int(s as i128))),
                    Kind::Question(ask) => {
                        let question = base.with("kind", "question").with("options", Value::Array(ask.options.iter().map(Value::from).collect()));
                        match with_keys {
                            true => question.with("key", item.key.as_str()),
                            false => question,
                        }
                    }
                })
            })
            .collect();
        Value::Array(items)
    }

    fn find(&self, id: i128) -> Option<Found> {
        self.lock().items.iter().find(|item| item.id as i128 == id).map(|item| match &item.kind {
            Kind::Review { session, mode } => Found::Review(Arc::clone(session), mode, item.title.clone(), item.key.clone()),
            Kind::Question(ask) => Found::Question(Arc::clone(ask), item.title.clone(), item.key.clone()),
        })
    }

    fn question(&self, id: i128) -> Option<Arc<Ask>> {
        self.lock().items.iter().find_map(|item| match &item.kind {
            Kind::Question(ask) if item.id as i128 == id => Some(Arc::clone(ask)),
            _ => None,
        })
    }

    fn session(&self, token: &str) -> Option<Arc<Session>> {
        self.lock().items.iter().find_map(|item| match &item.kind {
            Kind::Review { session, .. } if html::constant_time_eq(token, session.token()) => Some(Arc::clone(session)),
            _ => None,
        })
    }
}

fn notify(message: &str) -> bool {
    if !cfg!(target_os = "macos") {
        return false;
    }
    let spawned = Command::new("osascript")
        .args([
            "-e",
            "on run argv",
            "-e",
            "display notification (item 2 of argv) with title (item 1 of argv)",
            "-e",
            "end run",
            "senpai",
            message,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let is_started = spawned.is_ok();
    if let Ok(mut child) = spawned {
        thread::spawn(move || child.wait());
    }
    is_started
}

/// Withdraws an item when its client goes away: the client sends nothing
/// after its request, so the next read only returns at disconnect.
fn on_disconnect(mut reader: BufReader<UnixStream>, withdraw: impl FnOnce() + Send + 'static) {
    thread::spawn(move || {
        let mut buffer = [0u8; 512];
        while matches!(reader.read(&mut buffer), Ok(n) if n > 0) {}
        withdraw();
    });
}

fn seconds(message: &Object, key: &str) -> Option<Duration> {
    let value = match message.get(key) {
        Some(Value::Float(f)) => *f,
        Some(Value::Int(i)) => *i as f64,
        _ => return None,
    };
    Duration::try_from_secs_f64(value).ok().filter(|d| !d.is_zero())
}

fn seconds_left(item: &Item, session: &Session) -> Option<u64> {
    let idle = item.limits.idle.filter(|_| !session.opened());
    let limit = [item.limits.lifetime, idle].into_iter().flatten().min()?;
    Some(limit.saturating_sub(item.created.elapsed()).as_secs())
}

fn serve_connection(service: &Arc<Service>, stream: UnixStream) {
    let Ok(read_half) = stream.try_clone() else { return };
    let mut reader = BufReader::new(read_half);
    let mut writer = stream;
    let message = match read_message(&mut reader) {
        Ok(Some(Value::Object(message))) => message,
        Ok(Some(Value::Array(notice))) => {
            if let [op, Value::Object(message)] = notice.as_slice() {
                if op.is_str(outcome::ENDED_OP) {
                    service.outcomes.end(message);
                }
            }
            return;
        }
        _ => return,
    };
    let reply = |writer: &mut UnixStream, value: Object| write_message(writer, &Value::Object(value));
    let op = text_field(&message, "op").map(|o| o.display()).unwrap_or_default();
    if op == "stop" {
        let _ = reply(&mut writer, Object::new().with("stopped", true));
        service.shutdown();
    }
    // The review stays with this service, so an agent of another build must reach it here.
    if op == talk::OP {
        return serve_answers(service, &message, reader, writer);
    }
    if op == "yield" || !matches!(text_field(&message, "build"), Some(b) if b == service.build.as_str()) {
        let inbox = service.lock();
        if inbox.items.is_empty() && inbox.connections == 1 {
            let agreed = if op == "yield" { Object::new().with("stopped", true) } else { Object::new().with("error", "restart") };
            let _ = reply(&mut writer, agreed);
            service.shutdown();
        }
        let count = inbox.items.len();
        drop(inbox);
        if op == "yield" {
            let text = format!("{count} review(s) or question(s) are waiting in the inbox; finish them first");
            let _ = reply(&mut writer, Object::new().with("error", text));
            return;
        }
        let text = format!(
            "a senpai service from another build is running with {count} pending item(s); \
             finish them or run `senpai serve --stop`"
        );
        let _ = reply(&mut writer, Object::new().with("error", text));
        return;
    }
    let title = text_field(&message, "title").unwrap_or_default();
    let browser = !matches!(message.get("browser"), Some(Value::Bool(false)));
    match op.as_str() {
        "status" => {
            let pending = service.lock().items.len();
            let _ = reply(
                &mut writer,
                Object::new().with("inbox", service.url.as_str()).with("pending", pending).with("build", service.build.as_str()),
            );
            if browser {
                html::open_browser(&service.url);
            }
        }
        "work-page" => {
            let answer = match &service.fixed {
                Some(fixed) => {
                    Object::new().with("url", service.create_sign_in_link(fixed).as_str()).with("address", address::url(fixed.port).as_str())
                }
                None => Object::new().with("url", work_page::url(&service.url).as_str()),
            };
            let _ = reply(&mut writer, answer);
        }
        "phone-door" | "phone-end" => {
            if op == "phone-end" {
                service.lock().phone_code = None;
                service.asks.close();
            }
            let door = service.phone_port.map(|port| Object::new().with("port", Value::Int(port.into())));
            let _ = reply(&mut writer, door.unwrap_or_default());
        }
        "phone-code" => {
            let name = text_field(&message, "name").unwrap_or_default().display();
            let _ = reply(&mut writer, Object::new().with("code", service.create_phone_code(name).as_str()));
        }
        phone_setup::REPORT_OP => {
            service.setup.report(&message);
            let _ = reply(&mut writer, Object::new());
        }
        "claim-page" => {
            let is_claimed = {
                let mut inbox = service.lock();
                inbox.open_page = inbox.open_page.filter(|page| page.kind != PageKind::Review);
                inbox.open_page_or_start().is_none()
            };
            let _ = reply(&mut writer, Object::new().with("claimed", is_claimed));
        }
        "release-page" => {
            service.close_page();
            let _ = reply(&mut writer, Object::new());
        }
        "submit" => {
            let mode = match text_field(&message, "mode") {
                Some(m) if m == "diff" => "diff",
                Some(m) if m == "document" => "document",
                _ => {
                    let _ = reply(&mut writer, Object::new().with("error", "unknown review mode"));
                    return;
                }
            };
            let (Some(review_id), Some(payload)) = (text_field(&message, "review_id"), message.get("payload")) else {
                let _ = reply(&mut writer, Object::new().with("error", "malformed review submission"));
                return;
            };
            let places: Vec<PyStr> = message
                .get("places")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_pystr).cloned().collect())
                .unwrap_or_default();
            let ui = payload.get("guide").and_then(|guide| guide.get("ui"));
            let screenshots = match Screenshots::from_wire(message.get("screenshots"), if mode == "diff" { ui } else { None }) {
                Ok(screenshots) => screenshots,
                Err(error) => {
                    let _ = reply(&mut writer, Object::new().with("error", error.message()));
                    return;
                }
            };
            let prepared = Prepared {
                title: title.clone(),
                places: places.clone(),
                review_id,
                document: text_field(&message, "document"),
                payload: payload.clone(),
                mode,
                screenshots,
            };
            let answer_key = text_field(&message, "answer_key").map(|key| key.display());
            let session = Arc::new(Session::new(&prepared, os::token_urlsafe(24), None).answered_with(answer_key, payload));
            let item_url = format!("{}{}/", service.base_url(), session.token());
            let limits = Limits { lifetime: seconds(&message, "lifetime"), idle: seconds(&message, "idle") };
            service.outcomes.add(session.token(), &message);
            let id = service.add(title.clone(), places, Kind::Review { session: Arc::clone(&session), mode }, limits);
            let accepted = Object::new()
                .with("url", item_url)
                .with("inbox", service.url.as_str())
                .with("id", Value::Int(id as i128));
            if reply(&mut writer, accepted).is_err() {
                session.stop();
            }
            service.announce(browser, &title);
            let watched = Arc::clone(&session);
            on_disconnect(reader, move || {
                watched.talk().end(&"stopped".into());
                watched.stop();
            });
            let limited = Arc::clone(&session);
            thread::spawn(move || limited.end_at_limits(limits.lifetime, limits.idle, None));
            let result = session.wait();
            service.outcomes.decided(session.token(), &result.decision);
            session.talk().end(&result.decision.as_str().into());
            service.ends.add(session.token(), session.talk());
            service.remove(id);
            let _ = reply(&mut writer, Object::new().with("result", result.to_value()));
        }
        "ask" => {
            if title.strip().is_empty() {
                let _ = reply(&mut writer, Object::new().with("error", "a question needs text"));
                return;
            }
            let options: Vec<PyStr> = message
                .get("options")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_pystr).cloned().collect())
                .unwrap_or_default();
            let ask = Arc::new(Ask { options, answer: Mutex::new(None), answered: Condvar::new() });
            let places = text_field(&message, "place").into_iter().collect();
            let id = service.add(title.clone(), places, Kind::Question(Arc::clone(&ask)), Limits::default());
            let accepted = Object::new()
                .with("inbox", service.url.as_str())
                .with("question_id", Value::Int(id as i128));
            if reply(&mut writer, accepted).is_err() {
                ask.settle(Value::Null);
            }
            service.announce(browser, &title);
            let watched = Arc::clone(&ask);
            on_disconnect(reader, move || {
                watched.settle(Value::Null);
            });
            let answer = ask.wait();
            service.remove(id);
            let _ = reply(&mut writer, Object::new().with("answer", answer));
        }
        "items" => {
            let _ = reply(
                &mut writer,
                Object::new()
                    .with("items", service.items_value(false))
                    .with("inbox", service.url.as_str())
                    .with("base", service.base_url()),
            );
        }
        "payload" => {
            let id = message.get("id").and_then(Value::as_int).unwrap_or(-1);
            let answer = match service.find(id) {
                Some(Found::Review(session, mode, title, key)) => {
                    session.mark_opened();
                    let payload = std::str::from_utf8(session.payload_json())
                        .ok()
                        .and_then(|t| json::loads_str(t).ok())
                        .unwrap_or(Value::Null);
                    Object::new().with("kind", mode).with("title", title).with("key", key).with("payload", payload)
                }
                Some(Found::Question(ask, title, key)) => Object::new()
                    .with("kind", "question")
                    .with("key", key)
                    .with("title", title)
                    .with("options", Value::Array(ask.options.iter().map(Value::from).collect())),
                None => Object::new().with("error", "that item is no longer waiting"),
            };
            let _ = reply(&mut writer, answer);
        }
        outcome::ASK_OP => {
            let key = text_field(&message, "key").map(|k| k.display()).unwrap_or_default();
            let _ = reply(&mut writer, service.outcomes.now(&key));
        }
        "decide" => {
            let id = message.get("id").and_then(Value::as_int).unwrap_or(-1);
            let decision = message.get("decision").cloned().unwrap_or(Value::Null);
            let key = text_field(&message, "key").map(|k| k.display()).unwrap_or_default();
            let found = service.find(id).filter(|found| {
                let (Found::Review(.., expected) | Found::Question(.., expected)) = found;
                html::constant_time_eq(&key, expected)
            });
            let outcome = match found {
                Some(Found::Review(session, ..)) => session.decide_value(&decision),
                Some(Found::Question(..)) => {
                    let mut answer = decision.as_object().cloned().unwrap_or_default();
                    answer.insert("id", Value::Int(id));
                    parse_answer_value(&Value::Object(answer), service).and_then(|(ask, value)| {
                        if ask.settle(value) {
                            Ok(())
                        } else {
                            Err("that question is no longer waiting".into())
                        }
                    })
                }
                None => Err("that item is no longer waiting".into()),
            };
            let _ = reply(
                &mut writer,
                match outcome {
                    Ok(()) => Object::new().with("decided", true),
                    Err(text) => Object::new().with("error", text),
                },
            );
        }
        _ => {
            let _ = reply(&mut writer, Object::new().with("error", "unknown request"));
        }
    }
}

/// The key proves that this is the command that opened the review: it is only in
/// the private recovery folder, and never on the page.
fn serve_answers(service: &Service, message: &Object, reader: BufReader<UnixStream>, mut writer: UnixStream) {
    let key = text_field(message, "key").map(|key| key.display()).unwrap_or_default();
    let session = service.lock().items.iter().find_map(|item| match &item.kind {
        Kind::Review { session, .. } if session.talk().is_answered_by(&key) => Some(Arc::clone(session)),
        _ => None,
    });
    let mut say = |value: Object| write_message(&mut writer, &Value::Object(value)).is_ok();
    let Some(session) = session.filter(|session| !session.talk().has_ended()) else {
        say(Object::new().with("ended", true));
        return;
    };
    let talk = session.talk();
    talk.note_change(message.get("changed"));
    let answered = message.get("question").and_then(Value::as_int).map(|number| talk.answer(number, text_field(message, "text"), text_field(message, "change")));
    let shown = match answered.transpose() {
        Ok(Some(None)) => {
            say(Object::new().with("ended", true));
            return;
        }
        Ok(shown) => shown.flatten(),
        Err(error) => {
            say(Object::new().with("error", error));
            return;
        }
    };
    let listener = talk.listen();
    if !say(Object::new().with("shown", shown).with("listens", listener.is_some())) {
        return listener.into_iter().for_each(|listener| talk.leave(listener));
    }
    let Some(listener) = listener else { return };
    let heard_by = Arc::clone(&session);
    thread::spawn(move || {
        let mut reader = reader;
        while let Ok(Some(message)) = read_message(&mut reader) {
            heard_by.talk().note_change(message.get("changed"));
            if let Some(number) = message.get("received").and_then(Value::as_int) {
                heard_by.talk().received(listener, number);
            }
        }
        heard_by.talk().leave(listener);
    });
    match talk.hear(listener) {
        Heard::Question(question) => {
            if say(Object::new().with("question", question)) {
                talk.wait_until_received(listener);
            }
        }
        Heard::Ended => drop(say(Object::new().with("ended", true))),
        Heard::Nothing => {}
    }
}

fn parse_answer(body: &[u8], service: &Service, visitor: Visitor) -> std::result::Result<(Arc<Ask>, Value), String> {
    let value = std::str::from_utf8(body)
        .ok()
        .and_then(|t| json::loads_str(t).ok())
        .ok_or("the answer is not valid JSON")?;
    let key = value.get("key");
    if (key.is_some() || visitor != Visitor::Computer) && !is_key_of_question(service, &value) {
        return Err("that question is no longer waiting".into());
    }
    parse_answer_value(&value, service)
}

fn is_key_of_question(service: &Service, answer: &Value) -> bool {
    let id = answer.get("id").and_then(Value::as_int);
    let key = answer.get("key").and_then(Value::as_pystr).map(PyStr::display);
    match (id.and_then(|id| service.find(id)), key) {
        (Some(Found::Question(.., expected)), Some(key)) => html::constant_time_eq(&key, &expected),
        _ => false,
    }
}

fn parse_answer_value(value: &Value, service: &Service) -> std::result::Result<(Arc<Ask>, Value), String> {
    let object = value.as_object().ok_or("the answer must be a JSON object")?;
    let id = object.get("id").and_then(Value::as_int).ok_or("the answer needs the question id")?;
    let ask = service.question(id).ok_or("that question is no longer waiting")?;
    if matches!(object.get("dismissed"), Some(Value::Bool(true))) {
        return Ok((ask, Value::Object(Object::new().with("dismissed", true))));
    }
    let text = text_field(object, "text").map(|t| t.strip()).unwrap_or_default();
    let option = match object.get("option") {
        None | Some(Value::Null) => None,
        Some(Value::Str(choice)) if ask.options.contains(choice) => Some(choice.clone()),
        Some(_) => return Err("that option is not one of the choices".into()),
    };
    if option.is_none() && text.is_empty() {
        return Err("pick an option or write an answer".into());
    }
    Ok((ask, Value::Object(Object::new().with("option", option).with("text", text))))
}

fn serve_http(service: &Arc<Service>, request: tiny_http::Request) {
    let (path, _) = html::split_target(request.url());
    let Some(request) = html::diagram_asset(request, &path) else { return };
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    let first = parts.first().copied().unwrap_or_default();
    if html::constant_time_eq(first, &service.file_token) {
        return work_page::serve_file(request, &parts[1..], Visitor::Computer);
    }
    let Some(request) = serve_outcome(service, request, &parts) else { return };
    if !html::constant_time_eq(first, &service.token) {
        return match (service.session(first), &service.fixed) {
            (Some(session), fixed) => {
                let has_menu = fixed.as_ref().is_some_and(|fixed| address::is_for(&request, fixed.port));
                html::handle(&session, request, has_menu, Visitor::Computer)
            }
            (None, Some(fixed)) if address::is_for(&request, fixed.port) => serve_fixed(service, fixed, request, &parts),
            _ => html::fail(request, 404, "not found"),
        };
    }
    let base = format!("/{}/", service.token);
    serve_pages(service, request, &parts[1..], &base, Visitor::Computer);
}

/// A review that ended has no page of its own any more, so its address answers here.
fn serve_outcome(service: &Service, request: tiny_http::Request, parts: &[&str]) -> Option<tiny_http::Request> {
    match (request.method(), parts) {
        (tiny_http::Method::Get, [token, "api", "outcome"]) => html::respond_json(request, service.outcomes.wait(token)),
        (tiny_http::Method::Post, [token, "api", "decision" | "doc-decision"]) if service.session(token).is_none() => {
            html::fail(request, 409, html::NOT_WAITING);
        }
        (tiny_http::Method::Get, [token, "api", "questions"]) if service.session(token).is_none() => match service.ends.of(token) {
            Some(end) => html::respond_json(request, end),
            None => return Some(request),
        },
        _ => return Some(request),
    }
    None
}

fn serve_phone(service: &Arc<Service>, request: tiny_http::Request) {
    let Some(phones) = phone::Phones::for_request(&request) else { return html::fail(request, 404, "not found") };
    let (path, query) = html::split_target(request.url());
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    let is_get = request.method() == &tiny_http::Method::Get;
    let is_post = request.method() == &tiny_http::Method::Post;
    match parts[..] {
        ["phone", "code"] if is_post => return add_phone(service, request),
        ["phone", "ask"] if is_post => return phone_ask::serve_ask(&service.asks, &service.visits, request),
        ["phone", "ask", "start"] if is_post => return phone_ask::serve_start(&service.asks, request),
        ["phone", "ask", "wait"] if is_post => return phone_ask::serve_wait(&service.asks, request, &phones),
        ["phone", "ask", "stop"] if is_post => return phone_ask::serve_stop(&service.asks, request),
        ["phone", name @ ("manifest.json" | "icon.png")] if is_get => return phone::serve_asset(request, name),
        _ => {}
    }
    let Some(request) = html::diagram_asset(request, &path) else { return };
    let first = parts.first().copied().unwrap_or_default();
    let is_in_use = |phone: &phone::Phone| service.lock().phone_keys.is_in_use(phone.id(), Moment::now());
    if is_get && phones.owner_of_file_token(first, &service.file_token).is_some_and(is_in_use) {
        return work_page::serve_file(request, &parts[1..], Visitor::Phone);
    }
    let Some(phone) = phones.signed_in(&request) else {
        return match is_get && !parts.contains(&"api") {
            true => phone_ask::serve_page(&service.asks, request),
            false => html::fail(request, 401, phone::NOT_ADDED),
        };
    };
    let visitor = Visitor::Phone;
    if is_post {
        match parts[..] {
            ["phone", "challenge"] => return serve_challenge(service, request, phone),
            ["phone", "passkey"] => return add_passkey(service, request, &path),
            ["phone", "unlock"] => return unlock_phone(service, request, &phones, phone, &path),
            ["phone", "in-front"] => return report_in_front(service, request, phone),
            _ => {}
        }
    }
    if phone.passkey().is_none() {
        return match is_get && !parts.contains(&"api") {
            true => phone::serve_add_page(request, phone::AddPage::NeedsFaceId),
            false => html::fail(request, 403, phone::NEEDS_FACE_ID),
        };
    }
    if is_get {
        match parts[..] {
            [] | ["inbox"] | ["work"] | ["inbox", "work"] => return work_page::serve_page(request, "/", visitor),
            ["vendor" | "font", _] | [_, "vendor" | "font", _] => return serve_static(request, &parts[parts.len() - 2..]),
            ["phone", "again"] => return phone::serve_add_page(request, phone::AddPage::Again),
            [_] => return html::serve_phone_review(request, visitor),
            _ => {}
        }
    }
    if !is_unlocked(service, phone, &request) {
        return html::fail(request, 423, LOCKED);
    }
    service.visits.note(&request, phone);
    if !is_get {
        return act_from_phone(service, request, &path, &parts);
    }
    match parts[..] {
        [token, "api", "outcome"] => return respond_to_waiting_phone(service, request, service.outcomes.wait(token)),
        [token, "api", "questions"] => {
            let found = service.session(token).map(|session| html::questions(&session, &query)).or_else(|| service.ends.of(token));
            return match found {
                Some(found) => respond_to_waiting_phone(service, request, found),
                None => html::fail(request, 404, "not found"),
            };
        }
        _ => {}
    }
    if let Some(session) = service.session(first) {
        return html::handle(&session, request, true, visitor);
    }
    let parts = below_address(&parts);
    if let ["api", "works", work, task] = parts {
        service.keep_running();
        let waiting = service.lock().items.len();
        return work_page::serve_task(request, work, task, &phone.file_token(&service.file_token), waiting);
    }
    if parts == ["api", "phones"] {
        return service.visits.serve_list(request, Some(phone.id()));
    }
    serve_pages(service, request, parts, "/", visitor);
}

fn is_unlocked(service: &Service, phone: &phone::Phone, request: &tiny_http::Request) -> bool {
    let key = address::header(request, UNLOCKED_HEADER).unwrap_or_default();
    service.lock().phone_keys.is_open(phone.id(), key, Moment::now())
}

/// An answer can take minutes, and the phone can lose its access meanwhile.
fn respond_to_waiting_phone(service: &Service, request: tiny_http::Request, answer: Object) {
    let phones = phone::Phones::for_request(&request);
    match phones.as_ref().and_then(|phones| phones.signed_in(&request)) {
        None => html::fail(request, 401, phone::NOT_ADDED),
        Some(phone) if !is_unlocked(service, phone, &request) => html::fail(request, 423, LOCKED),
        Some(_) => html::respond_json(request, answer),
    }
}

fn serve_challenge(service: &Service, request: tiny_http::Request, phone: &phone::Phone) {
    if phone.passkey().is_none() && !service.can_get_passkey(phone) {
        return html::fail(request, 403, phone::NEEDS_FACE_ID);
    }
    service.keep_running();
    let answer = Object::new().with("nonce", service.create_challenge(phone)).with("passkey", phone.passkey().map(Passkey::id));
    html::respond(request, 200, json::dumps(&Value::Object(answer), json::COMPACT).into_bytes(), "application/json; charset=utf-8");
}

fn unlock_phone(service: &Service, request: tiny_http::Request, phones: &phone::Phones, phone: &phone::Phone, path: &str) {
    let proof = address::header(&request, PASSKEY_HEADER).unwrap_or_default();
    let is_person = service.take_challenge(phone, path, b"").zip(phone.passkey()).is_some_and(|(challenge, passkey)| passkey.has_signed(&challenge, phones.host(), proof));
    if !is_person {
        return html::fail(request, 403, NOT_CONFIRMED);
    }
    let key = service.lock().phone_keys.create(phone.id(), Moment::now());
    html::respond_json(request, Object::new().with("key", key));
}

fn report_in_front(service: &Service, request: tiny_http::Request, phone: &phone::Phone) {
    let key = address::header(&request, UNLOCKED_HEADER).unwrap_or_default();
    let is_live = service.lock().phone_keys.report_in_front(phone.id(), key, Moment::now());
    if !is_live {
        return html::fail(request, 423, LOCKED);
    }
    service.keep_running();
    html::respond(request, 204, Vec::new(), "");
}

fn add_passkey(service: &Service, mut request: tiny_http::Request, path: &str) {
    let body = match read_answer(&mut request) {
        Ok(body) => body,
        Err((status, message)) => return html::fail(request, status, message),
    };
    let phones = phone::Phones::for_request(&request);
    let Some((host, phone)) = phones.as_ref().and_then(|phones| Some((phones.host(), phones.signed_in(&request)?))) else {
        return html::fail(request, 401, phone::NOT_ADDED);
    };
    if phone.passkey().is_some() {
        return html::fail(request, 409, "Face ID is on already. Open senpai to use it.");
    }
    if !service.can_get_passkey(phone) {
        return html::fail(request, 403, phone::NEEDS_FACE_ID);
    }
    let sent = std::str::from_utf8(&body).ok().and_then(|text| json::loads_str(text).ok());
    let Some((sent, passkey)) = sent.as_ref().and_then(|sent| Some((sent, Passkey::parse(sent)?))) else {
        return html::fail(request, 400, "senpai cannot use this passkey");
    };
    let challenge = service.take_challenge(phone, path, b"");
    if !challenge.is_some_and(|challenge| passkey::is_new_for(sent, &challenge, host)) {
        return html::fail(request, 403, NOT_CONFIRMED);
    }
    let code = sent.get("code").and_then(Value::as_pystr).map(PyStr::display).unwrap_or_default();
    if !service.knows_code(&code) {
        return html::fail(request, 403, phone::NEEDS_FACE_ID);
    }
    match phone::add_passkey(phone.id(), passkey) {
        Ok(()) => html::respond(request, 204, Vec::new(), ""),
        Err(error) => html::fail(request, 500, &error.message()),
    }
}

enum PhoneAction {
    Decide { session: Arc<Session>, is_document: bool },
    Talk { session: Arc<Session>, action: TalkAction },
    Answer,
    AnswerTask,
    ChangeWork,
    Keep,
    Stop,
}

impl PhoneAction {
    fn find(service: &Service, parts: &[&str]) -> Option<Self> {
        match *parts {
            ["inbox", "api", "answer"] | ["api", "answer"] => Some(Self::Answer),
            ["inbox", "api", "task-answer"] | ["api", "task-answer"] => Some(Self::AnswerTask),
            ["inbox", "api", "work-state"] | ["api", "work-state"] => Some(Self::ChangeWork),
            ["api", "running", "keep"] => Some(Self::Keep),
            ["api", "running", "stop"] => Some(Self::Stop),
            [token, "api", kind @ ("decision" | "doc-decision")] => {
                Some(Self::Decide { session: service.session(token)?, is_document: kind == "doc-decision" })
            }
            [token, "api", "ask"] => Some(Self::Talk { session: service.session(token)?, action: TalkAction::Ask }),
            [token, "api", "take-back"] => Some(Self::Talk { session: service.session(token)?, action: TalkAction::TakeBack }),
            _ => None,
        }
    }
}

/// The phone can be removed while its request still comes in, so its rights are
/// read again after the last byte.
fn act_from_phone(service: &Service, mut request: tiny_http::Request, path: &str, parts: &[&str]) {
    let Some(action) = PhoneAction::find(service, parts) else {
        return html::fail(request, 403, "This is not waiting any more, or a phone cannot do it.");
    };
    let proof = address::header(&request, PASSKEY_HEADER).unwrap_or_default().to_string();
    let body = match action {
        PhoneAction::Decide { .. } => html::read_decision(&mut request),
        _ => read_answer(&mut request),
    };
    let body = match body {
        Ok(body) => body,
        Err((status, message)) => return html::fail(request, status, message),
    };
    let phones = phone::Phones::for_request(&request);
    let Some((host, phone, passkey)) = phones.as_ref().and_then(|phones| {
        let phone = phones.signed_in(&request)?;
        Some((phones.host(), phone, phone.passkey()?))
    }) else {
        return html::fail(request, 401, phone::NOT_ADDED);
    };
    let challenge = service.take_challenge(phone, path, &body);
    if !challenge.is_some_and(|challenge| passkey.has_signed(&challenge, host, &proof)) {
        return html::fail(request, 403, NOT_CONFIRMED);
    }
    match action {
        PhoneAction::Decide { session, is_document } => html::decide(&session, request, is_document, &body),
        PhoneAction::Talk { session, action } => html::talk(&session, request, action, &body),
        PhoneAction::Answer => settle_answer(service, request, &body, Visitor::Phone),
        PhoneAction::AnswerTask => work_page::serve_task_answer(request, &body),
        PhoneAction::ChangeWork => work_page::serve_work_state(request, &body),
        PhoneAction::Keep => work_page::serve_keep(request, &body),
        PhoneAction::Stop => work_page::serve_stop(request, &body),
    }
}

fn add_phone(service: &Service, mut request: tiny_http::Request) {
    let body = match read_answer(&mut request) {
        Ok(body) => body,
        Err((status, message)) => return html::fail(request, status, message),
    };
    let sent = std::str::from_utf8(&body).ok().and_then(|text| json::loads_str(text).ok());
    let Some(code) = sent.as_ref().and_then(|sent| sent.get("code")).and_then(Value::as_pystr) else {
        return html::fail(request, 400, "send the code as JSON");
    };
    match service.use_phone_code(&code.display()) {
        Some(used) => match phone::add(&used.name) {
            Ok(added) => {
                service.lock().new_phone = Some(NewPhone { id: added.id, code: used.code, code_made: used.made });
                html::respond_with_cookie(request, &added.cookie);
            }
            Err(error) => html::fail(request, 500, &error.message()),
        },
        None => html::fail(request, 403, "This code is wrong or too old. Run `senpai phone add` again for a new one."),
    }
}

fn below_address<'a>(parts: &'a [&'a str]) -> &'a [&'a str] {
    match parts {
        [] => &["work"],
        ["inbox", rest @ ..] => rest,
        _ => parts,
    }
}

fn serve_fixed(service: &Service, fixed: &FixedAddress, mut request: tiny_http::Request, parts: &[&str]) {
    if let ["sign-in", code] = parts {
        if request.method() != &tiny_http::Method::Post {
            return address::serve_sign_in_page(request);
        }
        if !service.use_sign_in_code(code) {
            return address::refuse_signed_out(request);
        }
        let key = json::dumps(&Value::Object(Object::new().with("key", fixed.login.as_str())), json::COMPACT);
        return html::respond(request, 200, key.into_bytes(), "application/json; charset=utf-8");
    }
    if parts.contains(&"api") && !address::is_signed_in(&request, &fixed.login) {
        return address::refuse_signed_out(request);
    }
    let parts = below_address(parts);
    match (request.method(), parts) {
        (tiny_http::Method::Get, ["api", "phones"]) => service.visits.serve_list_with_card(request, &service.asks, &service.setup),
        (tiny_http::Method::Post, ["api", "phones", action @ ("remove" | "turn-on" | "open" | "cancel" | "allow" | "refuse")]) => match read_answer(&mut request) {
            Ok(body) => match *action {
                "remove" => phone_page::serve_remove(request, &body),
                "turn-on" => service.for_setup().turn_on(request, &body),
                "open" => service.for_setup().open(request, &body),
                "cancel" => phone_ask::serve_cancel(&service.asks, request),
                "allow" => phone_ask::serve_allow(&service.asks, request, &body),
                _ => phone_ask::serve_refuse(&service.asks, request, &body),
            },
            Err((status, message)) => html::fail(request, status, message),
        },
        (tiny_http::Method::Post, ["api", "work-state"]) => match read_answer(&mut request) {
            Ok(body) => work_page::serve_work_state(request, &body),
            Err((status, message)) => html::fail(request, status, message),
        },
        (tiny_http::Method::Get, ["api", "folders", look]) => documents::serve_look(request, look),
        (tiny_http::Method::Post, ["api", "folders", action]) => match read_answer(&mut request) {
            Ok(body) => documents::serve_change(request, action, &body),
            Err((status, message)) => html::fail(request, status, message),
        },
        _ => serve_pages(service, request, parts, "/", Visitor::Computer),
    }
}

fn serve_pages(service: &Service, mut request: tiny_http::Request, parts: &[&str], base_path: &str, visitor: Visitor) {
    match (request.method(), parts) {
        (tiny_http::Method::Get, [] | ["work"]) => {
            service.keep_running();
            work_page::serve_page(request, base_path, visitor);
        }
        (tiny_http::Method::Get, ["api", "works"]) => {
            let page = OpenPage::from_report(&html::split_target(request.url()).1).filter(|_| visitor == Visitor::Computer);
            {
                let mut inbox = service.lock();
                inbox.last_activity = Instant::now();
                inbox.open_page = page.or(inbox.open_page);
            }
            let phones = (base_path == "/").then(phone_page::summary);
            work_page::serve_works(request, service.items_value(true), phones, visitor);
        }
        (tiny_http::Method::Get, ["api", "find", words]) => work_page::serve_find(request, words),
        (tiny_http::Method::Get, ["api", "works", work, task]) => {
            service.keep_running();
            let waiting = service.lock().items.len();
            work_page::serve_task(request, work, task, &service.file_token, waiting);
        }
        (tiny_http::Method::Get, ["api", "works", work, task, name]) => work_page::serve_task_text(request, work, task, name, visitor),
        (tiny_http::Method::Get, ["api", "documents"]) => {
            let query = html::split_target(request.url()).1;
            let can_change_folders = visitor == Visitor::Computer && base_path == "/";
            let stopped = can_change_folders.then(|| html::query_values(&query, "stopped").collect());
            html::respond_json(request, documents::list(visitor, stopped));
        }
        (tiny_http::Method::Get, ["api", "documents", path @ ..]) => work_page::reply_text(request, documents::read(path, visitor)),
        (tiny_http::Method::Get, ["api", "search"]) => {
            let words = html::query_value(&html::split_target(request.url()).1, "q").unwrap_or_default();
            html::respond_json(request, documents::search(&words, visitor));
        }
        (tiny_http::Method::Get, ["api", "closed"]) => {
            if visitor == Visitor::Computer {
                service.close_page();
            }
            html::respond(request, 204, Vec::new(), "text/plain");
        }
        (tiny_http::Method::Get, ["vendor" | "font", _]) => serve_static(request, parts),
        (tiny_http::Method::Get, ["api", "items"]) => {
            let items = Object::new().with("items", service.items_value(true));
            let body = json::dumps(&Value::Object(items), json::COMPACT).into_bytes();
            html::respond(request, 200, body, "application/json; charset=utf-8");
        }
        (tiny_http::Method::Get, ["api", "running"]) => {
            service.keep_running();
            let waiting = service.lock().items.len();
            work_page::serve_running(request, waiting);
        }
        (tiny_http::Method::Post, ["api", "running", "keep"]) => match read_answer(&mut request) {
            Ok(body) => work_page::serve_keep(request, &body),
            Err((status, message)) => html::fail(request, status, message),
        },
        (tiny_http::Method::Post, ["api", "running", "stop"]) => match read_answer(&mut request) {
            Ok(body) => work_page::serve_stop(request, &body),
            Err((status, message)) => html::fail(request, status, message),
        },
        (tiny_http::Method::Post, ["api", "task-answer"]) => match read_answer(&mut request) {
            Ok(body) => work_page::serve_task_answer(request, &body),
            Err((status, message)) => html::fail(request, status, message),
        },
        (tiny_http::Method::Post, ["api", "answer"]) => {
            match read_answer(&mut request) {
                Ok(body) => settle_answer(service, request, &body, visitor),
                Err((status, message)) => html::fail(request, status, message),
            }
        }
        (tiny_http::Method::Get | tiny_http::Method::Post, _) => html::fail(request, 404, "not found"),
        _ => html::fail(request, 501, "unsupported method"),
    }
}

fn serve_static(request: tiny_http::Request, parts: &[&str]) {
    let found = match parts {
        ["vendor", name] => html::vendor(name).map(|data| (data, "text/javascript; charset=utf-8")),
        ["font", name] => html::font(name).map(|data| (data, "font/woff2")),
        _ => None,
    };
    match found {
        Some((data, kind)) => html::respond(request, 200, data.to_vec(), kind),
        None => html::fail(request, 404, "not found"),
    }
}

fn settle_answer(service: &Service, request: tiny_http::Request, body: &[u8], visitor: Visitor) {
    match parse_answer(body, service, visitor) {
        Ok((ask, answer)) => {
            if ask.settle(answer) {
                html::respond(request, 204, Vec::new(), "");
            } else {
                html::fail(request, 409, "that question is no longer waiting");
            }
        }
        Err(message) => html::fail(request, 400, &message),
    }
}

fn read_answer(request: &mut tiny_http::Request) -> std::result::Result<Vec<u8>, (u16, &'static str)> {
    read_body(request, MAX_ANSWER_BYTES)
}

pub(crate) fn read_body(request: &mut tiny_http::Request, limit: usize) -> std::result::Result<Vec<u8>, (u16, &'static str)> {
    let size = request.body_length().ok_or((411, "an answer needs a Content-Length"))?;
    if size > limit {
        return Err((413, "the answer is too large"));
    }
    let mut body = Vec::with_capacity(size);
    request.as_reader().take(size as u64).read_to_end(&mut body).map_err(|_| (400, "the answer is not valid JSON"))?;
    Ok(body)
}

fn idle_limit() -> Duration {
    let raw = std::env::var(IDLE_ENV).unwrap_or_default();
    let seconds = py_strip(&raw).parse::<f64>().ok().filter(|v| *v > 0.0).unwrap_or(IDLE_SECONDS);
    // A client looks for the service it started every 50 ms, so a shorter life would hide it.
    Duration::try_from_secs_f64(seconds).unwrap_or(Duration::from_secs(600)).max(Duration::from_millis(250))
}

pub(crate) fn stop_when_idle() -> Result<()> {
    let Ok(mut stream) = connect(&socket_path()?) else { return Ok(()) };
    set_wait(&stream, ANSWER_WAIT);
    let asked = Object::new().with("op", "yield").with("build", build_id());
    let sent = write_message(&mut stream, &Value::Object(asked));
    let mut reader = BufReader::new(stream);
    let answer = sent.and_then(|()| read_message(&mut reader));
    if answer.as_ref().is_err_and(is_timeout) {
        return Err(no_answer());
    }
    match answer.ok().flatten().as_ref().and_then(|answer| answer.get("error")).and_then(Value::as_pystr) {
        Some(error) if error != "restart" => Err(Error::Other(error.display())),
        _ => {
            wait_for_exit(reader);
            Ok(())
        }
    }
}

pub(crate) fn is_running() -> bool {
    socket_path().is_ok_and(|socket| connect(&socket).is_ok())
}

/// Waits until the service that the system starts answers for `address`. This
/// starts none itself, so the caller can hold the start lock.
pub(crate) fn wait_for_address(address: &str) -> Result<()> {
    let home = home()?;
    let deadline = Instant::now() + START_WAIT / 2;
    while Instant::now() < deadline {
        let _waiting = address::wake(&home);
        let answer = ask_same_build_service(&home.join("senpai.sock"), Object::new().with("op", "work-page"));
        if answer.and_then(|answer| text_field(&answer, "address")).is_some_and(|found| found == address) {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(50));
    }
    Err(Error::Other(format!("the service did not start at {address}")))
}

fn run_service(activated: bool) -> Result<()> {
    let listeners = activated.then(address::activated_listeners).transpose()?;
    let dir = ensure_home()?;
    let socket = dir.join("senpai.sock");
    if let Some(listeners) = &listeners {
        stop_when_idle().inspect_err(|_| address::turn_away_while_busy(listeners))?;
    }
    for _ in 0..3 {
        if !socket.exists() {
            break;
        }
        if UnixStream::connect(&socket).is_ok() {
            return Err(Error::Other(format!("a senpai service is already running at {}", socket.display())));
        }
        thread::sleep(Duration::from_millis(100));
    }
    let _ = std::fs::remove_file(&socket);
    let clients = UnixListener::bind(&socket)
        .map_err(|e| Error::Other(format!("unable to listen on {}: {}", socket.display(), os_error(&e, None))))?;
    let _ = std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600));
    let (listeners, phone_listener) = match listeners {
        Some(address::Listeners { page, phone }) => (Some(page), phone),
        None => (None, None),
    };
    let servers = match listeners {
        Some(listeners) => listeners.into_iter().map(|listener| tiny_http::Server::from_listener(listener, None)).collect(),
        None => tiny_http::Server::http("127.0.0.1:0").map(|server| vec![server]),
    };
    let servers: Vec<_> = servers.map_err(|e| Error::Other(format!("unable to start the inbox page: {e}")))?;
    let port = servers.first().and_then(|server| server.server_addr().to_ip()).map(|a| a.port()).unwrap_or(0);
    let fixed = if activated { Some(FixedAddress { port, login: address::load_or_create_login_secret(&dir)? }) } else { None };
    let token = os::token_urlsafe(24);
    let service = Arc::new(Service {
        file_token: os::token_urlsafe(24),
        url: format!("http://127.0.0.1:{port}/{token}/"),
        token,
        fixed,
        phone_port: phone_listener.as_ref().and_then(|listener| listener.local_addr().ok()).map(|address| address.port()),
        visits: Visits::load(&dir),
        asks: Asks::default(),
        setup: Setup::default(),
        build: build_id(),
        socket_id: file_id(&socket),
        socket,
        idle: idle_limit(),
        outcomes: Outcomes::default(),
        ends: talk::Ends::default(),
        inbox: Mutex::new(Inbox {
            items: Vec::new(),
            connections: 0,
            last_activity: Instant::now(),
            open_page: None,
            sign_in_codes: Vec::new(),
            phone_code: None,
            new_phone: None,
            phone_challenges: Vec::new(),
            phone_keys: LiveKeys::default(),
            next_id: 0,
        }),
    });
    diag::write(&format!("senpai serve: inbox {} (pid {})\n", service.url, std::process::id()));
    let phone_server = phone_listener.map(|listener| tiny_http::Server::from_listener(listener, None)).transpose();
    let phone_server = phone_server.map_err(|e| Error::Other(format!("unable to start the page for phones: {e}")))?;
    let servers = servers.into_iter().map(|server| (server, serve_http as fn(&Arc<Service>, tiny_http::Request)));
    for (server, serve) in servers.chain(phone_server.map(|server| (server, serve_phone as _))) {
        let service = Arc::clone(&service);
        thread::spawn(move || {
            for request in server.incoming_requests() {
                let service = Arc::clone(&service);
                thread::spawn(move || serve(&service, request));
            }
        });
    }
    {
        let service = Arc::clone(&service);
        thread::spawn(move || loop {
            let inbox = service.lock();
            let is_idle = inbox.items.is_empty() && inbox.connections == 0;
            let left = if is_idle { service.idle.saturating_sub(inbox.last_activity.elapsed()) } else { service.idle };
            if left.is_zero() {
                service.shutdown();
            }
            drop(inbox);
            thread::sleep(left);
        });
    }
    for stream in clients.incoming() {
        let Ok(stream) = stream else { continue };
        if !same_user(&stream) {
            continue;
        }
        service.lock().connections += 1;
        let service = Arc::clone(&service);
        thread::spawn(move || {
            serve_connection(&service, stream);
            let mut inbox = service.lock();
            inbox.connections -= 1;
            inbox.last_activity = Instant::now();
        });
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// commands
// ---------------------------------------------------------------------------

fn ask_same_build_service(socket: &std::path::Path, message: Object) -> Option<Object> {
    let mut stream = UnixStream::connect(socket).ok()?;
    stream.set_read_timeout(Some(ANSWER_WAIT)).ok()?;
    write_message(&mut stream, &Value::Object(message.with("build", build_id()))).ok()?;
    match read_message(&mut BufReader::new(stream)) {
        Ok(Some(Value::Object(reply))) if reply.get("error").is_none() => Some(reply),
        _ => None,
    }
}

fn inbox_json() -> i32 {
    let empty = || {
        println!("{}", json::dumps(&Value::Object(Object::new().with("items", Value::Array(Vec::new()))), json::COMPACT));
        crate::EXIT_OK
    };
    let Ok(socket) = socket_path() else { return empty() };
    let Some(listed) = ask_same_build_service(&socket, Object::new().with("op", "items")) else { return empty() };
    let text = |key: &str| listed.get(key).and_then(Value::as_pystr).map(PyStr::display).unwrap_or_default();
    let (inbox, base) = (text("inbox"), text("base"));
    let items: Vec<Value> = listed
        .get("items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .map(|item| {
            let mut item = item.clone();
            let url = match item.get("url").and_then(Value::as_pystr) {
                Some(path) => format!("{}{}", base.trim_end_matches('/'), path.display()),
                None => inbox.clone(),
            };
            item.insert("url", Value::from(url.as_str()));
            Value::Object(item)
        })
        .collect();
    let out = Object::new().with("inbox", inbox.as_str()).with("items", Value::Array(items));
    println!("{}", json::dumps(&Value::Object(out), json::COMPACT));
    crate::EXIT_OK
}

pub(crate) fn print_json(value: Object) {
    println!("{}", json::dumps(&Value::Object(value), json::DEFAULT));
}

fn browser_allowed() -> bool {
    html::env_flag_enabled(NO_BROWSER_ENV)
}

/// `senpai serve [--stop]`.
pub fn serve_main(argv: &[PyStr]) -> i32 {
    match argv.iter().map(PyStr::display).collect::<Vec<_>>().as_slice() {
        args @ ([] | [_]) if args.first().is_none_or(|flag| flag == "--activated") => match run_service(!args.is_empty()) {
            Ok(()) => crate::EXIT_OK,
            Err(error) => {
                diag::write(&format!("senpai serve: {}\n", error.message()));
                crate::EXIT_ERROR
            }
        },
        [flag] if flag == "--stop" => {
            let refused = |text: String| {
                diag::write(&format!("senpai serve: {text}\n"));
                crate::EXIT_ERROR
            };
            let not_running = || {
                print_json(Object::new().with("running", false));
                crate::EXIT_OK
            };
            if !home().is_ok_and(|h| h.exists()) {
                return not_running();
            }
            let socket = match ensure_home() {
                Ok(dir) => dir.join("senpai.sock"),
                Err(error) => return refused(error.message()),
            };
            let mut stream = match connect(&socket) {
                Ok(stream) => stream,
                Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                    return refused(format!("{error}: {}", socket.display()))
                }
                Err(_) => return not_running(),
            };
            let sent = write_message(&mut stream, &Value::Object(Object::new().with("op", "stop")));
            let mut reader = BufReader::new(stream);
            let stopped = sent.is_ok() && read_message(&mut reader).is_ok();
            print_json(Object::new().with("stopped", stopped));
            if stopped {
                wait_for_exit(reader);
                crate::EXIT_OK
            } else {
                crate::EXIT_ERROR
            }
        }
        [flag] if flag == "-h" || flag == "--help" => {
            print!("usage: senpai serve [--stop]\n\nRun the review inbox service, or stop the running one.\n");
            crate::EXIT_OK
        }
        _ => {
            eprintln!("usage: senpai serve [--stop]\nsenpai serve: error: unrecognized arguments");
            crate::EXIT_ERROR
        }
    }
}

pub fn inbox_main(argv: &[PyStr]) -> i32 {
    if argv.len() == 1 && argv[0] == "--json" {
        return inbox_json();
    }
    if !argv.is_empty() {
        let help = argv.len() == 1 && (argv[0] == "-h" || argv[0] == "--help");
        let usage = "usage: senpai inbox [--json]\n\nOpen the review inbox, starting its service when needed.\n\
                     --json prints the waiting items instead, and starts nothing.\n";
        if help {
            print!("{usage}");
            return crate::EXIT_OK;
        }
        eprintln!("{usage}senpai inbox: error: unrecognized arguments");
        return crate::EXIT_ERROR;
    }
    let message = Object::new().with("op", "status").with("browser", browser_allowed());
    match exchange(message) {
        Ok((_, reply)) => {
            let mut out = Object::new();
            for key in ["inbox", "pending"] {
                if let Some(value) = reply.get(key) {
                    out.insert(key, value.clone());
                }
            }
            print_json(out);
            crate::EXIT_OK
        }
        Err(error) => {
            diag::write(&format!("senpai inbox: {}\n", error.message()));
            crate::EXIT_ERROR
        }
    }
}

pub fn open_main(argv: &[PyStr]) -> i32 {
    let usage = "usage: senpai open\n";
    match argv {
        [] => {}
        [flag] if *flag == "-h" || *flag == "--help" => {
            print!("{usage}\nOpen the page with your work and its tasks, starting the service when needed.\n");
            return crate::EXIT_OK;
        }
        _ => {
            eprintln!("{usage}senpai open: error: unrecognized arguments");
            return crate::EXIT_ERROR;
        }
    }
    let page = request(Object::new().with("op", "work-page")).and_then(|reply| match text_field(&reply, "url") {
        Some(url) => Ok((url.display(), reply)),
        None => Err(Error::Launcher("the senpai service sent a malformed reply".into())),
    });
    match page {
        Ok((url, page)) => {
            print_json(page.clone());
            if browser_allowed() {
                let claim = request(Object::new().with("op", "claim-page"));
                if claim.is_ok_and(|reply| matches!(reply.get("claimed"), Some(Value::Bool(false)))) {
                    let more = if page.get("address").is_some() { ". To sign another browser in, open the url in it" } else { "" };
                    diag::write(&format!("senpai open: the page is already open in your browser and updates itself{more}\n"));
                } else if !html::open_browser(&url) {
                    let _ = request(Object::new().with("op", "release-page"));
                }
            }
            crate::EXIT_OK
        }
        Err(error) => {
            diag::write(&format!("senpai open: {}\n", error.message()));
            crate::EXIT_ERROR
        }
    }
}

const ASK_USAGE: &str = "usage: senpai ask [-h] --question TEXT [--option TEXT] [--context TEXT]\n";

/// `senpai ask --question TEXT [--option TEXT]...`: asks the person in the
/// inbox and prints their answer. Exit 0 answered, 1 dismissed, 2 error.
pub fn ask_main(argv: &[PyStr]) -> i32 {
    let mut question: Option<PyStr> = None;
    let mut context: Option<PyStr> = None;
    let mut options: Vec<PyStr> = Vec::new();
    let mut index = 0;
    let usage_error = |text: &str| {
        eprintln!("{ASK_USAGE}senpai ask: error: {text}");
        crate::EXIT_ERROR
    };
    while index < argv.len() {
        let token = argv[index].display();
        index += 1;
        if token == "-h" || token == "--help" {
            print!(
                "{ASK_USAGE}\nAsk the person a question in the review inbox and print the answer.\n\n\
                 Exit 0 when answered, 1 when dismissed, 2 on error or timeout ({}).\n",
                crate::reviewer::TIMEOUT_ENV
            );
            return crate::EXIT_OK;
        }
        let (flag, inline) = match token.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f.to_string(), Some(PyStr::from(v))),
            _ => (token.clone(), None),
        };
        let value = match inline {
            Some(v) => v,
            None => match argv.get(index) {
                Some(next) => {
                    index += 1;
                    next.clone()
                }
                None => return usage_error(&format!("argument {flag}: expected one argument")),
            },
        };
        match flag.as_str() {
            "--question" => question = Some(value),
            "--option" => options.push(value),
            "--context" => context = Some(value),
            _ => return usage_error(&format!("unrecognized arguments: {token}")),
        }
    }
    let Some(question) = question.filter(|q| !q.strip().is_empty()) else {
        return usage_error("the following arguments are required: --question");
    };
    let timeout = match crate::reviewer::resolve_timeout() {
        Ok(timeout) => timeout,
        Err(error) => return usage_error(&error.message()),
    };
    let fail = |text: String| {
        diag::write(&format!("senpai ask: {text}\n"));
        crate::EXIT_ERROR
    };
    let browser = browser_allowed();
    let surface = surface(browser, None);
    let message = Object::new()
        .with("op", "ask")
        .with("title", &question)
        .with("place", context)
        .with("options", Value::Array(options.iter().map(Value::from).collect()))
        .with("browser", matches!(surface, Surface::Browser));
    let _stop = exit_when_done(false);
    let (mut reader, reply) = match exchange(message) {
        Ok(pair) => pair,
        Err(error) => return fail(error.message()),
    };
    let question_id = reply.get("question_id").cloned().unwrap_or(Value::Null);
    let mut shown = None;
    if let Some(inbox) = text_field(&reply, "inbox") {
        let inbox = inbox.display();
        diag::write(&format!("senpai ask: waiting for an answer in the inbox {inbox}\n"));
        shown = present(surface, browser, &question_id, &inbox, &inbox, "senpai ask");
    }
    let _ = reader.get_ref().set_read_timeout(timeout.map(Duration::from_secs));
    let message = read_message(&mut reader);
    if let Some(shown) = shown {
        close_shown(&shown);
    }
    let answer = match message {
        Ok(Some(Value::Object(reply))) => reply.get("answer").cloned().unwrap_or(Value::Null),
        Ok(_) => Value::Null,
        Err(error) if matches!(error.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
            return fail("the question timed out before a human answered".into());
        }
        Err(_) => Value::Null,
    };
    let Some(answer) = answer.as_object() else {
        return fail("the senpai service stopped before the question was answered".into());
    };
    let mut out = Object::new().with("version", crate::request::PROTOCOL_VERSION).with("question_id", question_id);
    if matches!(answer.get("dismissed"), Some(Value::Bool(true))) {
        print_json(out.with("dismissed", true));
        return crate::EXIT_NOT_APPROVED;
    }
    for key in ["option", "text"] {
        out.insert(key, answer.get(key).cloned().unwrap_or(Value::Null));
    }
    print_json(out);
    crate::EXIT_OK
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phone_code_ends_after_a_few_minutes_or_misses() {
        let made = Instant::now();
        let code = |misses| PhoneCode { code: "ABC234".into(), name: "pocket".into(), made, misses };
        let last = made + Duration::from_secs(5 * 60 - 1);
        assert!(code(0).is_alive(made) && code(4).is_alive(last));
        assert!(!code(0).is_alive(last + Duration::from_secs(1)));
        assert!(!code(5).is_alive(made));
        let phone = NewPhone { id: "pocket".into(), code: "ABC234".into(), code_made: made };
        assert!(phone.can_get_passkey(last) && !phone.can_get_passkey(last + Duration::from_secs(1)));
    }

    #[test]
    fn private_host_moves_only_the_loopback_page() {
        assert_eq!(private_host("http://127.0.0.1:9/tok/", "ab12"), "http://rab12.localhost:9/tok/");
        assert_eq!(private_host("https://example.com/x", "ab12"), "https://example.com/x");
    }
}
