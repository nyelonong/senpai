//! Running the reviewer process: one JSON request argument in, one JSON
//! result line out, bounded by a timeout and by the user's interrupt.

use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use crate::diag;
use crate::error::{os_error, Error, Result};
use crate::os;
use crate::pystr::{py_strip, PyStr};

pub const REVIEWER_ENV: &str = "TASK_REVIEW_REVIEWER";
pub const LAUNCHER_ENV: &str = "RDG_CONTROL_COMMAND";
pub const TIMEOUT_ENV: &str = "TASK_REVIEW_TIMEOUT";
pub const HTML_REVIEWER: &str = "html";
pub const RDG_REVIEWER: &str = "rdg";
pub const DEFAULT_TIMEOUT_SECONDS: u64 = 3600;
pub const URL_FILE_ENV: &str = "HTML_REVIEW_URL_FILE";
pub const ANSWER_KEY_FILE_ENV: &str = "SENPAI_ANSWER_KEY_FILE";
const CLIENT_ENV: &str = "SENPAI_CLIENT_PID";

/// Reviewer precedence: TASK_REVIEW_REVIEWER, RDG_CONTROL_COMMAND, then the
/// built-in HTML reviewer.
pub fn resolve_reviewer() -> String {
    for name in [REVIEWER_ENV, LAUNCHER_ENV] {
        if let Some(value) = std::env::var_os(name) {
            let value = PyStr::from_os(&value).strip();
            if !value.is_empty() {
                return value.display();
            }
        }
    }
    HTML_REVIEWER.into()
}

/// Python's `int()` on ASCII input: an optional sign, then digits that may be
/// grouped by single underscores.
fn python_int(text: &str) -> Option<i128> {
    let (negative, body) = match text.as_bytes().first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
    };
    let grouped = !body.is_empty()
        && body.split('_').all(|group| !group.is_empty() && group.bytes().all(|b| b.is_ascii_digit()));
    if !grouped {
        return None;
    }
    let value: i128 = body.replace('_', "").parse().unwrap_or(i128::MAX);
    Some(if negative { -value } else { value })
}

pub fn resolve_timeout() -> Result<Option<u64>> {
    let raw = std::env::var(TIMEOUT_ENV).unwrap_or_else(|_| DEFAULT_TIMEOUT_SECONDS.to_string());
    let trimmed = py_strip(&raw);
    let parsed = python_int(trimmed);
    let Some(seconds) = parsed else {
        return Err(Error::Usage(format!(
            "{TIMEOUT_ENV} must be a whole number of seconds: {}",
            crate::pystr::py_repr(&PyStr::from(trimmed))
        )));
    };
    if seconds < 0 {
        return Err(Error::Usage(format!(
            "{TIMEOUT_ENV} must not be negative: {}",
            crate::pystr::py_repr(&PyStr::from(trimmed))
        )));
    }
    Ok(if seconds == 0 { None } else { Some(seconds.min(u64::MAX as i128) as u64) })
}

/// Turns a reviewer name or launcher path into argv.
pub fn resolve_launcher_command(launcher: &str) -> Result<Vec<String>> {
    if launcher == HTML_REVIEWER {
        let exe = std::env::current_exe().map_err(|e| Error::Launcher(format!("unable to locate senpai: {e}")))?;
        return Ok(vec![exe.to_string_lossy().into_owned(), "html-review".into()]);
    }
    if launcher == RDG_REVIEWER {
        return Ok(vec!["rdg".into()]);
    }
    if std::fs::metadata(launcher).map(|m| m.is_file()).unwrap_or(false) {
        return Ok(vec![launcher.into()]);
    }
    let parts = shlex_split(launcher).map_err(|m| Error::Other(m.into()))?;
    if parts.is_empty() {
        return Err(Error::Usage(format!("{REVIEWER_ENV} is empty")));
    }
    Ok(parts)
}

