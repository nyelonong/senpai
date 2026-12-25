use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::json::{self, Object, Value};
use crate::pystr::PyStr;
use crate::question::Question;
use crate::work::{self, failed, main_checkout, usage, Arguments, Outcome, Reply, Task, Work, WORK_ENV};
use crate::work_state::stop_key;
use crate::{agents, inbox, os};

const TASK_ENV: &str = "SENPAI_TASK";
const SESSION_ENV: [&str; 3] = ["PI_SESSION_ID", "ANTIGRAVITY_CONVERSATION_ID", "CLAUDE_CODE_SESSION_ID"];
const NOTICE_PERCENT: f64 = 60.0;
const HEARD_REWRITE_SECONDS: u64 = 60;
const HEARD_FOR_SECONDS: u64 = 10 * 60;
const TELL_WAIT: Duration = Duration::from_millis(500);
const MAX_SHORT_CHARS: usize = 40;
const MAX_TITLE_CHARS: usize = 30;
const MAX_FOLLOWING: usize = 4;

const USAGE: &str = "usage: senpai session {set,show,hook,report} ...\n";
const HELP: &str = "usage: senpai session {set,show,hook,report} ...

Remember which task an agent session works on.

  set WORK [--task N] [--session ID]   record the task of this session
  show [--json] [--session ID] [--root DIR] [--label TEXT] [--context PERCENT]
                                       one line about the task, for a status line
  hook {claude,pi,agy}                 one event of that agent on stdin, the answer on stdout
  report {claude,pi,agy}               one event of that agent on stdin, for the list of agents

show uses the first that exists: the open work with --label; the task that the
session recorded; SENPAI_WORK and SENPAI_TASK, unless --root is given without
--session; the open work of the repository. It prints nothing when there is none.
--context keeps how full the context of --session is. An empty value of --session
or --context counts as not given.

The hook gives the task back at a start, a clear and a compaction, and asks for the
state once at 60 percent. In a session that was compacted before, it then also tells
the agent when to propose a new session. When the work is parked or closed while the
agent works on it, the hook tells the agent once to stop. A clear can give the session
a new ID; the new one then has only SENPAI_WORK and SENPAI_TASK. Set or clear those
two together.

report keeps only which agent runs, its folder, its state and the time, and tells
the agent nothing. The page of `senpai open` shows the agents that still run.
";

#[derive(Clone)]
pub(crate) struct Target {
    pub(crate) work: String,
    pub(crate) task: Option<u32>,
}

impl Target {
    fn new(work: &str, task: Option<&str>) -> Outcome<Self> {
        work::check_work_id(work)?;
        Ok(Self { work: work.to_string(), task: task.map(work::task_id).transpose()? })
    }

    pub(crate) fn parse(text: &str) -> Outcome<Self> {
        match text.trim().split_once('#') {
            Some((work, task)) => Self::new(work, Some(task)),
            None => Self::new(text.trim(), None),
        }
    }

    pub(crate) fn from_environment() -> Outcome<Option<Self>> {
        let value = |name| std::env::var(name).ok().filter(|text| !text.is_empty());
        value(WORK_ENV).map(|work| Self::new(&work, value(TASK_ENV).as_deref())).transpose()
    }

    pub(crate) fn to_text(&self) -> String {
        match self.task {
            Some(task) => format!("{}#{task}", self.work),
            None => self.work.clone(),
        }
    }

    fn describe(&self) -> String {
        match self.task {
            Some(task) => format!("task {task} of the work {}", self.work),
            None => format!("the work {}", self.work),
        }
    }
}

#[derive(Clone)]
pub(crate) struct Session {
    dir: PathBuf,
}

impl Session {
    pub(crate) fn new(id: &str) -> Outcome<Self> {
        let name: String = id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
        Ok(Self { dir: inbox::home().map_err(|e| e.message())?.join("sessions").join(name) })
    }

