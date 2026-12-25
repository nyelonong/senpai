use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::config::{Config, WorkRules};
use crate::json::{self, Object, Value};
use crate::pystr::PyStr;
use crate::question::{self, Answer, Question};
use crate::{diag, inbox, os, yaml};

pub(crate) const WORK_ENV: &str = "SENPAI_WORK";
const STATUSES: [&str; 6] = ["todo", "doing", "waiting", "blocked", "later", "done"];
pub(crate) const OPEN_STATUSES: [&str; 4] = ["doing", "todo", "waiting", "blocked"];
const OUTCOMES: [&str; 2] = ["done", "dropped"];
const MAX_TEXT_CHARS: usize = 200;
const LINE_NAME_CHARS: usize = 45;
const MAX_NEXT_CHARS: usize = 1000;
const MAX_SKETCH_BYTES: u64 = 256 * 1024;
pub(crate) const LONG_SKETCH_LINES: usize = 60;
const MAX_ATTACHMENT_BYTES: u64 = 20 * 1024 * 1024;

const WORK_USAGE: &str = "usage: senpai work {new,set,park,resume,close,list,log} ...\n";
const WORK_HELP: &str = "usage: senpai work {new,set,park,resume,close,list,log} ...

Keep the tasks of each piece of work in senpai's private folder.

  new TITLE [--goal TEXT] [--repo DIR]... [--label TEXT]
                                   create a piece of work; prints {\"work\": ID}
  set ID [--title TEXT] [--goal TEXT]
  park ID --note TEXT              put it aside, with the reason
  resume ID                        make a parked or closed work active again
  close ID --outcome done          the goal is reached; no open task is left
  close ID --outcome dropped --note TEXT
                                   stop it, with the reason
  list [--json]                    each piece of work and its progress
  log TEXT [--work ID]             add an entry to log.jsonl

--goal says in one line when the work is finished.
--work defaults to SENPAI_WORK.

The global config can hold rules; without them nothing is limited or asked:
  work:
    max_active: 3                  no work starts or reopens once 3 are active
    close_questions:               close needs one --answer TEXT for each, in order
      - What still runs, and who owns it?
";
pub(crate) const TASK_USAGE: &str = "usage: senpai task {add,set,sketch,attach,list,wait} ...\n";
const TASK_HELP: &str = "usage: senpai task {add,set,sketch,attach,list,wait} ... [--work ID]

Change or list the tasks of one piece of work. --work defaults to SENPAI_WORK.

  add NAME [FIELD]...              add a task; prints {\"work\": ID, \"task\": N}
  set ID [--name NAME] [FIELD]...  change a task
  sketch ID FILE                   save its sketch, Markdown with mermaid; - reads stdin
  attach ID FILE...                copy mockups or proof into it
  list [--json]                    every task, its status and its next step
  wait ID                          wait until the user answers the task on the page, and print
                                   the answer; the task is doing after that

fields: --status S, --waits W, --note TEXT, --next TEXT, --due TIME
        --choice TEXT, once for each, and --why TEXT

statuses: todo, doing, waiting, blocked, later, done
  waiting needs --waits: a name, \"me\" for the person who reads the page, or \"task 2\"
  blocked needs --note, the reason
  a new status drops the old --waits and --note
--next is what the next session does first; it stays until the task is done
--due is a day and a time of this computer, such as \"2026-12-28 17:00\"; it stays until
  the task is done, and --due none takes it away
--choice is an answer that the user can pick, for a task that waits for \"me\". The first
  one is what you recommend, and --why says why. One alone is an action, such as
  \"I restarted it\". Without any, the user writes the answer. A new status drops both.
wait exits 0 with {\"option\": TEXT or null, \"text\": TEXT, \"question\": {...}}, and 2 when it ends without an
  answer: the question changed, or TASK_REVIEW_TIMEOUT seconds passed (3600). After that
  time the question stays on the page
";

pub(crate) type Outcome<T> = Result<T, String>;

pub(crate) struct Arguments {
    positional: Vec<String>,
    options: BTreeMap<String, Vec<String>>,
}

impl Arguments {
    pub(crate) fn parse(argv: &[String], valued: &[&str], switches: &[&str]) -> Outcome<Self> {
        let mut parsed = Self { positional: Vec::new(), options: BTreeMap::new() };
        let mut rest = argv.iter();
        while let Some(argument) = rest.next() {
            if argument == "--" {
                parsed.positional.extend(rest.cloned());
                break;
            }
            if !argument.starts_with('-') || argument == "-" {
                parsed.positional.push(argument.clone());
                continue;
            }
            let (name, attached) = match argument.split_once('=') {
                Some((name, value)) => (name, Some(value.to_string())),
                None => (argument.as_str(), None),
            };
            let value = if valued.contains(&name) {
                attached.or_else(|| rest.next().cloned()).ok_or_else(|| format!("{name} needs a value"))?
            } else if switches.contains(&name) && attached.is_none() {
                String::new()
            } else {
                return Err(format!("unknown option: {argument}"));
            };
            let values = parsed.options.entry(name.to_string()).or_default();
            if !values.is_empty() && !["--repo", "--answer", "--choice"].contains(&name) {
                return Err(format!("{name} is given twice"));
            }
            values.push(value);
        }
        Ok(parsed)
    }

    pub(crate) fn option(&self, name: &str) -> Option<&str> {
        self.options.get(name).and_then(|values| values.first()).map(String::as_str)
    }

    pub(crate) fn all(&self, name: &str) -> &[String] {
        self.options.get(name).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn exactly<const N: usize>(&self, names: [&str; N]) -> Outcome<[&str; N]> {
        let given: Vec<&str> = self.positional.iter().map(String::as_str).collect();
        given.try_into().map_err(|_| match N {
            0 => "this command takes no positional argument".to_string(),
            _ => format!("expected {}", names.join(" ")),
        })
    }

    pub(crate) fn positional(&self) -> &[String] {
        &self.positional
    }

    pub(crate) fn work(&self) -> Outcome<String> {
        let id = match self.option("--work") {
            Some(id) => id.to_string(),
            None => std::env::var(WORK_ENV)
                .ok()
                .filter(|id| !id.is_empty())
                .ok_or_else(|| format!("name the work with --work ID or {WORK_ENV}; `senpai work list` shows the ids"))?,
        };
        check_work_id(&id)?;
        Ok(id)
    }
}

pub(crate) fn check_work_id(id: &str) -> Outcome<()> {
    if slug(id).as_deref() != Some(id) {
        return Err(format!("{id:?} is not a work id; give the id alone, such as shop-checkout"));
    }
    Ok(())
}

fn slug(text: &str) -> Option<String> {
    let words: Vec<String> = text
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    let id = words.join("-");
    (!id.is_empty() && id.len() <= 80).then_some(id)
}

pub(crate) fn task_id(text: &str) -> Outcome<u32> {
    text.parse::<u32>()
        .ok()
        .filter(|id| *id > 0 && id.to_string() == text)
        .ok_or_else(|| format!("{text:?} is not a task id"))
}

pub(crate) fn one_line(what: &str, text: &str) -> Outcome<String> {
    line_of(what, text, MAX_TEXT_CHARS)
}

fn line_of(what: &str, text: &str, most: usize) -> Outcome<String> {
    let text = text.trim();
    if text.is_empty() {
        return Err(format!("the {what} is empty"));
    }
    if text.chars().any(char::is_control) {
        return Err(format!("the {what} must be one line of text"));
    }
    if text.chars().count() > most {
        return Err(format!("the {what} is longer than {most} characters; put details in the sketch"));
    }
    Ok(text.to_string())
}

pub(crate) struct Task {
    pub(crate) name: String,
    pub(crate) status: String,
    pub(crate) waits: Option<String>,
    pub(crate) note: Option<String>,
    pub(crate) next: Option<String>,
    pub(crate) updated: Option<String>,
}

impl Task {
    fn check(&self) -> Outcome<()> {
        if !STATUSES.contains(&self.status.as_str()) {
            return Err(format!("unknown status {:?}; use one of {}", self.status, STATUSES.join(", ")));
        }
        if self.status == "done" && self.next.is_some() {
            return Err("a task that is done takes no --next".into());
        }
        match (self.status.as_str(), &self.waits, &self.note) {
            ("waiting", None, _) => Err("the status waiting needs --waits: a name, \"me\" or \"task 2\"".into()),
            ("blocked", _, None) => Err("the status blocked needs --note with the reason".into()),
            (status, Some(_), _) if status != "waiting" => Err("--waits needs the status waiting".into()),
            _ => Ok(()),
        }
    }

    pub(crate) fn waits_for_me(&self) -> bool {
        self.status == "waiting" && self.waits.as_deref() == Some("me")
    }

    pub(crate) fn waits_for_task(&self) -> Outcome<Option<u32>> {
        let number = self.waits.as_deref().and_then(|waits| waits.strip_prefix("task "));
        number.filter(|text| text.bytes().all(|b| b.is_ascii_digit())).map(task_id).transpose()
    }

    fn parse(text: &str) -> Outcome<Self> {
        let value = yaml::parse(text)?;
        let object = value.as_object().ok_or("expected `key: value` lines")?;
        if let Some(key) = object.keys().find(|key| !["name", "status", "waits", "note", "next", "updated"].iter().any(|known| *key == known)) {
            return Err(format!("unknown key {}", key.display()));
        }
        let text = |key: &str| match object.get(key) {
            None => Ok(None),
            Some(value) => value.as_pystr().map(|v| Some(v.display())).ok_or_else(|| format!("{key} must be text")),
        };
        let task = Self {
            name: text("name")?.ok_or("name is missing")?,
            status: text("status")?.ok_or("status is missing")?,
            waits: text("waits")?,
            note: text("note")?,
            next: text("next")?,
            updated: text("updated")?,
        };
        task.check()?;
        Ok(task)
    }

    fn to_yaml(&self) -> String {
        let mut out = format!("name: {}\nstatus: {}\n", quoted(&self.name), self.status);
        for (key, value) in [("waits", &self.waits), ("note", &self.note), ("next", &self.next), ("updated", &self.updated)] {
            if let Some(value) = value {
                out.push_str(&format!("{key}: {}\n", quoted(value)));
            }
        }
        out
    }
}

fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

pub(crate) struct Store {
    root: PathBuf,
    lock: File,
}

impl Store {
    pub(crate) fn open_existing() -> Outcome<Option<Self>> {
        let root = inbox::home().map_err(|e| e.message())?.join("work");
        if !root.is_dir() {
            return Ok(None);
        }
        Self::open().map(Some)
    }

    pub(crate) fn open() -> Outcome<Self> {
        let home = inbox::ensure_home().map_err(|e| e.message())?;
        let home = fs::canonicalize(&home).map_err(|e| failed("find", &home, &e))?;
        let lock_path = home.join("work.lock");
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .open(&lock_path)
            .map_err(|e| failed("open", &lock_path, &e))?;
        lock.lock().map_err(|e| failed("lock", &lock_path, &e))?;
        let store = Self { root: home.join("work"), lock };
        if store.root.join(".git").exists() {
            store.remove_stale_git_locks()?;
            remove_unfinished_writes(&store.root)?;
        } else {
            store.init(&home.join("work.init"))?;
        }
        Ok(store)
    }

    fn init(&self, staging: &Path) -> Outcome<()> {
        if staging.exists() {
            fs::remove_dir_all(staging).map_err(|e| failed("remove", staging, &e))?;
        }
        make_dir(staging)?;
        make_dir(&self.root)?;
        let mut command = isolated_git();
        command.args(["init", "--quiet", "--template=", "--initial-branch=main"]).arg(staging);
        self.run_git(&mut command, "init", &[0])?;
        let history = self.root.join(".git");
        fs::rename(staging.join(".git"), &history).map_err(|e| failed("create", &history, &e))?;
        fs::remove_dir_all(staging).map_err(|e| failed("remove", staging, &e))
    }

    /// Each Git process of senpai holds `work.lock` until it ends, so a Git lock
    /// that is still here belongs to a process that was killed.
    fn remove_stale_git_locks(&self) -> Outcome<()> {
        for dir in [".git", ".git/refs/heads"].map(|dir| self.root.join(dir)) {
            for name in visible_names(&dir)?.iter().filter(|name| name.ends_with(".lock")) {
                let path = dir.join(name);
                fs::remove_file(&path).map_err(|e| failed("remove", &path, &e))?;
            }
        }
        Ok(())
    }

    fn git(&self, args: &[&str], allowed: &[i32]) -> Outcome<i32> {
        let mut command = isolated_git();
        command.arg("--git-dir").arg(self.root.join(".git")).arg("--work-tree").arg(&self.root).arg("-C").arg(&self.root);
        self.run_git(command.args(args), args[0], allowed)
    }

    /// Git holds the lock open too, so it stays locked until Git ends, also when senpai is
    /// killed. No other child gets it: the service starts some that run for a long time.
    fn run_git(&self, command: &mut Command, name: &str, allowed: &[i32]) -> Outcome<i32> {
        let lock = self.lock.as_raw_fd();
        let share = move || {
            // SAFETY: fcntl is async-signal-safe, and `self` keeps this descriptor open.
            if unsafe { libc::fcntl(lock, libc::F_SETFD, 0) } == -1 { Err(std::io::Error::last_os_error()) } else { Ok(()) }
        };
        // SAFETY: `share` touches no Rust state.
        unsafe { command.pre_exec(share) };
        let output = command.stdin(Stdio::null()).output().map_err(|e| format!("unable to run git: {e}"))?;
        let code = output.status.code().unwrap_or(-1);
        if allowed.contains(&code) {
            return Ok(code);
        }
        Err(format!("git {name} failed: {}", String::from_utf8_lossy(&output.stderr).trim()))
    }

    fn commit(&self, message: &str) -> Outcome<()> {
        self.git(&["add", "--all", "--", ".", ":(exclude,glob)**/.*"], &[0])?;
        if self.git(&["diff", "--cached", "--quiet"], &[0, 1])? == 1 {
            self.git(&["commit", "--quiet", "-m", message], &[0])?;
        }
        Ok(())
    }

    pub(crate) fn record(&self, saved: &str) -> Outcome<()> {
        self.commit(saved).map_err(|e| format!("{saved} is saved, but not in the history; the next change records it. Do not repeat this command. {e}"))
    }

    pub(crate) fn work(&self, id: &str) -> Outcome<Work> {
        Work::read(&self.root, id)
    }

    fn work_to_change(&self, id: &str) -> Outcome<Work> {
        let work = self.work(id)?;
        if work.state() == "closed" {
            return Err(format!("the work {id} is closed; `senpai work resume {id}` makes it active again"));
        }
        Ok(work)
    }

    fn check_room(&self, max_active: Option<usize>) -> Outcome<()> {
        let Some(max) = max_active else { return Ok(()) };
        let mut active = Vec::new();
        for work in self.works()?.into_iter().filter(|work| work.state() == "active") {
            match work.tasks() {
                Ok(tasks) if work.is_over(tasks_left(&tasks)) => {}
                Ok(tasks) => active.push(work.list_line(&tasks)),
                Err(_) => active.push(format!("{}  {}: its tasks cannot be read\n", work.id, work.title)),
            }
        }
        if active.len() < max {
            return Ok(());
        }
        let mut message = format!("{} works are active and the limit is {max}. Ask the person which one to close or park first:\n", active.len());
        message.push_str(&active.concat());
        Err(message + "`senpai work close ID --outcome done`, `senpai work park ID --note TEXT`")
    }

    fn check_reopen(&self, work: &Work) -> Outcome<()> {
        let is_finished = work.state() == "active" && work.tasks().is_ok_and(|tasks| work.is_over(tasks_left(&tasks)));
        if is_finished { self.check_room(work_rules()?.max_active) } else { Ok(()) }
    }

    fn works(&self) -> Outcome<Vec<Work>> {
        work_ids(&self.root)?.iter().map(|id| self.work(id)).collect()
    }
}

pub(crate) fn tasks_left(tasks: &[(u32, Task)]) -> Option<usize> {
    (!tasks.is_empty()).then(|| tasks.iter().filter(|(_, task)| task.status != "done").count())
}

pub(crate) fn work_ids(root: &Path) -> Outcome<Vec<String>> {
    let mut ids = visible_names(root)?;
    ids.retain(|id| root.join(id).join("work.yaml").is_file());
    Ok(ids)
}

pub(crate) struct Work {
    pub(crate) id: String,
    dir: PathBuf,
    pub(crate) title: String,
    pub(crate) details: Value,
}

impl Work {
    pub(crate) fn read(root: &Path, id: &str) -> Outcome<Self> {
        let dir = root.join(id);
        let path = dir.join("work.yaml");
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == ErrorKind::NotFound => return Err(format!("no work {id:?}; `senpai work list` shows the ids")),
            Err(e) => return Err(failed("read", &path, &e)),
        };
        let bad = |e: &str| format!("{}: {e}", path.display());
        let details = yaml::parse(&text).map_err(|e| bad(&e))?;
        let title = details.get("title").and_then(Value::as_pystr).ok_or_else(|| bad("title is missing"))?.display();
        let state = details.get("state").filter(|state| **state != Value::Null);
        if state.is_some_and(|state| !["active", "parked", "closed"].iter().any(|known| state.is_str(known))) {
            return Err(bad("state must be active, parked or closed; remove the line to make the work active"));
        }
        Ok(Self { id: id.to_string(), dir, title, details })
    }

    pub(crate) fn text(&self, key: &str) -> Option<String> {
        self.details.get(key).and_then(Value::as_pystr).map(PyStr::display)
    }

    pub(crate) fn state(&self) -> String {
        self.text("state").unwrap_or_else(|| "active".to_string())
    }

    pub(crate) fn is_over(&self, tasks_left: Option<usize>) -> bool {
        self.state() == "closed" || (self.text("goal").is_none() && tasks_left == Some(0))
    }

    pub(crate) fn with_state(&self, value: Object) -> Object {
        value.with("goal", self.text("goal")).with("state", self.state()).with("outcome", self.text("outcome")).with("note", self.text("note"))
    }

    fn replace_keys(&self, keys: &[(&str, Option<&str>)]) -> Outcome<String> {
        let path = self.dir.join("work.yaml");
        let old = fs::read_to_string(&path).map_err(|e| failed("read", &path, &e))?;
        let replaced = |line: &str| keys.iter().any(|(key, _)| line.strip_prefix(key).is_some_and(|rest| rest.starts_with(':')));
        let mut text: String = old.lines().filter(|line| !replaced(line)).map(|line| format!("{line}\n")).collect();
        for (key, value) in keys {
            if let Some(value) = value {
                text.push_str(&format!("{key}: {}\n", quoted(value)));
            }
        }
        let others = |details: &Value| -> Option<Vec<(String, Value)>> {
            let all = details.as_object()?.iter().map(|(key, value)| (key.display(), value.clone()));
            Some(all.filter(|(key, _)| !keys.iter().any(|(changed, _)| changed == key)).collect())
        };
        let as_wanted = |new: &Value| {
            others(new) == others(&self.details)
                && keys.iter().all(|(key, value)| match value {
                    Some(value) => new.get(key).is_some_and(|found| found.is_str(value)),
                    None => new.get(key).is_none(),
                })
        };
        if !yaml::parse(&text).is_ok_and(|new| as_wanted(&new)) {
            let names: Vec<&str> = keys.iter().map(|(key, _)| *key).collect();
            return Err(format!("unable to change {}: write {} there as plain `key: value` lines by hand first", path.display(), names.join(", ")));
        }
        Ok(text)
    }

    fn add_to_log(&self, entry: Object) -> Outcome<()> {
        let path = self.dir.join("log.jsonl");
        append_line(&path, &json::dumps(&Value::Object(entry), json::DEFAULT)).map_err(|e| failed("write", &path, &e))
    }

    fn path(&self, task: u32) -> PathBuf {
        self.dir.join(format!("tasks/{task}.yaml"))
    }

    pub(crate) fn question_path(&self, task: u32) -> PathBuf {
        self.dir.join(format!("tasks/{task}.question.json"))
    }

    pub(crate) fn sketch(&self, task: u32) -> PathBuf {
        self.dir.join(format!("sketches/{task}.md"))
    }

    pub(crate) fn files(&self, task: u32) -> PathBuf {
        self.dir.join(format!("files/{task}"))
    }

    pub(crate) fn ids(&self) -> Outcome<Vec<u32>> {
        let mut ids: Vec<u32> = visible_names(&self.dir.join("tasks"))?
            .iter()
            .filter_map(|name| name.strip_suffix(".yaml").and_then(|id| task_id(id).ok()))
            .collect();
        ids.sort_unstable();
        Ok(ids)
    }

    pub(crate) fn task(&self, id: u32) -> Outcome<Task> {
        let path = self.path(id);
        match fs::read_to_string(&path) {
            Ok(text) => Task::parse(&text).map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == ErrorKind::NotFound => Err(format!("no task {id} in {}", self.id)),
            Err(e) => Err(failed("read", &path, &e)),
        }
    }

    pub(crate) fn tasks(&self) -> Outcome<Vec<(u32, Task)>> {
        self.ids()?.into_iter().map(|id| Ok((id, self.task(id)?))).collect()
    }

    pub(crate) fn save(&self, id: u32, task: &mut Task) -> Outcome<()> {
        task.check()?;
        if let Some(other) = task.waits_for_task()? {
            if other == id {
                return Err(format!("task {id} cannot wait for itself"));
            }
            self.task(other)?;
        }
        task.updated = Some(os::utc_timestamp());
        os::write_atomic(&self.path(id), task.to_yaml().as_bytes())
    }

    pub(crate) fn task_value(&self, id: u32, task: &Task, question: &Question) -> Outcome<Object> {
        let files = visible_names(&self.files(id))?.into_iter().map(Value::from).collect::<Vec<_>>();
        Ok(Object::new()
            .with("id", id)
            .with("name", task.name.as_str())
            .with("status", task.status.as_str())
            .with("waits", task.waits.clone())
            .with("note", task.note.clone())
            .with("next", task.next.clone())
            .with("updated", task.updated.clone())
            .with("sketch", self.sketch(id).is_file())
            .with("files", files)
            .with("due", question.due.clone())
            .with("choices", question.choices_value())
            .with("why", question.why.clone())
            .with("answer", question.answer.as_ref().map(Answer::listed_value)))
    }

    fn summary(&self, tasks: &[(u32, Task)]) -> Object {
        let mut summary = Object::new().with("id", self.id.as_str()).with("title", self.title.as_str());
        for key in ["label", "repos"] {
            summary.insert(key, self.details.get(key).cloned().unwrap_or(Value::Null));
        }
        self.with_state(summary)
            .with("path", self.dir.to_string_lossy().into_owned())
            .with("done", tasks.iter().filter(|(_, task)| task.status == "done").count())
            .with("total", tasks.len())
    }

    fn progress(&self, tasks: &[(u32, Task)]) -> String {
        format!("{}: {} of {} done", self.title, tasks.iter().filter(|(_, task)| task.status == "done").count(), tasks.len())
    }

    fn list_line(&self, tasks: &[(u32, Task)]) -> String {
        format!("{}  {}\n", self.id, self.headline(tasks))
    }

    fn headline(&self, tasks: &[(u32, Task)]) -> String {
        let state = match self.state().as_str() {
            "active" => String::new(),
            "closed" => format!(", closed: {}", self.text("outcome").unwrap_or_default()),
            state => format!(", {state}: {}", self.text("note").unwrap_or_default()),
        };
        self.progress(tasks) + &state
    }

    fn changed(&self, task: u32) -> Value {
        Value::Object(Object::new().with("work", self.id.as_str()).with("task", task))
    }
}

/// Git without the person's configuration and environment: a hook, a signing
/// key, an ignore file or a `GIT_DIR` from the caller must not reach this
/// history. `/dev/null` as the global configuration leaves the default ignore
/// and attributes files on. Automatic maintenance runs in the background and
/// would keep `work.lock`.
fn isolated_git() -> Command {
    let mut command = Command::new("git");
    for (name, _) in std::env::vars_os().filter(|(name, _)| name.to_string_lossy().starts_with("GIT_")) {
        command.env_remove(name);
    }
    command.env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_SYSTEM", "/dev/null").env("GIT_ATTR_NOSYSTEM", "1");
    for setting in [
        "user.name=senpai",
        "user.email=senpai@localhost",
        "core.excludesFile=/dev/null",
        "core.attributesFile=/dev/null",
        "maintenance.auto=false",
        "gc.auto=0",
    ] {
        command.args(["-c", setting]);
    }
    command
}

pub(crate) fn failed(action: &str, path: &Path, error: &std::io::Error) -> String {
    format!("unable to {action} {}: {error}", path.display())
}

fn make_dir(path: &Path) -> Outcome<()> {
    fs::create_dir_all(path).map_err(|e| failed("create", path, &e))
}

pub(crate) fn visible_names(dir: &Path) -> Outcome<Vec<String>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(failed("read", dir, &e)),
    };
    let mut names = Vec::new();
    for entry in entries {
        let name = entry.map_err(|e| failed("read", dir, &e))?.file_name().to_string_lossy().into_owned();
        if !name.starts_with('.') {
            names.push(name);
        }
    }
    names.sort();
    Ok(names)
}

fn append_line(path: &Path, line: &str) -> std::io::Result<()> {
    let mut file = OpenOptions::new().create(true).read(true).append(true).open(path)?;
    let mut last = *b"\n";
    if file.metadata()?.len() > 0 {
        file.seek(SeekFrom::End(-1))?;
        file.read_exact(&mut last)?;
    }
    let start = if last == *b"\n" { "" } else { "\n" };
    file.write_all(format!("{start}{line}\n").as_bytes())
}

fn remove_unfinished_writes(dir: &Path) -> Outcome<()> {
    for entry in fs::read_dir(dir).map_err(|e| failed("read", dir, &e))? {
        let entry = entry.map_err(|e| failed("read", dir, &e))?;
        let path = entry.path();
        if entry.file_name().to_string_lossy().starts_with(os::STAGING_PREFIX) {
            fs::remove_file(&path).map_err(|e| failed("remove", &path, &e))?;
        } else if entry.file_name() != ".git" && entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            remove_unfinished_writes(&path)?;
        }
    }
    Ok(())
}