/// `shlex.split` in POSIX mode without comments.
pub fn shlex_split(text: &str) -> std::result::Result<Vec<String>, &'static str> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut in_word = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' | '\r' | '\n' => {
                if in_word {
                    out.push(std::mem::take(&mut current));
                    in_word = false;
                }
            }
            '\\' => {
                in_word = true;
                match chars.next() {
                    Some(next) => current.push(next),
                    None => return Err("No escaped character"),
                }
            }
            '\'' => {
                in_word = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(ch) => current.push(ch),
                        None => return Err("No closing quotation"),
                    }
                }
            }
            '"' => {
                in_word = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => match chars.peek() {
                            Some(&n) if n == '"' || n == '\\' => {
                                current.push(n);
                                chars.next();
                            }
                            Some(_) => current.push('\\'),
                            None => return Err("No closing quotation"),
                        },
                        Some(ch) => current.push(ch),
                        None => return Err("No closing quotation"),
                    }
                }
            }
            _ => {
                in_word = true;
                current.push(c);
            }
        }
    }
    if in_word {
        out.push(current);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// interruption
// ---------------------------------------------------------------------------

static INTERRUPTED: AtomicBool = AtomicBool::new(false);

/// Nothing may read the first end: the byte in it ends the `wait` of every thread.
static WAKE: OnceLock<(UnixStream, UnixStream)> = OnceLock::new();

extern "C" fn on_signal(_: libc::c_int) {
    if !INTERRUPTED.swap(true, Ordering::SeqCst) {
        if let Some((_, wake)) = WAKE.get() {
            // SAFETY: write is async-signal-safe, and one byte always fits in the empty socket.
            unsafe {
                libc::write(wake.as_raw_fd(), [0u8].as_ptr().cast(), 1);
            }
        }
    }
}

pub fn interrupted() -> bool {
    INTERRUPTED.load(Ordering::SeqCst)
}

#[derive(PartialEq)]
pub enum Woken {
    Ready,
    Interrupted,
    /// Also when a signal without a guard cut the sleep short, so look at the clock.
    Neither,
}

/// Only a `SignalGuard` makes an interrupt end this.
pub fn wait(ready: Option<&UnixStream>, most: Option<Duration>) -> Woken {
    let wanted = |stream: Option<&UnixStream>| libc::pollfd {
        // poll skips a negative descriptor.
        fd: stream.map_or(-1, |stream| stream.as_raw_fd()),
        events: libc::POLLIN,
        revents: 0,
    };
    let mut streams = [wanted(ready), wanted(WAKE.get().map(|(wakes, _)| wakes))];
    // poll takes whole milliseconds, and rounding down would make the last one a busy loop.
    let most = most.map_or(-1, |most| i32::try_from(most.as_millis() + 1).unwrap_or(i32::MAX));
    // SAFETY: poll reads and writes only the entries of `streams`.
    if unsafe { libc::poll(streams.as_mut_ptr(), streams.len() as libc::nfds_t, most) } <= 0 {
        return Woken::Neither;
    }
    if streams[0].revents != 0 { Woken::Ready } else { Woken::Interrupted }
}

pub(crate) fn client_pid() -> Option<libc::pid_t> {
    std::env::var(CLIENT_ENV).ok().and_then(|pid| pid.parse().ok()).filter(|pid| *pid > 0)
}

pub struct Starter {
    parent: libc::pid_t,
    /// Set by the client, which can die before this process asks for its parent.
    client: Option<libc::pid_t>,
}

impl Starter {
    /// macOS and Linux share no event for the end of a parent, so a waiting
    /// reviewer has to look.
    pub const LOOK_EVERY: Duration = Duration::from_secs(1);

    pub fn find() -> Self {
        // SAFETY: getppid has no preconditions.
        Starter { parent: unsafe { libc::getppid() }, client: client_pid() }
    }

    pub fn parent(&self) -> libc::pid_t {
        self.parent
    }

    pub fn is_gone(&self) -> bool {
        // SAFETY: getppid has no preconditions, and signal 0 only asks whether the process exists.
        unsafe {
            libc::getppid() != self.parent
                || self.client.is_some_and(|pid| {
                    libc::kill(pid, 0) != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
                })
        }
    }
}

/// Installs SIGINT/SIGTERM handlers that only set a flag and end a `wait`,
/// restoring the previous handlers when dropped.
pub struct SignalGuard {
    previous: Vec<(libc::c_int, libc::sigaction)>,
}

impl SignalGuard {
    pub fn install(signals: &[libc::c_int]) -> Self {
        WAKE.get_or_init(|| UnixStream::pair().expect("a socket pair for signals"));
        let mut previous = Vec::new();
        for &signal in signals {
            // SAFETY: the handler only uses atomics and write, which are
            // async-signal-safe; the old action is saved and restored.
            unsafe {
                let mut action: libc::sigaction = std::mem::zeroed();
                action.sa_sigaction = on_signal as *const () as usize;
                libc::sigemptyset(&mut action.sa_mask);
                let mut old: libc::sigaction = std::mem::zeroed();
                if libc::sigaction(signal, &action, &mut old) == 0 {
                    previous.push((signal, old));
                }
            }
        }
        SignalGuard { previous }
    }
}

impl Drop for SignalGuard {
    fn drop(&mut self) {
        for (signal, old) in &self.previous {
            // SAFETY: restores an action previously returned by sigaction.
            unsafe {
                libc::sigaction(*signal, old, std::ptr::null_mut());
            }
        }
    }
}

// ---------------------------------------------------------------------------
// running
// ---------------------------------------------------------------------------

pub struct Launch<'a> {
    pub launcher: &'a str,
    pub flag: &'a str,
    pub request_json: &'a str,
    pub timeout: Option<u64>,
    pub timed_out: &'a str,
    pub url_file: Option<Vec<u8>>,
    pub answer_key_file: Option<Vec<u8>>,
    pub screenshot_dir: Option<&'a str>,
    pub rex_block: Option<&'a str>,
}

