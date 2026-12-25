//! What a task asks the person, and the answer. It is in a file beside the
//! task, because an older senpai refuses a task file with keys that it does not know.

use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::json::{self, Object, Value};
use crate::pystr::PyStr;
use crate::reviewer::{self, Starter};
use crate::snapshot::sha256_hex;
use crate::watch::{Event, Watch};
use crate::work::{self, failed, task_id, usage, Arguments, Outcome, Reply, Store, Task, Work};
use crate::{agents, diag, inbox, os, process, request};

const READERS: [(&str, &str); 3] = [("CLAUDE_CODE_SESSION_ID", "Claude"), ("PI_SESSION_ID", "Pi"), ("ANTIGRAVITY_CONVERSATION_ID", "Antigravity")];

#[derive(Default)]
pub(crate) struct Question {
    pub(crate) due: Option<String>,
    pub(crate) choices: Vec<String>,
    pub(crate) why: Option<String>,
    pub(crate) answer: Option<Answer>,
    /// Another one for each new question, also when the words stay the same.
    asked: String,
    /// Another one for each new question and each new answer.
    id: String,
}

#[derive(Clone)]
pub(crate) struct Answer {
    option: Option<String>,
    text: String,
    pub(crate) at: String,
    read: Option<Read>,
    /// The words that the person saw, because the task and its next question replace them.
    question: Value,
    /// `Question::asked_key` of that question.
    asked: String,
}

#[derive(Clone)]
struct Read {
    by: String,
    at: String,
}

fn text(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_pystr).map(PyStr::display)
}

impl Answer {
    fn parse(value: &Value) -> Outcome<Option<Self>> {
        if *value == Value::Null {
            return Ok(None);
        }
        let read = value.get("read").filter(|read| **read != Value::Null);
        let who_and_when = |read| Some(Read { by: text(read, "by")?, at: text(read, "at")? });
        let read = read.map(|read| who_and_when(read).ok_or("the answer has a damaged `read`")).transpose()?;
        Ok(Some(Self {
            option: text(value, "option"),
            text: text(value, "text").ok_or("the answer has no text")?,
            at: text(value, "at").ok_or("the answer has no time")?,
            read,
            question: value.get("question").cloned().unwrap_or(Value::Null),
            asked: text(value, "asked").unwrap_or_default(),
        }))
    }

    pub(crate) fn is_read(&self) -> bool {
        self.read.is_some()
    }

    fn says(&self, option: &Option<String>, text: &str) -> bool {
        self.option == *option && self.text == text
    }

    pub(crate) fn value(&self) -> Object {
        self.time_value().with("option", self.option.clone()).with("text", self.text.as_str()).with("question", self.question.clone())
    }

    /// Without the words, so an agent gets them only from `task wait`, which locks the answer.
    fn time_value(&self) -> Object {
        let read = self.read.as_ref().map(|read| Object::new().with("by", read.by.as_str()).with("at", read.at.as_str()));
        Object::new().with("at", self.at.as_str()).with("read", read)
    }

    pub(crate) fn listed_value(&self) -> Object {
        if self.is_read() { self.value() } else { self.time_value() }
    }
}

/// Changes when somebody asks something else, also with an older senpai, which knows only the task file.
fn words_of(task: &Task) -> String {
    let words = Value::Array(vec![task.name.as_str().into(), task.note.clone().into()]);
    sha256_hex(json::dumps(&words, json::COMPACT).as_bytes())
}

impl Question {
    pub(crate) fn read(work: &Work, id: u32, task: &Task) -> Outcome<Self> {
        let path = work.question_path(id);
        let written = match fs::read_to_string(&path) {
            Ok(written) => written,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(failed("read", &path, &e)),
        };
        Self::parse(&written, task).map_err(|e| format!("{}: {e}", path.display()))
    }

    fn parse(written: &str, task: &Task) -> Outcome<Self> {
        let value = json::loads_str(written).map_err(|e| e.0)?;
        let answer = Answer::parse(value.get("answer").unwrap_or(&Value::Null))?;
        let mut question = Self { due: text(&value, "due").filter(|_| task.status != "done"), ..Self::default() };
        if !task.waits_for_me() {
            question.answer = answer;
        } else if text(&value, "words").is_some_and(|words| words == words_of(task)) {
            let choices = value.get("choices").and_then(Value::as_array);
            question.choices = choices.into_iter().flatten().filter_map(Value::as_pystr).map(PyStr::display).collect();
            question.why = text(&value, "why");
            question.answer = answer.filter(|answer| !answer.is_read());
            question.asked = text(&value, "asked").unwrap_or_default();
            question.id = text(&value, "id").unwrap_or_default();
        }
        Ok(question)
    }