fn read_limited(source: impl Read, what: &str, limit: u64) -> Outcome<Vec<u8>> {
    let mut bytes = Vec::new();
    source.take(limit + 1).read_to_end(&mut bytes).map_err(|e| format!("unable to read {what}: {e}"))?;
    if bytes.len() as u64 > limit {
        return Err(format!("{what} is larger than {} KiB", limit / 1024));
    }
    Ok(bytes)
}

fn read_file(name: &str, limit: u64) -> Outcome<Vec<u8>> {
    let path = Path::new(name);
    if path.is_dir() {
        return Err(format!("{name} is not a file"));
    }
    read_limited(File::open(path).map_err(|e| failed("read", path, &e))?, name, limit)
}

pub(crate) enum Reply {
    Json(Value),
    Text(String),
}

pub(crate) fn main_checkout(folder: &Path) -> PathBuf {
    let Some(root) = folder.ancestors().find(|dir| dir.join(".git").exists()) else {
        return folder.to_path_buf();
    };
    let main_of_worktree = || {
        let link = fs::read_to_string(root.join(".git")).ok()?;
        let git_dir = root.join(link.strip_prefix("gitdir:")?.trim());
        let common = fs::read_to_string(git_dir.join("commondir")).ok()?;
        let common = fs::canonicalize(git_dir.join(common.trim())).ok()?;
        common.ends_with(".git").then(|| common.parent().map(Path::to_path_buf)).flatten()
    };
    main_of_worktree().unwrap_or_else(|| root.to_path_buf())
}

