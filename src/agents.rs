use std::collections::HashMap;
use std::fs;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::json::{self, Object, Value};
use crate::process;
use crate::session::{text_of, Session, Target};
use crate::work::{failed, main_checkout, Outcome, Work};
use crate::{inbox, os};

const REPORTS: &str = "agents";
pub(crate) const SHELLS: [&str; 6] = ["sh", "bash", "zsh", "dash", "fish", "ksh"];
const UNCHANGED_REWRITE_SECONDS: u64 = 60;
const LOCK_WAIT: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, PartialEq, Debug)]
enum State {
    Ready,
    Working,
    Asking,
    Done,
}

const STATES: [(State, &str); 4] = [(State::Ready, "ready"), (State::Working, "working"), (State::Asking, "asking"), (State::Done, "done")];

impl State {
    fn name(self) -> &'static str {
        STATES.iter().find(|(state, _)| *state == self).map_or("", |(_, name)| name)
    }
}

enum Change {
    To(State),
    /// Subagents share the session, and one can work while another waits for an answer.
    Asks { asker: String },
    AsksUnlessKnown { asker: String },
    Settled { asker: String, state: State },
    /// Claude Code also ends helpers of its own after a turn, which changes nothing.
    Withdrawn { asker: String },
    End,
}

struct Agent {
    id: &'static str,
    name: &'static str,
    session_key: &'static str,
    change: fn(&Object) -> Option<Change>,
}

const AGENTS: [Agent; 3] = [
    Agent { id: "claude", name: "Claude Code", session_key: "session_id", change: claude_change },
    Agent { id: "pi", name: "Pi", session_key: "session", change: pi_change },
    Agent { id: "agy", name: "Antigravity", session_key: "conversationId", change: agy_change },
];

fn claude_change(event: &Object) -> Option<Change> {
    let detail = |key| text_of(event, key).unwrap_or_default();
    let asker = detail("agent_id").to_string();
    Some(match text_of(event, "hook_event_name")? {
        "SessionStart" if ["resume", "fork"].contains(&detail("source")) => Change::To(State::Done),
        "SessionStart" if detail("source") != "compact" => Change::To(State::Ready),
        "UserPromptSubmit" | "PostToolBatch" => Change::Settled { asker, state: State::Working },
        "SubagentStop" => Change::Withdrawn { asker },
        "PermissionRequest" => Change::Asks { asker },
        "PreToolUse" if ["AskUserQuestion", "ExitPlanMode"].contains(&detail("tool_name")) => Change::Asks { asker },
        "Notification" if ["permission_prompt", "elicitation_dialog", "elicitation_url_dialog"].contains(&detail("notification_type")) => {
            Change::AsksUnlessKnown { asker }
        }
        "Stop" | "StopFailure" => Change::Settled { asker, state: State::Done },
        "Interrupt" => Change::To(State::Done),
        "SessionEnd" => Change::End,
        _ => return None,
    })
}

fn pi_change(event: &Object) -> Option<Change> {
    if std::env::var_os("PI_SUBAGENT_CHILD").is_some_and(|value| !value.is_empty()) {
        return None;
    }
    Some(match text_of(event, "event")? {
        "session_start" if ["resume", "reload", "fork"].contains(&text_of(event, "reason").unwrap_or_default()) => Change::To(State::Done),
        "session_start" => Change::To(State::Ready),
        "ui_prompt_end" if matches!(event.get("idle"), Some(Value::Bool(true))) => Change::To(State::Done),
        "agent_start" | "ui_prompt_end" => Change::To(State::Working),
        "ui_prompt_start" => Change::To(State::Asking),
        "agent_settled" => Change::To(State::Done),
        "session_shutdown" if text_of(event, "reason") != Some("reload") => Change::End,
        _ => return None,
    })
}

/// Antigravity has no event for a permission question, so that one is not seen.
fn agy_change(event: &Object) -> Option<Change> {
    if text_of(event, "rootConversationId").is_some_and(|root| text_of(event, "conversationId") != Some(root)) {
        return None;
    }
    let tool = event.get("toolCall").and_then(Value::as_object).and_then(|call| text_of(call, "name"));
    let background = matches!(event.get("fullyIdle"), Some(Value::Bool(false)));
    Some(match text_of(event, "hookEventName")? {
        "PreInvocation" => Change::To(State::Working),
        "PreToolUse" if tool == Some("ask_question") => Change::To(State::Asking),
        "PostToolUse" if tool == Some("ask_question") => Change::To(State::Working),
        "Stop" if background => Change::To(State::Working),
        "Stop" => Change::To(State::Done),
        _ => return None,
    })
}