    pub(crate) fn save(&self, work: &Work, id: u32, task: &Task) -> Outcome<()> {
        let path = work.question_path(id);
        let is_empty = self.due.is_none() && self.choices.is_empty() && self.answer.is_none();
        if is_empty && !path.exists() {
            return Ok(());
        }
        let value = Object::new()
            .with("due", self.due.clone())
            .with("choices", self.choices_value())
            .with("why", self.why.clone())
            .with("answer", self.answer.as_ref().map(|answer| answer.value().with("asked", answer.asked.as_str())))
            .with("asked", self.asked.as_str())
            .with("id", self.id.as_str())
            .with("words", words_of(task));
        os::write_atomic(&path, (json::dumps(&Value::Object(value), json::DEFAULT) + "\n").as_bytes())
    }

    /// True also when the task does not wait any more: a `task wait` that was killed, or an older
    /// senpai, can leave it so.
    pub(crate) fn has_unread_answer(&self) -> bool {
        self.answer.as_ref().is_some_and(|answer| !answer.is_read())
    }

    pub(crate) fn unread_refusal(id: u32, work: &str) -> String {
        format!("the user answered task {id}, and nobody read it yet; run `senpai task wait {id} --work {work}` first")
    }

    /// What an answer must name, so that it never answers a question that the person did not see.
    pub(crate) fn key(&self, task: &Task) -> String {
        format!("{}.{}", self.asked_key(task), self.id)
    }

    fn asked_key(&self, task: &Task) -> String {
        format!("{}.{}", words_of(task), self.asked)
    }

    pub(crate) fn choices_value(&self) -> Vec<Value> {
        self.choices.iter().map(|choice| choice.as_str().into()).collect()
    }

    /// True until the first `task set` after the answer was read: the agent that read it can be gone.
    pub(crate) fn is_left_after_reading(&self, task: &Task) -> Option<&str> {
        let read = self.answer.as_ref()?.read.as_ref()?;
        (task.status == "doing" && task.updated.as_ref() <= Some(&read.at)).then_some(read.by.as_str())
    }

    pub(crate) fn set_due(&mut self, args: &Arguments, task: &Task) -> Outcome<()> {
        match args.option("--due") {
            Some(_) if task.status == "done" => return Err("a task that is done takes no --due".into()),
            Some("none") => self.due = None,
            Some(due) => {
                let seconds = os::parse_local_minute(due);
                self.due = Some(os::utc_text(seconds.ok_or_else(|| format!("--due needs a day and a time of this computer, such as \"2026-12-28 17:00\", not {due:?}"))?));
            }
            None if task.status == "done" => self.due = None,
            None => {}
        }
        Ok(())
    }

    /// `task` has its new state already.
    pub(crate) fn ask(&mut self, args: &Arguments, task: &Task) -> Outcome<()> {
        let choices = args.all("--choice").iter().map(|choice| work::one_line("--choice text", choice)).collect::<Outcome<Vec<_>>>()?;
        let why = args.option("--why").map(|why| work::one_line("--why text", why)).transpose()?;
        if args.option("--status").is_some() || !task.waits_for_me() || !choices.is_empty() {
            self.choices.clear();
            self.why = None;
        }
        if let Some(twice) = choices.iter().enumerate().find(|(i, choice)| choices[..*i].contains(choice)) {
            return Err(format!("the choice {:?} is given twice", twice.1));
        }
        if !choices.is_empty() {
            if !task.waits_for_me() {
                return Err("--choice needs a task that waits for the user: --status waiting --waits me".into());
            }
            self.choices = choices;
        }
        if why.is_some() {
            if self.choices.len() < 2 {
                return Err("--why says why the first of two or more --choice is the best one".into());
            }
            self.why = why;
        }
        if task.waits_for_me() {
            self.answer = None;
            (self.asked, self.id) = (os::token_urlsafe(9), os::token_urlsafe(9));
        }
        Ok(())
    }
}

pub(crate) type Refusal = (u16, String);

