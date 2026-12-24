use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::json::{self, Object, Value};
use crate::pystr::PyStr;
use crate::{diag, inbox, os, yaml};

pub(crate) const WORK_ENV: &str = "SENPAI_WORK";
const STATUSES: [&str; 6] = ["todo", "doing", "waiting", "blocked", "later", "done"];
const MAX_TEXT_CHARS: usize = 200;
const MAX_NEXT_CHARS: usize = 1000;
const MAX_SKETCH_BYTES: u64 = 256 * 1024;
pub(crate) const LONG_SKETCH_LINES: usize = 60;
const MAX_ATTACHMENT_BYTES: u64 = 20 * 1024 * 1024;

const WORK_USAGE: &str = "usage: senpai work {new,list,log} ...\n";
const WORK_HELP: &str = "usage: senpai work {new,list,log} ...

Keep the tasks of each piece of work in senpai's private folder.

  new TITLE [--repo DIR]... [--label TEXT]   create a piece of work and print its id
  list [--json]                              each piece of work and its progress
  log TEXT [--work ID]                       add an entry to log.jsonl

--work defaults to SENPAI_WORK.
";
const TASK_USAGE: &str = "usage: senpai task {add,set,sketch,attach,list} ...\n";
const TASK_HELP: &str = "usage: senpai task {add,set,sketch,attach,list} ... [--work ID]

Change or list the tasks of one piece of work. --work defaults to SENPAI_WORK.

  add NAME [FIELD]...              print the id of the new task
  set ID [--name NAME] [FIELD]...  change a task
  sketch ID FILE                   save its sketch; - reads stdin
  attach ID FILE...                copy mockups or proof into it
  list [--json]                    every task and its status

fields: --status S, --waits W, --note TEXT, --next TEXT

statuses: todo, doing, waiting, blocked, later, done
  waiting needs --waits: a name, \"me\" for the person who reads the page, or \"task 2\"
  blocked needs --note, the reason
  a new status drops the old --waits and --note