fn work_new(argv: &[String]) -> Outcome<Reply> {
    let args = Arguments::parse(argv, &["--goal", "--repo", "--label"], &[]).map_err(usage(WORK_USAGE))?;
    let [title] = args.exactly(["TITLE"]).map_err(usage(WORK_USAGE))?;
    let title = one_line("title", title)?;
    let id = slug(&title).ok_or("the title needs at least one letter or digit from a-z or 0-9, and an id of at most 80 characters")?;
    let rules = work_rules()?;
    let mut details = format!("title: {}\n", quoted(&title));
    if let Some(goal) = args.option("--goal") {
        details.push_str(&format!("goal: {}\n", quoted(&one_line("goal", goal)?)));
    }
    if let Some(label) = args.option("--label") {
        details.push_str(&format!("label: {}\n", quoted(&one_line("label", label)?)));
    }
    if let Some(repos) = args.options.get("--repo") {
        details.push_str("repos:\n");
        for repo in repos {
            let path = fs::canonicalize(repo).map_err(|e| failed("find", Path::new(repo), &e))?;
            let path = main_checkout(&path);
            let path = path.to_str().ok_or("a repository path must be UTF-8")?;
            details.push_str(&format!("  - {}\n", quoted(&one_line("repository path", path)?)));
        }
    }
    let store = Store::open()?;
    let dir = store.root.join(&id);
    if dir.join("work.yaml").exists() {
        return Err(format!("the work {id:?} already exists"));
    }
    store.check_room(rules.max_active)?;
    os::write_atomic(&dir.join("work.yaml"), details.as_bytes())?;
    store.record(&format!("work {id}"))?;
    Ok(Reply::Json(Value::Object(Object::new().with("work", id))))
}