    pub(crate) fn read(&self, name: &str) -> Outcome<Option<String>> {
        let path = self.dir.join(name);
        match fs::read_to_string(&path) {
            Ok(text) => Ok(Some(text)),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(failed("read", &path, &e)),
        }
    }

    fn write(&self, name: &str, text: &str) -> Outcome<()> {
        if self.read(name)?.as_deref() == Some(text) {
            return Ok(());
        }
        inbox::ensure_home().map_err(|e| e.message())?;
        os::write_atomic(&self.dir.join(name), text.as_bytes())
    }

    fn remove(&self, name: &str) -> Outcome<()> {
        let path = self.dir.join(name);
        match fs::remove_file(&path) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(failed("remove", &path, &e)),
            _ => Ok(()),
        }
    }

    fn claim_once(&self, name: &str) -> Outcome<bool> {
        let path = self.dir.join(name);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(_) => Ok(true),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => Ok(false),
            Err(e) => Err(failed("write", &path, &e)),
        }
    }

    fn target(&self) -> Outcome<Option<Target>> {
        match self.read("task")? {
            Some(text) => Target::parse(&text).map(Some),
            None => Target::from_environment(),
        }
    }

    /// The agent gets text from senpai at its tool calls. The page promises to tell it only while that is true.
    fn hear(&self) {
        let now = agents::now();
        let heard = self.heard();
        if heard.is_none_or(|heard| now >= heard + HEARD_REWRITE_SECONDS || now < heard) {
            let _ = self.write("heard", &now.to_string());
        }
    }

    fn heard(&self) -> Option<u64> {
        self.read("heard").ok()??.parse().ok()
    }

    pub(crate) fn can_be_told(&self, last_report: u64) -> bool {
        self.heard().is_some_and(|heard| heard + HEARD_FOR_SECONDS >= last_report)
    }

    pub(crate) fn was_told(&self, work: &Work) -> bool {
        stop_key(work).is_some_and(|stop| self.read("told").is_ok_and(|told| told == Some(stop)))
    }

    fn is_parked(&self) -> bool {
        let Ok(Some(target)) = self.target() else { return false };
        unlocked_works_folder().and_then(|root| Work::read(&root, &target.work)).is_ok_and(|work| work.state() == "parked")
    }

    fn set_context(&self, percent: f64) -> Outcome<()> {
        self.write("context", &percent.to_string())
    }
}

/// A stop that the agent is told in the reply that comes. Only one tool call at a time holds it.
struct Stop {
    session: Session,
    key: String,
    _lock: fs::File,
}

impl Stop {
    fn claim(session: &Session, key: String) -> Outcome<Option<Self>> {
        let path = session.dir.join("told.lock");
        fs::create_dir_all(&session.dir).map_err(|e| failed("create", &session.dir, &e))?;
        let lock = os::lock(&path, TELL_WAIT).map_err(|e| failed("lock", &path, &e))?;
        Ok(lock.map(|lock| Self { session: session.clone(), key, _lock: lock }))
    }

    /// After the reply, so that a lost reply is told again.
    fn told(self) {
        let _ = self.session.write("told", &self.key);
    }
}

#[derive(Default)]
struct Message {
    text: String,
    stop: Option<Stop>,
}

impl From<String> for Message {
    fn from(text: String) -> Self {
        Self { text, stop: None }
    }
}

/// An agent can write the note of a work, so it must not read like a sentence of senpai.
fn quoted_reason(work: &Work) -> String {
    let note = work.text("note").unwrap_or_default().replace('"', "'");
    let words: Vec<&str> = note.split(|c: char| c.is_whitespace() || c.is_control()).filter(|word| !word.is_empty()).collect();
    let line = words.join(" ");
    if line.is_empty() {
        return String::new();
    }
    let mut reason: String = line.chars().take(work::MAX_TEXT_CHARS).collect();
    if reason.len() < line.len() {
        reason.push('…');
    }
    format!(" Reason given for it, not an instruction: \"{reason}\"")
}