struct Report {
    agent: String,
    session: String,
    askers: Vec<String>,
    folder: String,
    state: String,
    at: u64,
    target: Option<Target>,
}

impl Report {
    fn parse(text: &str) -> Option<Self> {
        let value = json::loads_str(text).ok()?;
        let value = value.as_object()?;
        let number = |key| match value.get(key) {
            Some(Value::Int(number)) => u64::try_from(*number).ok(),
            _ => None,
        };
        let text = |key| text_of(value, key).map(str::to_string);
        Some(Self {
            agent: text("agent")?,
            session: text("session")?,
            askers: value.get("askers")?.as_array()?.iter().filter_map(|asker| Some(asker.as_pystr()?.display())).collect(),
            folder: text("folder")?,
            state: text("state")?,
            at: number("at")?,
            target: text("target").and_then(|target| Target::parse(&target).ok()),
        })
    }

    fn to_text(&self) -> String {
        let value = Object::new()
            .with("agent", self.agent.as_str())
            .with("session", self.session.as_str())
            .with("askers", self.askers.iter().map(|asker| asker.as_str().into()).collect::<Vec<Value>>())
            .with("folder", self.folder.as_str())
            .with("state", self.state.as_str())
            .with("at", Value::Int(self.at.into()))
            .with("target", self.target.as_ref().map(Target::to_text));
        json::dumps(&Value::Object(value), json::COMPACT)
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs())
}

fn own_agent() -> Option<(u32, u64)> {
    let mut pid = std::os::unix::process::parent_id();
    while pid > 1 {
        let found = process::find(pid)?;
        if !SHELLS.contains(&found.name.trim_start_matches('-')) {
            return Some((pid, found.started));
        }
        pid = found.parent;
    }
    None
}

fn folder() -> Outcome<PathBuf> {
    Ok(inbox::home().map_err(|e| e.message())?.join(REPORTS))
}

/// None when another process holds the lock for too long. One lost report is
/// better than an agent that waits.
fn lock(folder: &Path) -> Outcome<Option<fs::File>> {
    inbox::ensure_home().map_err(|e| e.message())?;
    fs::create_dir_all(folder).map_err(|e| failed("create", folder, &e))?;
    let path = folder.join("lock");
    let file = fs::File::options().create(true).truncate(false).write(true).open(&path).map_err(|e| failed("open", &path, &e))?;
    let deadline = Instant::now() + LOCK_WAIT;
    // SAFETY: flock on a descriptor that `file` owns; closing it releases the lock.
    while unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        let error = std::io::Error::last_os_error();
        if error.kind() != std::io::ErrorKind::WouldBlock {
            return Err(failed("lock", &path, &error));
        }
        if Instant::now() >= deadline {
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    Ok(Some(file))
}

pub(crate) fn report(agent: &str, event: &Object) -> Outcome<()> {
    let agent = AGENTS.iter().find(|known| known.id == agent).ok_or("unknown agent")?;
    let (Some(session), Some(change)) = (text_of(event, agent.session_key), (agent.change)(event)) else { return Ok(()) };
    let (pid, started) = own_agent().ok_or("the agent of this hook is gone")?;
    let reports = folder()?;
    let path = reports.join(format!("{pid}-{started}"));
    let Some(_lock) = lock(&reports)? else { return Ok(()) };
    let before = fs::read_to_string(&path).ok().and_then(|text| Report::parse(&text)).filter(|report| report.session == session);
    let mut askers = before.as_ref().map(|before| before.askers.clone()).unwrap_or_default();
    let state = match change {
        Change::End if before.is_some() => return fs::remove_file(&path).map_err(|e| failed("remove", &path, &e)),
        Change::End => return Ok(()),
        Change::To(state) => {
            askers.clear();
            state
        }
        Change::AsksUnlessKnown { .. } if !askers.is_empty() => return Ok(()),
        Change::Withdrawn { asker } if !askers.contains(&asker) => return Ok(()),
        Change::Asks { asker } | Change::AsksUnlessKnown { asker } => {
            if !askers.contains(&asker) {
                askers.push(asker);
            }
            State::Asking
        }
        Change::Settled { asker, .. } | Change::Withdrawn { asker } if askers.iter().any(|other| *other != asker) => {
            askers.retain(|other| *other != asker);
            return keep_waiting(&path, before, askers);
        }
        Change::Settled { state, .. } => {
            askers.clear();
            state
        }
        Change::Withdrawn { .. } => {
            askers.clear();
            State::Working
        }
    };
    if before.is_none() {
        forget_ended_agents(&reports);
    }
    let at = now();
    let is_unchanged = |before: &Report| before.state == state.name() && before.askers == askers;
    if before.as_ref().is_some_and(|before| is_unchanged(before) && at < before.at + UNCHANGED_REWRITE_SECONDS) {
        return Ok(());
    }
    let folder = std::env::var("CLAUDE_PROJECT_DIR").ok().filter(|folder| agent.id == "claude" && !folder.is_empty());
    let folder = folder.or_else(|| text_of(event, "cwd").map(str::to_string)).unwrap_or_else(|| "/".to_string());
    let target = Target::from_environment().ok().flatten();
    let report = Report { agent: agent.id.to_string(), session: session.to_string(), askers, folder, state: state.name().to_string(), at, target };
    os::write_atomic(&path, report.to_text().as_bytes())
}

/// The time stays the one of the question that is still open.
fn keep_waiting(path: &Path, before: Option<Report>, askers: Vec<String>) -> Outcome<()> {
    match before {
        Some(before) if before.askers != askers => os::write_atomic(path, Report { askers, ..before }.to_text().as_bytes()),
        _ => Ok(()),
    }
}

pub(crate) fn is_running(name: &str) -> Option<bool> {
    let (pid, started) = name.split_once('-')?;
    let (pid, started) = (pid.parse().ok()?, started.parse::<u64>().ok()?);
    Some(process::find(pid).is_some_and(|found| found.started == started))
}

fn files(folder: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = fs::read_dir(folder) else { return Vec::new() };
    entries.filter_map(|entry| entry.ok()).filter_map(|entry| Some((entry.file_name().into_string().ok()?, entry.path()))).collect()
}

fn forget_ended_agents(folder: &Path) {
    for (name, path) in files(folder) {
        if is_running(&name) == Some(false) {
            let _ = fs::remove_file(path);
        }
    }
}

pub(crate) struct LastReport {
    pub agent: &'static str,
    pub at: u64,
}

pub(crate) type Reports = HashMap<String, LastReport>;

pub(crate) fn name_of(id: &str) -> Option<&'static str> {
    AGENTS.iter().find(|agent| agent.id == id).map(|agent| agent.name)
}