fn work_rules() -> Outcome<WorkRules> {
    Config::work_rules().map_err(|e| e.message())
}

fn named_work(args: &Arguments) -> Outcome<&str> {
    let [id] = args.exactly(["ID"]).map_err(usage(WORK_USAGE))?;
    check_work_id(id)?;
    Ok(id)
}

fn save_work(store: &Store, work: &Work, keys: &[(&str, Option<&str>)], entry: Option<Object>) -> Outcome<Reply> {
    let text = work.replace_keys(keys)?;
    store.commit("edits by hand").map_err(|e| format!("nothing is changed: {e}"))?;
    if let Some(entry) = entry {
        work.add_to_log(entry)?;
    }
    os::write_atomic(&work.dir.join("work.yaml"), text.as_bytes())?;
    store.record(&format!("work {}", work.id))?;
    Ok(Reply::Json(Value::Object(Object::new().with("work", work.id.as_str()))))
}

fn work_set(argv: &[String]) -> Outcome<Reply> {
    let args = Arguments::parse(argv, &["--title", "--goal"], &[]).map_err(usage(WORK_USAGE))?;
    let id = named_work(&args)?;
    let mut texts = Vec::new();
    for (key, name) in [("title", "--title"), ("goal", "--goal")] {
        if let Some(text) = args.option(name) {
            texts.push((key, one_line(key, text)?));
        }
    }
    if texts.is_empty() {
        return Err("there is nothing to change; give --title or --goal".into());
    }
    let store = Store::open()?;
    let keys: Vec<_> = texts.iter().map(|(key, text)| (*key, Some(text.as_str()))).collect();
    let work = store.work_to_change(id)?;
    if args.option("--goal").is_some() {
        store.check_reopen(&work)?;
    }
    save_work(&store, &work, &keys, None)
}