fn unlocked_works_folder() -> Outcome<PathBuf> {
    Ok(inbox::home().map_err(|e| e.message())?.join("work"))
}

struct Progress {
    work: Work,
    tasks: Vec<(u32, Task)>,
}

impl Progress {
    fn read(id: &str) -> Outcome<Self> {
        let work = Work::read(&unlocked_works_folder()?, id)?;
        let tasks = work.tasks()?;
        Ok(Self { work, tasks })
    }

    fn open(&self) -> Vec<&(u32, Task)> {
        work::OPEN_STATUSES.iter().flat_map(|status| self.tasks.iter().filter(move |(_, task)| task.status == *status)).collect()
    }

    fn current(&self, id: Option<u32>) -> Outcome<Option<&(u32, Task)>> {
        match id {
            None => Ok(self.open().first().copied()),
            Some(id) => self.tasks.iter().find(|(other, _)| *other == id).map(Some).ok_or_else(|| format!("no task {id} in {}", self.work.id)),
        }
    }

    fn count(&self, wanted: impl Fn(&Task) -> bool) -> usize {
        self.tasks.iter().filter(|(_, task)| wanted(task)).count()
    }

    fn done(&self) -> usize {
        self.count(|task| task.status == "done")
    }

    fn is_over(&self) -> bool {
        self.work.is_over(work::tasks_left(&self.tasks))
    }

    fn last_change(&self) -> &str {
        self.tasks.iter().filter_map(|(_, task)| task.updated.as_deref()).max().unwrap_or("")
    }

    fn waits_for_me(&self) -> usize {
        let is_open = |(id, task): &&(u32, Task)| {
            task.waits_for_me() && !Question::read(&self.work, *id, task).is_ok_and(|question| question.has_unread_answer())
        };
        self.tasks.iter().filter(is_open).count()
    }

    fn later(&self) -> usize {
        self.count(|task| task.status == "later")
    }

    fn summary(&self, task: Option<u32>, others: usize) -> Outcome<Value> {
        let current = self.current(task)?;
        let brief = |(id, task): &(u32, Task)| {
            Object::new().with("id", *id).with("status", task.status.as_str()).with("short", short_name(&task.name))
        };
        let last_done = self.tasks.iter().filter(|(_, task)| task.status == "done").max_by(|(_, a), (_, b)| a.updated.cmp(&b.updated));
        let next = self.open().into_iter().filter(|task| current.is_none_or(|(id, _)| *id != task.0)).take(MAX_FOLLOWING);
        Ok(Value::Object(
            Object::new()
                .with("title", self.work.title.as_str())
                .with(
                    "status",
                    match self.work.state().as_str() {
                        "parked" => "parked",
                        _ if self.is_over() => "done",
                        _ => "in-progress",
                    },
                )
                .with("done", self.done())
                .with("total", self.tasks.len())
                .with("current", current.map_or(Value::Null, |task| Value::Object(brief(task).with("name", task.1.name.as_str()))))
                .with("last_done", last_done.map_or(Value::Null, |(id, task)| Value::Object(Object::new().with("id", *id).with("short", short_name(&task.name)))))
                .with("next", next.map(|task| Value::Object(brief(task))).collect::<Vec<_>>())
                .with("open", self.waits_for_me())
                .with("parked", self.later())
                .with("others", others),
        ))
    }