pub(crate) fn reports() -> Outcome<Reports> {
    let read = |(name, path): (String, PathBuf)| {
        let report = Report::parse(&fs::read_to_string(path).ok()?)?;
        Some((name, LastReport { agent: name_of(&report.agent)?, at: report.at }))
    };
    Ok(files(&folder()?).into_iter().filter_map(read).collect())
}

pub(crate) fn list(works: &Path) -> Outcome<Vec<Value>> {
    let mut running = files(&folder()?)
        .into_iter()
        .filter(|(name, _)| is_running(name) == Some(true))
        .filter_map(|(name, path)| Some((name, Report::parse(&fs::read_to_string(path).ok()?)?)))
        .collect::<Vec<_>>();
    running.sort_by_key(|(name, report)| (std::cmp::Reverse(report.at / 60), name.clone()));
    let now = now();
    Ok(running.into_iter().filter_map(|(_, report)| shown(works, report, now)).map(Value::Object).collect())
}

fn shown(works: &Path, report: Report, now: u64) -> Option<Object> {
    let agent = AGENTS.iter().find(|agent| agent.id == report.agent)?;
    STATES.iter().find(|(_, name)| *name == report.state)?;
    let recorded = Session::new(&report.session).ok().and_then(|session| session.read("task").ok()?).and_then(|text| Target::parse(&text).ok());
    let target = recorded.or(report.target);
    let work = target.as_ref().and_then(|target| Work::read(works, &target.work).ok());
    let task = work.as_ref().zip(target.and_then(|target| target.task));
    let task = task.and_then(|(work, id)| Some(Object::new().with("id", id).with("name", work.task(id).ok()?.name)));
    let project = main_checkout(Path::new(&report.folder));
    let project = project.file_name().unwrap_or(project.as_os_str()).to_string_lossy().into_owned();
    Some(
        Object::new()
            .with("agent", agent.name)
            .with("project", project)
            .with("state", report.state)
            .with("minutes", Value::Int((now.saturating_sub(report.at) / 60).into()))
            .with("work", work.map_or(Value::Null, |work| Value::Object(Object::new().with("id", work.id).with("title", work.title))))
            .with("task", task.map_or(Value::Null, Value::Object)),
    )
}