fn work_park(argv: &[String]) -> Outcome<Reply> {
    let args = Arguments::parse(argv, &["--note"], &[]).map_err(usage(WORK_USAGE))?;
    let id = named_work(&args)?;
    let note = one_line("--note text", args.option("--note").ok_or("park needs --note with the reason")?)?;
    let store = Store::open()?;
    save_work(&store, &store.work_to_change(id)?, &[("state", Some("parked")), ("note", Some(&note))], None)
}

fn work_resume(argv: &[String]) -> Outcome<Reply> {
    let args = Arguments::parse(argv, &[], &[]).map_err(usage(WORK_USAGE))?;
    let id = named_work(&args)?;
    let rules = work_rules()?;
    let store = Store::open()?;
    let work = store.work(id)?;
    if work.state() == "active" {
        return Err(format!("the work {id} is already active"));
    }
    store.check_room(rules.max_active)?;
    save_work(&store, &work, &[("state", None), ("outcome", None), ("note", None)], None)
}

fn answers(args: &Arguments, questions: &[String]) -> Outcome<Vec<Value>> {
    let given = args.all("--answer");
    if given.len() != questions.len() {
        let mut message = format!("--answer: expected {}, got {}", questions.len(), given.len());
        for (number, question) in (1..).zip(questions) {
            message.push_str(&format!("\n  {number}. {question}"));
        }
        if !questions.is_empty() {
            message.push_str("\nGive one --answer TEXT for each question, in this order. Ask the person when you do not know an answer.");
        }
        return Err(message);
    }
    let pair = |(question, answer): (&String, &String)| {
        Ok(Value::Object(Object::new().with("question", question.as_str()).with("answer", one_line("answer", answer)?)))
    };
    questions.iter().zip(given).map(pair).collect()
}