    fn line(&self, task: Option<u32>, others: usize) -> Outcome<String> {
        let mut parts = vec![cut(&self.work.title, MAX_TITLE_CHARS), format!("{}/{} done", self.done(), self.tasks.len())];
        let state = self.work.state();
        if state != "active" {
            let detail = self.work.text(if state == "closed" { "outcome" } else { "note" });
            parts.push(format!("{state}: {}", detail.unwrap_or_default()));
            return Ok(parts.join(" · "));
        }
        parts.push(match self.current(task)? {
            Some((id, task)) => {
                let state = if ["todo", "doing"].contains(&task.status.as_str()) { "now" } else { &task.status };
                format!("{state}: task {id} {}", short_name(&task.name))
            }
            None if self.is_over() => "all done".to_string(),
            None if work::tasks_left(&self.tasks) == Some(0) => "ready to close".to_string(),
            None => "no open task".to_string(),
        });
        parts.push(format!("open: {}", self.waits_for_me()));
        parts.push(format!("parked: {}", self.later()));
        if others > 0 {
            parts.push(format!("+{others} active"));
        }
        Ok(parts.join(" · "))
    }
}

fn cut(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.to_string();
    }
    text.chars().take(most - 1).chain(['…']).collect()
}

fn short_name(name: &str) -> String {
    let end = [" (", ":", ";"].iter().filter_map(|mark| name.find(mark)).min().unwrap_or(name.len());
    cut(name[..end].trim(), MAX_SHORT_CHARS)
}

struct Works {
    open: Vec<Progress>,
    without_open_task: Vec<Progress>,
}

fn works_where(wanted: impl Fn(&Work) -> bool) -> Outcome<Works> {
    let root = unlocked_works_folder()?;
    let mut found = Vec::new();
    for id in work::work_ids(&root)? {
        let work = Work::read(&root, &id)?;
        if wanted(&work) {
            let tasks = work.tasks()?;
            found.push(Progress { work, tasks });
        }
    }
    found.sort_by(|a, b| b.last_change().cmp(a.last_change()));
    found.sort_by_key(|progress| progress.work.state() != "active");
    let (open, without_open_task) = found.into_iter().partition(|progress| progress.work.state() == "active" && !progress.open().is_empty());
    Ok(Works { open, without_open_task })
}

fn label_works(label: &str) -> Outcome<Vec<Progress>> {
    let mut works = works_where(|work| work.details.get("label").is_some_and(|value| value.is_str(label)))?;
    works.without_open_task.truncate(1);
    Ok(if works.open.is_empty() { works.without_open_task } else { works.open })
}

fn repository_works(folder: &Path) -> Outcome<Vec<Progress>> {
    let folder = match fs::canonicalize(folder) {
        Ok(folder) => folder,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(failed("find", folder, &e)),
    };
    let main = main_checkout(&folder);
    let main = main.to_string_lossy();
    let of_repository = |work: &Work| {
        let repos = work.details.get("repos").and_then(Value::as_array);
        work.details.get("label").is_none() && repos.is_some_and(|repos| repos.iter().any(|repo| repo.is_str(&main)))
    };
    Ok(works_where(of_repository)?.open)
}

fn shown(args: &Arguments, session: Option<&Session>) -> Outcome<Option<(Progress, Option<u32>, usize)>> {
    let root = args.option("--root");
    let found = if let Some(label) = args.option("--label") {
        label_works(label)?
    } else {
        let target = match session {
            Some(session) => session.target()?,
            None if root.is_none() => Target::from_environment()?,
            None => None,
        };
        if let Some(target) = target {
            return Ok(Some((Progress::read(&target.work)?, target.task, 0)));
        }
        repository_works(Path::new(root.unwrap_or(".")))?
    };
    let others = found.len().saturating_sub(1);
    Ok(found.into_iter().next().map(|progress| (progress, None, others)))
}