pub(crate) fn save_answer(body: &[u8]) -> Result<(), Refusal> {
    let bad = |text: &str| (400, text.to_string());
    let sent = std::str::from_utf8(body).ok().and_then(|text| json::loads_str(text).ok()).ok_or_else(|| bad("the answer is not valid JSON"))?;
    let names = (text(&sent, "work"), sent.get("task").and_then(Value::as_int).and_then(|id| u32::try_from(id).ok()), text(&sent, "question"));
    let (Some(id), Some(number), Some(key)) = names else { return Err(bad("the answer needs its work, task and question")) };
    work::check_work_id(&id).map_err(|e| (400, e))?;
    let said = text(&sent, "text").unwrap_or_default().trim().to_string();
    let option = match sent.get("option") {
        None | Some(Value::Null) => None,
        Some(Value::Str(option)) => Some(option.display()),
        Some(_) => return Err(bad("that option is not one of the choices")),
    };
    if option.is_none() && said.is_empty() {
        return Err(bad("pick an option or write an answer"));
    }

    let failure = |error| (500, error);
    let old = |text: &str| (409, text.to_string());
    let store = Store::open_existing().map_err(failure)?.ok_or_else(|| old("This task is not there any more."))?;
    let work = store.work(&id).map_err(|e| (409, e))?;
    let task = work.task(number).map_err(|e| (409, e))?;
    let mut question = Question::read(&work, number, &task).map_err(failure)?;
    if question.key(&task) != key || work.state() == "closed" || !task.waits_for_me() {
        return match &question.answer {
            Some(answer) if answer.says(&option, &said) => Ok(()),
            Some(Answer { read: Some(read), .. }) => Err((409, format!("{} read your answer before this one, so this one is not saved. Write it in the chat.", read.by))),
            _ if work.state() == "closed" => Err(old("This work is closed, so the answer is not saved.")),
            _ if !task.waits_for_me() => Err(old("This task does not wait for you any more, so the answer is not saved.")),
            Some(_) => Err(old("This task got another answer in the meantime, so this one is not saved. Look at it before you change it.")),
            None => Err(old("The question changed in the meantime, so the answer is not saved. Look at it again.")),
        };
    }
    if option.as_ref().is_some_and(|option| !question.choices.contains(option)) {
        return Err(bad("that option is not one of the choices"));
    }
    let asked = Object::new().with("name", task.name.as_str()).with("note", task.note.clone()).with("choices", question.choices_value());
    question.answer =
        Some(Answer { option, text: said, at: os::utc_timestamp(), read: None, question: Value::Object(asked), asked: question.asked_key(&task) });
    question.id = os::token_urlsafe(9);
    question.save(&work, number, &task).map_err(failure)?;
    if let Err(error) = store.record(&format!("{id}: the answer of task {number}")) {
        diag::write(&format!("senpai serve: {error}\n"));
    }
    Ok(())
}

fn waits() -> Outcome<PathBuf> {
    Ok(inbox::home().map_err(|e| e.message())?.join("waits"))
}

/// The page shows who waits for an answer from this file, which counts only while its process runs.
struct Waiting(PathBuf);