fn work_close(argv: &[String]) -> Outcome<Reply> {
    let args = Arguments::parse(argv, &["--outcome", "--note", "--answer"], &[]).map_err(usage(WORK_USAGE))?;
    let id = named_work(&args)?;
    let outcome = args.option("--outcome").ok_or("close needs --outcome done or --outcome dropped")?;
    if !OUTCOMES.contains(&outcome) {
        return Err(format!("unknown outcome {outcome:?}; use one of {}", OUTCOMES.join(", ")));
    }
    let note = args.option("--note").map(|note| one_line("--note text", note)).transpose()?;
    if outcome == "dropped" && note.is_none() {
        return Err("the outcome dropped needs --note with the reason".into());
    }
    let rules = work_rules()?;
    let store = Store::open()?;
    let work = store.work_to_change(id)?;
    if outcome == "done" {
        let tasks = work.tasks()?;
        let open = tasks.iter().filter(|(_, task)| OPEN_STATUSES.contains(&task.status.as_str()));
        let open: String = open.map(|(id, task)| format!("\n  task {id} {}", task.name)).collect();
        if !open.is_empty() {
            return Err(format!("the work still has open tasks:{open}\nFinish them, set them to later, or close it with --outcome dropped."));
        }
    }
    for (task_id, task) in work.ids()?.into_iter().filter_map(|task_id| Some((task_id, work.task(task_id).ok()?))) {
        if Question::read(&work, task_id, &task).is_ok_and(|question| question.has_unread_answer()) {
            return Err(Question::unread_refusal(task_id, id));
        }
    }
    let answers = answers(&args, &rules.close_questions)?;
    let reason = note.as_ref().map(|note| format!(": {note}")).unwrap_or_default();
    let mut entry = Object::new().with("ts", os::utc_timestamp()).with("text", format!("Closed as {outcome}{reason}"));
    if !answers.is_empty() {
        entry.insert("answers", Value::Array(answers));
    }
    save_work(&store, &work, &[("state", Some("closed")), ("outcome", Some(outcome)), ("note", note.as_deref())], Some(entry))
}

fn work_list(argv: &[String]) -> Outcome<Reply> {
    let args = Arguments::parse(argv, &[], &["--json"]).map_err(usage(WORK_USAGE))?;
    args.exactly([]).map_err(usage(WORK_USAGE))?;
    let store = Store::open_existing()?;
    let works = store.as_ref().map_or(Ok(Vec::new()), Store::works)?;
    let mut values = Vec::new();
    let mut text = String::new();
    for work in &works {
        let tasks = work.tasks()?;
        text.push_str(&work.list_line(&tasks));
        values.push(Value::Object(work.summary(&tasks)));
    }
    Ok(if args.option("--json").is_some() {
        Reply::Json(Value::Object(Object::new().with("works", values)))
    } else {
        Reply::Text(text)
    })
}