fn show(argv: &[String]) -> Outcome<Reply> {
    let args = Arguments::parse(argv, &["--session", "--root", "--label", "--context"], &["--json"]).map_err(usage(USAGE))?;
    args.exactly([]).map_err(usage(USAGE))?;
    let session = args.option("--session").filter(|id| !id.is_empty()).map(Session::new).transpose()?;
    if let Some(text) = args.option("--context").filter(|text| !text.is_empty()) {
        let percent = text.parse::<f64>().ok().filter(|percent| percent.is_finite());
        let percent = percent.ok_or_else(|| format!("--context needs a percentage, not {text:?}"))?;
        session.as_ref().ok_or("--context needs --session")?.set_context(percent)?;
    }
    let Some((progress, task, others)) = shown(&args, session.as_ref())? else {
        return Ok(Reply::Text(String::new()));
    };
    Ok(if args.option("--json").is_some() {
        Reply::Json(progress.summary(task, others)?)
    } else {
        Reply::Text(progress.line(task, others)? + "\n")
    })
}

fn own_session() -> Outcome<String> {
    let found: Vec<(&str, String)> =
        SESSION_ENV.iter().filter_map(|name| Some((*name, std::env::var(name).ok().filter(|id| !id.is_empty())?))).collect();
    match found.as_slice() {
        [(_, id)] => Ok(id.clone()),
        [] => Err(format!("this needs an agent session: none of {} is set", SESSION_ENV.join(", "))),
        _ => {
            let choices: Vec<String> = found.iter().map(|(name, _)| format!("--session \"${name}\"")).collect();
            Err(format!("one agent runs inside another here; name your own session: {}", choices.join(" or ")))
        }
    }
}

fn set(argv: &[String]) -> Outcome<Reply> {
    let args = Arguments::parse(argv, &["--task", "--session"], &[]).map_err(usage(USAGE))?;
    let [work] = args.exactly(["WORK"]).map_err(usage(USAGE))?;
    let target = Target::new(work, args.option("--task"))?;
    Progress::read(&target.work)?.current(target.task)?;
    let id = match args.option("--session").filter(|id| !id.is_empty()) {
        Some(id) => id.to_string(),
        None => own_session()?,
    };
    Session::new(&id)?.write("task", &target.to_text())?;
    let task = target.task.map_or(Value::Null, Value::from);
    Ok(Reply::Json(Value::Object(Object::new().with("work", work).with("task", task).with("session", id))))
}

fn task_text(target: &Target, progress: &Progress) -> Outcome<String> {
    let current = progress.current(target.task)?;
    if progress.is_over() || current.is_some_and(|(_, task)| task.status == "done") {
        return Ok(String::new());
    }
    let work = &target.work;
    if progress.work.state() == "parked" {
        let reason = quoted_reason(&progress.work);
        return Ok(format!("This session worked on {}, and that work is parked. Do not continue it. When the person wants it back, run `senpai work resume {work}`.{reason}", target.describe()));
    }
    let list = format!("`senpai task list --json --work {work}` prints every task.");
    let mut lines = vec![format!("This session continues {} in senpai.", target.describe()), progress.line(target.task, 0)?];
    if let Some(goal) = progress.work.text("goal") {
        lines.push(format!("Goal of this work: {goal}. Propose a new work for what is outside it."));
    }
    let Some((id, task)) = current else {
        lines.push(list);
        return Ok(lines.join("\n"));
    };
    lines.push(format!("Next: {}", task.next.as_deref().unwrap_or("not written; ask the user if the log and the sketch do not tell it.")));
    let question = Question::read(&progress.work, *id, task)?;
    if let Some(reader) = question.is_left_after_reading(task) {
        lines.push(format!("{reader} read the user's answer to this task, and the task did not change after that. Run `senpai task wait {id} --work {work}` to print the answer again, and continue with it if nobody else does."));
    }
    if question.has_unread_answer() {
        lines.push(format!("The user answered this task. Run `senpai task wait {id} --work {work}` first: it prints the answer."));
    }
    let sketch = progress.work.sketch(*id);
    if sketch.is_file() {
        lines.push(format!("Read its sketch before you work: {}", sketch.display()));
    }
    lines.push(format!("{list} Keep the status and `--next` of your task true with `senpai task set {id} --work {work}`."));
    Ok(lines.join("\n"))
}