--next is what the next session does first; it stays until the task is done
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
            if !values.is_empty() && name != "--repo" {
                return Err(format!("{name} is given twice"));
            }
            values.push(value);
        }
        Ok(parsed)
    }

    pub(crate) fn option(&self, name: &str) -> Option<&str> {
        self.options.get(name).and_then(|values| values.first()).map(String::as_str)
    }

    pub(crate) fn exactly<const N: usize>(&self, names: [&str; N]) -> Outcome<[&str; N]> {
        let given: Vec<&str> = self.positional.iter().map(String::as_str).collect();
        given.try_into().map_err(|_| match N {
            0 => "this command takes no positional argument".to_string(),
            _ => format!("expected {}", names.join(" ")),
        })
    }

    fn work(&self) -> Outcome<String> {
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
        return Err(format!("{id:?} is not a work id"));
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

fn one_line(what: &str, text: &str) -> Outcome<String> {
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
    note: Option<String>,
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

struct Store {
    root: PathBuf,
    _lock: File,
}

impl Store {
    fn open_existing() -> Outcome<Option<Self>> {
        let root = inbox::home().map_err(|e| e.message())?.join("work");
        if !root.is_dir() {
            return Ok(None);
        }
        Self::open().map(Some)
    }

    fn open() -> Outcome<Self> {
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
        inherit(&lock).map_err(|e| failed("share", &lock_path, &e))?;
        let store = Self { root: home.join("work"), _lock: lock };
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
        run_git(&mut command, "init", &[0])?;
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
        run_git(command.args(args), args[0], allowed)
    }

    fn record(&self, saved: &str) -> Outcome<()> {
        let commit = || {
            self.git(&["add", "--all", "--", ".", ":(exclude,glob)**/.*"], &[0])?;
            if self.git(&["diff", "--cached", "--quiet"], &[0, 1])? == 1 {
                self.git(&["commit", "--quiet", "-m", saved], &[0])?;
            }
            Ok(())
        };
        commit().map_err(|e: String| format!("{saved} is saved, but not in the history; the next change records it. Do not repeat this command. {e}"))
    }

    fn work(&self, id: &str) -> Outcome<Work> {
        Work::read(&self.root, id)
    }

    fn works(&self) -> Outcome<Vec<Work>> {
        work_ids(&self.root)?.iter().map(|id| self.work(id)).collect()
    }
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
        Ok(Self { id: id.to_string(), dir, title, details })
    }

    fn path(&self, task: u32) -> PathBuf {
        self.dir.join(format!("tasks/{task}.yaml"))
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

    fn save(&self, id: u32, task: &mut Task) -> Outcome<()> {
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

    pub(crate) fn task_value(&self, id: u32, task: &Task) -> Outcome<Object> {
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
            .with("files", files))
    }

    fn summary(&self, tasks: &[(u32, Task)]) -> Object {
        let mut summary = Object::new().with("id", self.id.as_str()).with("title", self.title.as_str());
        for key in ["label", "repos"] {
            summary.insert(key, self.details.get(key).cloned().unwrap_or(Value::Null));
        }
        summary
            .with("path", self.dir.to_string_lossy().into_owned())
            .with("done", tasks.iter().filter(|(_, task)| task.status == "done").count())
            .with("total", tasks.len())
    }

    fn progress(&self, tasks: &[(u32, Task)]) -> String {
        format!("{}: {} of {} done", self.title, tasks.iter().filter(|(_, task)| task.status == "done").count(), tasks.len())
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

fn run_git(command: &mut Command, name: &str, allowed: &[i32]) -> Outcome<i32> {
    let output = command.stdin(Stdio::null()).output().map_err(|e| format!("unable to run git: {e}"))?;
    let code = output.status.code().unwrap_or(-1);
    if allowed.contains(&code) {
        return Ok(code);
    }
    Err(format!("git {name} failed: {}", String::from_utf8_lossy(&output.stderr).trim()))
}

/// Lets each child process hold `file` open, and with it the lock on it.
fn inherit(file: &File) -> std::io::Result<()> {
    // SAFETY: fcntl on a descriptor that `file` owns.
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETFD, 0) } == -1 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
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
    let args = Arguments::parse(argv, &["--repo", "--label"], &[]).map_err(usage(WORK_USAGE))?;
    let [title] = args.exactly(["TITLE"]).map_err(usage(WORK_USAGE))?;
    let title = one_line("title", title)?;
    let id = slug(&title).ok_or("the title needs at least one letter or digit from a-z or 0-9, and an id of at most 80 characters")?;
    let mut details = format!("title: {}\n", quoted(&title));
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
    os::write_atomic(&dir.join("work.yaml"), details.as_bytes())?;
    store.record(&format!("work {id}"))?;
    Ok(Reply::Json(Value::Object(Object::new().with("work", id))))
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
        text.push_str(&format!("{}  {}\n", work.id, work.progress(&tasks)));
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
    let path = work.dir.join("log.jsonl");
    append_line(&path, &json::dumps(&Value::Object(entry), json::DEFAULT)).map_err(|e| failed("write", &path, &e))?;
    store.record(&format!("{id}: a log entry"))?;
    Ok(Reply::Json(Value::Object(Object::new().with("work", id))))
}

const TASK_FIELDS: [&str; 6] = ["--work", "--name", "--status", "--waits", "--note", "--next"];

fn next_step(args: &Arguments) -> Outcome<Option<String>> {
    args.option("--next").map(|text| line_of("--next text", text, MAX_NEXT_CHARS)).transpose()
}

fn reason(args: &Arguments) -> Outcome<(Option<String>, Option<String>)> {
    let waits = args.option("--waits").map(|text| one_line("--waits text", text)).transpose()?;
    let note = args.option("--note").map(|text| one_line("--note text", text)).transpose()?;
    Ok((waits, note))
}

fn task_add(argv: &[String]) -> Outcome<Reply> {
    let args = Arguments::parse(argv, &["--work", "--status", "--waits", "--note", "--next"], &[]).map_err(usage(TASK_USAGE))?;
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
    let id = args.work()?;
    let store = Store::open()?;
    let work = store.work(&id)?;
    let task_id = work.ids()?.last().map_or(1, |last| last + 1);
    work.save(task_id, &mut task)?;
    store.record(&format!("{id}: task {task_id}"))?;
    Ok(Reply::Json(work.changed(task_id)))
}

fn task_set(argv: &[String]) -> Outcome<Reply> {
    let args = Arguments::parse(argv, &TASK_FIELDS, &[]).map_err(usage(TASK_USAGE))?;
    let [task_text] = args.exactly(["ID"]).map_err(usage(TASK_USAGE))?;
    let task_id = task_id(task_text)?;
    if !TASK_FIELDS[1..].iter().any(|name| args.option(name).is_some()) {
        return Err("there is nothing to change; give --name, --status, --waits, --note or --next".into());
    }
    let (waits, note) = reason(&args)?;
    let next = next_step(&args)?;
    let id = args.work()?;
    let store = Store::open()?;
    let work = store.work(&id)?;
    let mut task = work.task(task_id)?;
    if let Some(name) = args.option("--name") {
        task.name = one_line("name", name)?;
    }
    if let Some(status) = args.option("--status") {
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
    work.save(task_id, &mut task)?;
    store.record(&format!("{id}: task {task_id}"))?;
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
    let work = store.work(&id)?;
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
    let work = store.work(&id)?;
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
        let values = tasks.iter().map(|(id, task)| work.task_value(*id, task).map(Value::Object)).collect::<Outcome<Vec<_>>>()?;
        return Ok(Reply::Json(Value::Object(work.summary(&tasks).with("tasks", values))));
    }
    let mut text = work.progress(&tasks) + "\n";
    for (id, task) in &tasks {
        let waits = task.waits.as_ref().map(|waits| format!(" for {waits}")).unwrap_or_default();
        let note = task.note.as_ref().map(|note| format!(" ({note})")).unwrap_or_default();
        text.push_str(&format!("{id:>4}  {}{waits}  {}{note}\n", task.status, task.name));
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
    run("work", WORK_HELP, WORK_USAGE, &[("new", work_new), ("list", work_list), ("log", work_log)], argv)
}

pub fn task_main(argv: &[PyStr]) -> i32 {
    let actions: [(&str, Action); 5] =
        [("add", task_add), ("set", task_set), ("sketch", task_sketch), ("attach", task_attach), ("list", task_list)];
    run("task", TASK_HELP, TASK_USAGE, &actions, argv)
}