fn work_log(argv: &[String]) -> Outcome<Reply> {
    let args = Arguments::parse(argv, &["--work"], &[]).map_err(usage(WORK_USAGE))?;
    let [text] = args.exactly(["TEXT"]).map_err(usage(WORK_USAGE))?;
    if text.trim().is_empty() {
        return Err("the text is empty".into());
    }
    let id = args.work()?;
    let store = Store::open()?;
    let work = store.work(&id)?;
    let entry = Object::new().with("ts", os::utc_timestamp()).with("text", text);
    work.add_to_log(entry)?;
    store.record(&format!("{id}: a log entry"))?;
    Ok(Reply::Json(Value::Object(Object::new().with("work", id))))
}

fn warn_long_name(name: &str) {
    let chars = name.chars().count();
    if chars > LINE_NAME_CHARS {
        diag::write(&format!("senpai task: the name has {chars} characters and the page lists a task on one line; keep it to {LINE_NAME_CHARS} and put details in the sketch\n"));
    }
}

const TASK_FIELDS: [&str; 9] = ["--work", "--name", "--status", "--waits", "--note", "--next", "--due", "--choice", "--why"];
const ASKING_FIELDS: [&str; 6] = ["--name", "--status", "--waits", "--note", "--choice", "--why"];

fn next_step(args: &Arguments) -> Outcome<Option<String>> {
    args.option("--next").map(|text| line_of("--next text", text, MAX_NEXT_CHARS)).transpose()
}

fn reason(args: &Arguments) -> Outcome<(Option<String>, Option<String>)> {
    let waits = args.option("--waits").map(|text| one_line("--waits text", text)).transpose()?;
    let note = args.option("--note").map(|text| one_line("--note text", text)).transpose()?;
    Ok((waits, note))
}

fn task_add(argv: &[String]) -> Outcome<Reply> {
    let args = Arguments::parse(argv, &["--work", "--status", "--waits", "--note", "--next", "--due", "--choice", "--why"], &[]).map_err(usage(TASK_USAGE))?;
    let [name] = args.exactly(["NAME"]).map_err(usage(TASK_USAGE))?;
    let (waits, note) = reason(&args)?;
    let mut task = Task {
        name: one_line("name", name)?,
        status: args.option("--status").unwrap_or("todo").to_string(),
        waits,
        note,
        next: next_step(&args)?,
        updated: None,
    };
    let mut question = Question::default();
    question.ask(&args, &task)?;
    question.set_due(&args, &task)?;
    let id = args.work()?;
    let store = Store::open()?;
    let work = store.work_to_change(&id)?;
    if task.status != "done" {
        store.check_reopen(&work)?;
    }
    let task_id = work.ids()?.last().map_or(1, |last| last + 1);
    work.save(task_id, &mut task)?;
    question.save(&work, task_id, &task)?;
    store.record(&format!("{id}: task {task_id}"))?;
    warn_long_name(&task.name);
    Ok(Reply::Json(work.changed(task_id)))
}

fn task_set(argv: &[String]) -> Outcome<Reply> {
    let args = Arguments::parse(argv, &TASK_FIELDS, &[]).map_err(usage(TASK_USAGE))?;
    let [task_text] = args.exactly(["ID"]).map_err(usage(TASK_USAGE))?;
    let task_id = task_id(task_text)?;
    if !TASK_FIELDS[1..].iter().any(|name| args.option(name).is_some()) {
        return Err("there is nothing to change; give --name, --status, --waits, --note, --next, --due, --choice or --why".into());
    }
    let (waits, note) = reason(&args)?;
    let next = next_step(&args)?;
    let id = args.work()?;
    let store = Store::open()?;
    let work = store.work_to_change(&id)?;
    let mut task = work.task(task_id)?;
    let mut question = Question::read(&work, task_id, &task)?;
    let asks_anew = ASKING_FIELDS.iter().any(|name| args.option(name).is_some());
    if asks_anew && question.has_unread_answer() {
        return Err(Question::unread_refusal(task_id, &id));
    }
    if let Some(name) = args.option("--name") {
        task.name = one_line("name", name)?;
    }
    if let Some(status) = args.option("--status") {
        if status != "done" {
            store.check_reopen(&work)?;
        }
        task.status = status.to_string();
        task.waits = None;
        task.note = None;
        if status == "done" {
            task.next = None;
        }
    }
    task.waits = waits.or(task.waits);
    task.note = note.or(task.note);
    task.next = next.or(task.next);
    if asks_anew {
        question.ask(&args, &task)?;
    }
    question.set_due(&args, &task)?;
    work.save(task_id, &mut task)?;
    question.save(&work, task_id, &task)?;
    store.record(&format!("{id}: task {task_id}"))?;
    if args.option("--name").is_some() {
        warn_long_name(&task.name);
    }
    Ok(Reply::Json(work.changed(task_id)))
}

fn task_sketch(argv: &[String]) -> Outcome<Reply> {
    let args = Arguments::parse(argv, &["--work"], &[]).map_err(usage(TASK_USAGE))?;
    let [task_text, file] = args.exactly(["ID", "FILE"]).map_err(usage(TASK_USAGE))?;
    let task_id = task_id(task_text)?;
    let bytes = match file {
        "-" => read_limited(std::io::stdin().lock(), "stdin", MAX_SKETCH_BYTES)?,
        _ => read_file(file, MAX_SKETCH_BYTES)?,
    };
    let text = String::from_utf8(bytes).map_err(|_| "a sketch must be UTF-8 text")?;
    if text.trim().is_empty() {
        return Err("the sketch is empty".into());
    }
    let id = args.work()?;
    let store = Store::open()?;
    let work = store.work_to_change(&id)?;
    work.task(task_id)?;
    os::write_atomic(&work.sketch(task_id), text.as_bytes())?;
    store.record(&format!("{id}: the sketch of task {task_id}"))?;
    let lines = text.lines().count();
    if lines > LONG_SKETCH_LINES {
        diag::write(&format!("senpai task: the sketch has {lines} lines; a person reads a diagram and a few points\n"));
    }
    Ok(Reply::Json(work.changed(task_id)))
}