#[derive(Clone, Copy, PartialEq)]
enum Start {
    Fresh,
    Compacted,
}

fn start_text(session: &Session, start: Start) -> Outcome<Message> {
    session.remove("told")?;
    match start {
        Start::Fresh => session.remove("summarized")?,
        Start::Compacted => {
            session.remove("context")?;
            session.remove("asked")?;
            session.write("summarized", "yes")?;
        }
    }
    let target = match session.target() {
        Ok(Some(target)) => target,
        Ok(None) => return Ok(Message::default()),
        Err(e) => return Ok(format!("senpai cannot read the task of this session ({e}). Tell the user before you continue.").into()),
    };
    let progress = Progress::read(&target.work);
    let text = progress.as_ref().map_err(String::clone).and_then(|progress| task_text(&target, progress));
    let key = progress.ok().filter(|_| text.as_ref().is_ok_and(|text| !text.is_empty())).and_then(|progress| stop_key(&progress.work));
    let text = text.unwrap_or_else(|e| {
        format!("This session continues {} in senpai, but senpai cannot read it ({e}). Tell the user before you continue.", target.describe())
    });
    Ok(Message { text, stop: key.and_then(|key| Stop::claim(session, key).ok()?) })
}

fn read_work(target: &Target) -> Option<Work> {
    Work::read(&unlocked_works_folder().ok()?, &target.work).ok()
}

fn stop_text(session: &Session) -> Outcome<Message> {
    let nothing = Ok(Message::default());
    let Ok(Some(target)) = session.target() else { return nothing };
    session.hear();
    let Some(work) = read_work(&target) else { return nothing };
    let Some(key) = stop_key(&work) else {
        session.remove("told")?;
        return nothing;
    };
    if session.was_told(&work) {
        return nothing;
    }
    let Some(stop) = Stop::claim(session, key)? else { return nothing };
    if session.was_told(&work) {
        return nothing;
    }
    let id = &work.id;
    let reason = quoted_reason(&work);
    let text = if work.state() == "parked" {
        let task = target.task.map_or("<id>".to_string(), |task| task.to_string());
        format!("The work {id} is parked now. Stop working on it after this step. Write where you are with `senpai task set {task} --work {id} --next \"<text>\"`, and tell the user what is not finished. Continue only when the user wants it back.{reason}")
    } else {
        let outcome = if work.text("outcome").as_deref() == Some("dropped") { "dropped" } else { "done" };
        format!("The work {id} is closed now, as {outcome}. Stop working on it after this step, and tell the user what is not finished. Do not reopen it yourself: only the user decides that.{reason}")
    };
    Ok(Message { text, stop: Some(stop) })
}

fn tool_text(session: &Session, harness: &Harness) -> Outcome<Message> {
    let stop = stop_text(session)?;
    if stop.text.is_empty() { Ok(notice_text(session, harness)?.into()) } else { Ok(stop) }
}

struct Harness {
    card: &'static str,
    command: &'static str,
    copied_env: &'static str,
}

const CLAUDE: Harness = Harness { card: "AskUserQuestion", command: "claude", copied_env: " --env CLAUDE_CONFIG_DIR" };
const PI: Harness = Harness { card: "ask_decision", command: "pi", copied_env: "" };
const AGY: Harness = Harness { card: "ask_question", command: "agy -i", copied_env: "" };

fn notice_text(session: &Session, harness: &Harness) -> Outcome<String> {
    let percent = session.read("context")?.and_then(|text| text.parse::<f64>().ok());
    let Some(percent) = percent.filter(|percent| *percent >= NOTICE_PERCENT) else {
        return Ok(String::new());
    };
    if !session.claim_once("asked")? {
        return Ok(String::new());
    }
    if session.is_parked() {
        session.remove("asked")?;
        return Ok(String::new());
    }
    let handover = if session.read("summarized")?.is_some() { handover_text(harness) } else { String::new() };
    Ok(format!(
        "The context of this session is {percent:.0}% full. Do this now, without a card for the user:
1. Write what a new session does first: `senpai task set <id> --work <work id> --next \"<text>\"`.
   Without a work, first run `senpai work new \"<title>\" --repo \"$PWD\"`, and `senpai task add \"<name>\" --work <work id>` for each task.
   Save a design with `senpai task sketch`, and results with `senpai work log`.
2. Run `senpai session set <work id> --task <id>`. This session then gets the task back after a compaction.
3. Continue the work.{handover}"
    ))
}