pub struct Finished {
    pub status: ExitStatus,
    pub output: Vec<u8>,
    pub diagnostics: Vec<u8>,
}

pub enum Ended {
    Interrupted,
    TimedOut,
    Failed(Error),
}

pub fn start(command: &mut Command) -> std::io::Result<Child> {
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    // SAFETY: setsid is async-signal-safe and touches no Rust state.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    command.spawn()
}

/// Needs a `SignalGuard`: without one, an interrupt ends senpai and leaves the child running.
pub fn watch(
    mut child: Child,
    timeout: Option<u64>,
    started: impl FnOnce(u32) -> Result<()>,
) -> std::result::Result<Finished, Ended> {
    let pid = child.id();
    let kill_group = || {
        // SAFETY: signals the process group that `start` created; a group
        // that is already gone only returns ESRCH.
        unsafe {
            libc::killpg(pid as libc::pid_t, libc::SIGKILL);
        }
    };
    let (ended, mut end) = match UnixStream::pair() {
        Ok(pair) => pair,
        Err(error) => {
            kill_group();
            let _ = child.wait();
            return Err(Ended::Failed(Error::Launcher(error.to_string())));
        }
    };

    let mut stdout = child.stdout.take().expect("piped stdout");
    let reader = thread::spawn(move || {
        let mut buffer = Vec::new();
        let _ = stdout.read_to_end(&mut buffer);
        buffer
    });
    let mut stderr = child.stderr.take().expect("piped stderr");
    let relay = thread::spawn(move || {
        let mut collected = Vec::new();
        let mut decoder = diag::Utf8Stream::default();
        let mut chunk = vec![0u8; 65536];
        loop {
            match stderr.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    collected.extend_from_slice(&chunk[..n]);
                    diag::write(&decoder.push(&chunk[..n]));
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        diag::write(&decoder.finish());
        collected
    });

    let (sender, status) = mpsc::channel();
    thread::spawn(move || {
        let _ = sender.send(child.wait());
        let _ = end.write_all(&[0]);
    });

    let outcome: std::result::Result<(), Ended> = (|| {
        started(pid).map_err(Ended::Failed)?;
        let deadline = timeout.map(|s| Instant::now() + Duration::from_secs(s));
        loop {
            let left = deadline.map(|d| d.saturating_duration_since(Instant::now()));
            match wait(Some(&ended), left) {
                Woken::Ready => return Ok(()),
                Woken::Interrupted => return Err(Ended::Interrupted),
                Woken::Neither if left.is_some_and(|left| left.is_zero()) => return Err(Ended::TimedOut),
                Woken::Neither => {}
            }
        }
    })();
    let mut early = status.try_recv().ok();
    if outcome.is_err() && early.is_none() {
        // A child that is still running gets a moment to tidy up, such as
        // closing a pane it opened, before its whole group is killed.
        // SAFETY: signals the process `start` created.
        unsafe {
            libc::kill(pid as libc::pid_t, libc::SIGTERM);
        }
        early = status.recv_timeout(Duration::from_secs(3)).ok();
    }
    kill_group();
    let status = early.unwrap_or_else(|| status.recv().expect("the thread that waits for the child"));
    let status = status.map_err(|e| Ended::Failed(Error::Launcher(e.to_string())))?;
    let output = reader.join().unwrap_or_default();
    let diagnostics = relay.join().unwrap_or_default();
    outcome?;
    Ok(Finished { status, output, diagnostics })
}

pub(crate) const INTERRUPTION: &str = "the review was interrupted; no approval was returned";

/// Runs the reviewer in its own session, relays its stderr live, and kills
/// its whole process group when it ends, so nothing it started outlives it.
pub fn run_reviewer(launch: &Launch, mut started: impl FnMut(u32, &[String]) -> Result<()>) -> Result<Vec<u8>> {
    let argv = resolve_launcher_command(launch.launcher)?;
    let mut command_line = argv.clone();
    command_line.push(launch.flag.into());
    command_line.push(launch.request_json.into());
    if let Some(directory) = launch.screenshot_dir {
        if launch.launcher != HTML_REVIEWER || launch.flag != "--review" {
            return Err(Error::Usage("UI screenshots require an HTML diff review".into()));
        }
        command_line.extend(["--ui-screenshots".into(), directory.into()]);
    }
    if let Some(block) = launch.rex_block {
        command_line.extend(["--rex-block".into(), block.into()]);
    }
    let mut command = Command::new(&command_line[0]);
    command.args(&command_line[1..]).env(CLIENT_ENV, std::process::id().to_string());
    if let Some(path) = &launch.url_file {
        command.env(URL_FILE_ENV, os::os_path(path));
    }
    match &launch.answer_key_file {
        Some(path) => command.env(ANSWER_KEY_FILE_ENV, os::os_path(path)),
        None => command.env_remove(ANSWER_KEY_FILE_ENV),
    };
    let _guard = SignalGuard::install(&[libc::SIGINT, libc::SIGTERM]);
    if interrupted() {
        return Err(Error::Launcher(INTERRUPTION.into()));
    }
    let child = start(&mut command).map_err(|e| {
        Error::Launcher(format!("unable to run the reviewer: {}", os_error(&e, Some(command_line[0].as_bytes()))))
    })?;
    let Finished { status, output, diagnostics } =
        watch(child, launch.timeout, |pid| started(pid, &command_line)).map_err(|ended| match ended {
            Ended::Interrupted => Error::Launcher(INTERRUPTION.into()),
            Ended::TimedOut => Error::Launcher(launch.timed_out.into()),
            Ended::Failed(error) => error,
        })?;
    let code = status.code().unwrap_or_else(|| -status.signal().unwrap_or(0));
    if code != 0 {
        let text = String::from_utf8_lossy(&diagnostics);
        let text = py_strip(&text);
        return Err(Error::Launcher(if text.is_empty() {
            format!("the reviewer exited with code {code}")
        } else {
            text.to_string()
        }));
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shlex_matches_python_posix_mode() {
        assert_eq!(shlex_split(r#"a 'b c' "d \" e" f\ g"#).unwrap(), vec!["a", "b c", "d \" e", "f g"]);
        assert_eq!(shlex_split(r#""a\b""#).unwrap(), vec!["a\\b"]);
        assert_eq!(shlex_split("  ").unwrap(), Vec::<String>::new());
        assert!(shlex_split("'open").is_err());
    }
}

#[cfg(test)]
mod timeout_tests {
    use super::python_int;

    #[test]
    fn follows_python_int() {
        for (text, expected) in [
            ("5", Some(5)), ("+5", Some(5)), ("-5", Some(-5)), ("1_000", Some(1000)), ("007", Some(7)),
            ("+_5", None), ("_5", None), ("5_", None), ("1__0", None), ("+-5", None), ("", None), ("5s", None),
        ] {
            assert_eq!(python_int(text), expected, "{text:?}");
        }
    }
}