fn task_attach(argv: &[String]) -> Outcome<Reply> {
    let args = Arguments::parse(argv, &["--work"], &[]).map_err(usage(TASK_USAGE))?;
    let [task_text, files @ ..] = args.positional.as_slice() else {
        return Err(usage(TASK_USAGE)("expected ID FILE...".into()));
    };
    if files.is_empty() {
        return Err(usage(TASK_USAGE)("expected ID FILE...".into()));
    }
    let task_id = task_id(task_text)?;
    let mut copies = BTreeMap::new();
    for file in files {
        let name = Path::new(file).file_name().and_then(|name| name.to_str()).ok_or_else(|| format!("{file} is not a file"))?;
        if name.starts_with('.') {
            return Err(format!("{file} is a hidden file"));
        }
        if copies.insert(name.to_lowercase(), (name, read_file(file, MAX_ATTACHMENT_BYTES)?)).is_some() {
            return Err(format!("the name {name} is given twice; two names must differ in more than case"));
        }
    }
    let id = args.work()?;
    let store = Store::open()?;
    let work = store.work_to_change(&id)?;
    work.task(task_id)?;
    let mut written = Vec::new();
    for (name, bytes) in copies.values() {
        let path = work.files(task_id).join(name);
        if fs::metadata(&path).is_ok_and(|file| written.contains(&file.ino())) {
            return Err(format!("the name {name} is given twice; this disk takes two of the names as one"));
        }
        os::write_atomic(&path, bytes)?;
        written.push(fs::metadata(&path).map_err(|e| failed("read", &path, &e))?.ino());
    }
    store.record(&format!("{id}: the files of task {task_id}"))?;
    Ok(Reply::Json(work.changed(task_id)))
}

fn task_list(argv: &[String]) -> Outcome<Reply> {
    let args = Arguments::parse(argv, &["--work"], &["--json"]).map_err(usage(TASK_USAGE))?;
    args.exactly([]).map_err(usage(TASK_USAGE))?;
    let id = args.work()?;
    let store = Store::open_existing()?.ok_or_else(|| format!("no work {id:?}; `senpai work new` creates one"))?;
    let work = store.work(&id)?;
    let tasks = work.tasks()?;
    if args.option("--json").is_some() {
        let value = |(id, task): &(u32, Task)| work.task_value(*id, task, &Question::read(&work, *id, task)?).map(Value::Object);
        let values = tasks.iter().map(value).collect::<Outcome<Vec<_>>>()?;
        return Ok(Reply::Json(Value::Object(work.summary(&tasks).with("tasks", values))));
    }
    let mut text = work.headline(&tasks) + "\n";
    for (id, task) in &tasks {
        let waits = task.waits.as_ref().map(|waits| format!(" for {waits}")).unwrap_or_default();
        let note = task.note.as_ref().map(|note| format!(" ({note})")).unwrap_or_default();
        text.push_str(&format!("{id:>4}  {}{waits}  {}{note}\n", task.status, task.name));
        if let Some(next) = &task.next {
            text.push_str(&format!("      next: {next}\n"));
        }
        let question = Question::read(&work, *id, task)?;
        if let Some(due) = &question.due {
            text.push_str(&format!("      due: {}\n", os::parse_utc(due).map_or(due.clone(), os::local_minute)));
        }
        if question.has_unread_answer() {
            text.push_str(&format!("      answered: `senpai task wait {id}` prints it\n"));
        }
    }
    Ok(Reply::Text(text))
}

pub(crate) fn usage(usage: &'static str) -> impl Fn(String) -> String {
    move |message| format!("{message}\n{usage}")
}

pub(crate) type Action = fn(&[String]) -> Outcome<Reply>;

pub(crate) fn run(command: &str, help: &str, usage_text: &'static str, actions: &[(&str, Action)], argv: &[PyStr]) -> i32 {
    let outcome = || {
        let argv: Vec<String> = argv
            .iter()
            .map(|a| a.as_str().map(str::to_string).ok_or_else(|| "an argument is not UTF-8".to_string()))
            .collect::<Outcome<_>>()?;
        let first = argv.first().ok_or_else(|| usage(usage_text)("name an action".into()))?;
        let asks_help = |argument: Option<&String>| argument.is_some_and(|text| text == "-h" || text == "--help");
        if asks_help(Some(first)) {
            return Ok(Reply::Text(help.to_string()));
        }
        let (_, action) = actions
            .iter()
            .find(|(name, _)| name == first)
            .ok_or_else(|| usage(usage_text)(format!("unknown action {first:?}")))?;
        if asks_help(argv.get(1)) {
            return Ok(Reply::Text(help.to_string()));
        }
        action(&argv[1..])
    };
    let written = outcome().and_then(|reply| {
        let text = match reply {
            Reply::Json(value) => json::dumps(&value, json::DEFAULT) + "\n",
            Reply::Text(text) => text,
        };
        let mut stdout = std::io::stdout().lock();
        stdout
            .write_all(text.as_bytes())
            .and_then(|()| stdout.flush())
            .map_err(|e| format!("the command is complete, but its reply could not be written: {e}. Do not repeat a change."))
    });
    match written {
        Ok(()) => crate::EXIT_OK,
        Err(message) => {
            diag::write(&format!("senpai {command}: {}\n", message.trim_end()));
            crate::EXIT_ERROR
        }
    }
}

pub fn work_main(argv: &[PyStr]) -> i32 {
    let actions: [(&str, Action); 7] = [
        ("new", work_new),
        ("set", work_set),
        ("park", work_park),
        ("resume", work_resume),
        ("close", work_close),
        ("list", work_list),
        ("log", work_log),
    ];
    run("work", WORK_HELP, WORK_USAGE, &actions, argv)
}

pub fn task_main(argv: &[PyStr]) -> i32 {
    let actions: [(&str, Action); 6] =
        [("add", task_add), ("set", task_set), ("sketch", task_sketch), ("attach", task_attach), ("list", task_list), ("wait", question::wait)];
    run("task", TASK_HELP, TASK_USAGE, &actions, argv)
}