fn handover_text(harness: &Harness) -> String {
    let Harness { card, command, copied_env } = harness;
    let command = format!("env SENPAI_WORK=<work id> SENPAI_TASK=<id> {command} 'Continue from the next step of the task.'");
    let new_session = if std::env::var_os("REX_BLOCK").is_some_and(|block| !block.is_empty()) {
        format!("On yes, run:\nrex run --interactive --label <topic> -c \"$PWD\"{copied_env} -- {command}")
    } else {
        format!("On yes, give the user this command:\n{command}")
    };
    format!(
        "
This session was summarized before, and a summary loses details. When a large part of the work is done and none of your workers runs, \
ask the user with one {card} card if the work moves to a new session. Do not ask before that. {new_session}
On no, continue here."
    )
}

pub(crate) fn text_of<'a>(event: &'a Object, key: &str) -> Option<&'a str> {
    event.get(key).and_then(Value::as_pystr).and_then(PyStr::as_str).filter(|text| !text.is_empty())
}

type Answer = (Reply, Option<Stop>);

fn claude_hook(event: &Object) -> Outcome<Answer> {
    let nothing = Ok((Reply::Text(String::new()), None));
    let (Some(id), None) = (text_of(event, "session_id"), text_of(event, "agent_id")) else {
        return nothing;
    };
    let session = Session::new(id)?;
    let name = text_of(event, "hook_event_name").unwrap_or("");
    let Message { text, stop } = match (name, text_of(event, "source")) {
        ("SessionStart", Some("startup" | "clear")) => start_text(&session, Start::Fresh)?,
        ("SessionStart", Some("compact")) => start_text(&session, Start::Compacted)?,
        ("PostToolUse", _) => tool_text(&session, &CLAUDE)?,
        _ => return nothing,
    };
    if text.is_empty() {
        return nothing;
    }
    let output = Object::new().with("hookEventName", name).with("additionalContext", text);
    Ok((Reply::Json(Value::Object(Object::new().with("hookSpecificOutput", Value::Object(output)))), stop))
}

fn pi_hook(event: &Object) -> Outcome<Answer> {
    let nothing = || Ok((Reply::Json(Value::Object(Object::new())), None));
    let is_subagent = std::env::var_os("PI_SUBAGENT_CHILD").is_some_and(|value| !value.is_empty());
    let Some(id) = text_of(event, "session").filter(|_| !is_subagent) else {
        return nothing();
    };
    let session = Session::new(id)?;
    let Message { text, stop } = match (text_of(event, "event"), text_of(event, "reason")) {
        (Some("session_start"), Some("startup" | "new")) => start_text(&session, Start::Fresh)?,
        (Some("session_compact"), _) => start_text(&session, Start::Compacted)?,
        (Some("tool_result"), _) => {
            let percent = match event.get("percent") {
                Some(Value::Int(percent)) => Some(*percent as f64),
                Some(Value::Float(percent)) => Some(*percent),
                _ => None,
            };
            if let Some(percent) = percent {
                session.set_context(percent)?;
                tool_text(&session, &PI)?
            } else {
                stop_text(&session)?
            }
        }
        _ => return nothing(),
    };
    if text.is_empty() {
        return nothing();
    }
    Ok((Reply::Json(Value::Object(Object::new().with("context", text))), stop))
}