impl Waiting {
    fn start(target: &str, reader: &str) -> Outcome<Self> {
        let folder = waits()?;
        for (name, path) in agents::files(&folder) {
            if agents::is_running(&name) == Some(false) {
                let _ = fs::remove_file(path);
            }
        }
        let own = std::process::id();
        let started = process::find(own).ok_or("unable to read the start of this process")?.started;
        let path = folder.join(format!("{own}-{started}"));
        os::write_atomic(&path, format!("{target}\n{reader}\n").as_bytes())?;
        Ok(Self(path))
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn target(work: &str, task: u32) -> String {
    format!("{work}#{task}")
}

pub(crate) fn reader(work: &str, task: u32) -> Option<String> {
    let target = target(work, task);
    agents::files(&waits().ok()?).into_iter().find_map(|(name, path)| {
        let text = fs::read_to_string(path).ok()?;
        let (waits_for, reader) = text.trim_end().split_once('\n')?;
        (waits_for == target && agents::is_running(&name) == Some(true)).then(|| reader.to_string())
    })
}

fn own_name() -> &'static str {
    let set = |name: &str| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    let mut found = READERS.iter().filter(|(name, _)| set(name));
    match (found.next(), found.next()) {
        (Some((_, name)), None) => name,
        _ => "An agent",
    }
}

/// `waits_for` is the question of the first look, so a wait never gets the answer to another one.
fn take_answer(work_id: &str, id: u32, waits_for: &mut Option<String>) -> Outcome<Option<Answer>> {
    let store = Store::open()?;
    let work = store.work(work_id)?;
    if work.state() == "closed" {
        return Err(format!("the work {work_id} is closed, so nobody answers task {id}"));
    }
    let mut task = work.task(id)?;
    let mut question = Question::read(&work, id, &task)?;
    let answer = question.answer.take().filter(|answer| task.status == "doing" || !answer.is_read());
    let asked = answer.as_ref().map(|answer| answer.asked.clone()).or_else(|| task.waits_for_me().then(|| question.asked_key(&task)));
    if waits_for.as_ref().zip(asked.as_ref()).is_some_and(|(first, now)| first != now) {
        return Err(format!("the question of task {id} changed while this command waited, so it ends without an answer. Read the task, and run this again only if you want the answer to the new question"));
    }
    let Some(mut answer) = answer else {
        return if asked.is_some() { *waits_for = asked; Ok(None) } else { Err(format!("task {id} does not wait for the user; ask with `senpai task set {id} --status waiting --waits me --note TEXT`")) };
    };
    if let Some(read) = &answer.read {
        let was_read = format!("{} read", read.by);
        if waits_for.is_some() {
            return Err(format!("{was_read} the answer of task {id} at {}, so another agent continues with it", read.at));
        }
        diag::write(&format!("senpai task: {was_read} this answer before, at {}\n", read.at));
        return Ok(Some(answer));
    }
    if task.waits_for_me() {
        (task.status, task.waits, task.note) = ("doing".to_string(), None, None);
        work.save(id, &mut task)?;
    }
    answer.read = Some(Read { by: own_name().to_string(), at: os::utc_timestamp() });
    question = Question { due: question.due, answer: Some(answer.clone()), ..Question::default() };
    question.save(&work, id, &task)?;
    if let Err(error) = store.record(&format!("{work_id}: the answer of task {id} is read")) {
        diag::write(&format!("senpai task: {error}\n"));
    }
    Ok(Some(answer))
}

pub(crate) fn wait(argv: &[String]) -> Outcome<Reply> {
    let args = Arguments::parse(argv, &["--work"], &[]).map_err(usage(work::TASK_USAGE))?;
    let [task_text] = args.exactly(["ID"]).map_err(usage(work::TASK_USAGE))?;
    let id = task_id(task_text)?;
    let work_id = args.work()?;
    let starter = Starter::find();
    let limit = reviewer::resolve_timeout().map_err(|e| e.message())?;
    let deadline = limit.and_then(|seconds| Instant::now().checked_add(Duration::from_secs(seconds)));
    let folder = Store::open_existing()?.map(|store| store.work(&work_id)).transpose()?.map(|work| work.question_path(id));
    let folder = folder.ok_or_else(|| format!("no work {work_id:?}; `senpai work new` creates one"))?;
    let tasks = folder.parent().ok_or("a task has a folder")?;
    if !tasks.is_dir() {
        return Err(format!("no task {id} in {work_id}"));
    }
    let watch = Watch::new(&[tasks, tasks.parent().ok_or("a work has a folder")?], starter.parent()).map_err(|e| failed("watch", tasks, &e))?;
    let gone = || Err("the program that started this wait is gone, so the answer stays for the next one".into());
    let mut waiting = None;
    let mut waits_for = None;
    let answer = loop {
        if watch.process_ended() || starter.is_gone() {
            return gone();
        }
        if let Some(answer) = take_answer(&work_id, id, &mut waits_for)? {
            break answer;
        }
        if waiting.is_none() {
            waiting = Some(Waiting::start(&target(&work_id, id), own_name())?);
            diag::write(&format!("senpai task: waiting for the answer to task {id} on the page of `senpai open`\n"));
        }
        let left = deadline.map(|deadline| deadline.saturating_duration_since(Instant::now()));
        match watch.wait(left).map_err(|e| failed("watch", tasks, &e))? {
            Event::Change => {}
            Event::ProcessEnd => return gone(),
            Event::Timeout => {
                let seconds = limit.unwrap_or_default();
                let unit = if seconds == 1 { "second" } else { "seconds" };
                return Err(format!("nobody answered within {seconds} {unit}. The question stays on the page; run this again to wait on"));
            }
        }
    };
    Ok(Reply::Json(Value::Object(
        Object::new()
            .with("version", request::PROTOCOL_VERSION)
            .with("work", work_id)
            .with("task", id)
            .with("option", answer.option)
            .with("text", answer.text)
            .with("question", answer.question),
    )))
}