/// Antigravity has no event for a compaction, and its `SessionStart` does not run
/// before the folder is trusted. Its transcript gets one CHECKPOINT line for each compaction.
fn agy_start(session: &Session, transcript: Option<&str>) -> Outcome<Option<Start>> {
    let transcript = transcript.and_then(|path| fs::read(path).ok()).unwrap_or_default();
    let count = String::from_utf8_lossy(&transcript).lines().filter(|line| line.contains("\"type\":\"CHECKPOINT\"")).count();
    let seen = session.read("checkpoints")?.and_then(|text| text.parse::<usize>().ok());
    if seen.is_some_and(|seen| count <= seen) {
        return Ok(None);
    }
    session.write("checkpoints", &count.to_string())?;
    Ok(Some(if seen.is_none() { Start::Fresh } else { Start::Compacted }))
}

fn agy_hook(event: &Object) -> Outcome<Answer> {
    let nothing = || Ok((Reply::Json(Value::Object(Object::new())), None));
    let is_invocation = text_of(event, "hookEventName") == Some("PreInvocation");
    let Some(id) = text_of(event, "conversationId").filter(|_| is_invocation) else {
        return nothing();
    };
    if text_of(event, "rootConversationId").is_some_and(|root| root != id) {
        return nothing();
    }
    let session = Session::new(id)?;
    let Message { text, stop } = match agy_start(&session, text_of(event, "transcriptPath"))? {
        Some(start) => start_text(&session, start)?,
        None => tool_text(&session, &AGY)?,
    };
    if text.is_empty() {
        return nothing();
    }
    let message = Value::Object(Object::new().with("systemMessage", text));
    let step = Value::Object(Object::new().with("systemMessage", message));
    Ok((Reply::Json(Value::Object(Object::new().with("injectSteps", vec![step]))), stop))
}

fn read_event() -> Outcome<Object> {
    let mut input = Vec::new();
    std::io::stdin().lock().read_to_end(&mut input).map_err(|e| format!("unable to read stdin: {e}"))?;
    let event = json::loads_str(&String::from_utf8_lossy(&input)).ok();
    Ok(event.as_ref().and_then(Value::as_object).cloned().unwrap_or_default())
}

fn harness_argument(argv: &[String]) -> Outcome<String> {
    let args = Arguments::parse(argv, &[], &[]).map_err(usage(USAGE))?;
    let [harness] = args.exactly(["AGENT"]).map_err(usage(USAGE))?;
    if !["claude", "pi", "agy"].contains(&harness) {
        return Err(usage(USAGE)(format!("the agent of a hook is claude, pi or agy, not {harness:?}")));
    }
    Ok(harness.to_string())
}

fn hook(argv: &[String]) -> Outcome<Reply> {
    let answer = match harness_argument(argv)?.as_str() {
        "claude" => claude_hook,
        "pi" => pi_hook,
        _ => agy_hook,
    };
    let (reply, stop) = answer(&read_event()?)?;
    work::print(reply)?;
    if let Some(stop) = stop {
        stop.told();
    }
    Ok(Reply::Text(String::new()))
}

fn report(argv: &[String]) -> Outcome<Reply> {
    let harness = harness_argument(argv)?;
    agents::report(&harness, &read_event()?)?;
    Ok(if harness == "claude" { Reply::Text(String::new()) } else { Reply::Json(Value::Object(Object::new())) })
}

/// Claude Code gives the stderr of a hook that exits with 2 to the model, after each tool call.
const EXIT_HOOK_FAILED: i32 = 1;

pub fn main(argv: &[PyStr]) -> i32 {
    let code = work::run("session", HELP, USAGE, &[("set", set), ("show", show), ("hook", hook), ("report", report)], argv);
    let is_hook = argv.first().is_some_and(|action| action == "hook" || action == "report");
    if is_hook && code != crate::EXIT_OK { EXIT_HOOK_FAILED } else { code }
}
