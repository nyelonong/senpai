//! How the state of a work changes. The commands and the page follow the same rules here.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;

use crate::diag;
use crate::json::{self, Object, Value};
use crate::os::{self, Staged};
use crate::pystr::PyStr;
use crate::question::Question;
use crate::work::{check_work_id, one_line, work_rules, NoRoom, Outcome, Store, Work, OPEN_STATUSES};

pub(crate) enum Change {
    Park { reason: String },
    Finish { note: Option<String>, answers: Vec<String> },
    Drop { reason: String, answers: Vec<String> },
    Resume,
}

pub(crate) enum Refused {
    Closed,
    AlreadyActive,
    OpenTasks(Vec<(u32, String)>),
    UnreadAnswer(u32),
    Answers { given: usize, questions: Vec<String> },
    NoRoom(NoRoom),
    Cannot(String),
    NotSaved(String),
}

impl From<String> for Refused {
    fn from(error: String) -> Self {
        Self::Cannot(error)
    }
}

impl Refused {
    pub(crate) fn command_text(&self, id: &str) -> String {
        match self {
            Self::Closed => closed_text(id),
            Self::AlreadyActive => format!("the work {id} is already active"),
            Self::OpenTasks(open) => {
                let open: String = open.iter().map(|(task, name)| format!("\n  task {task} {name}")).collect();
                format!("the work still has open tasks:{open}\nFinish them, set them to later, or close it with --outcome dropped.")
            }
            Self::UnreadAnswer(task) => Question::unread_refusal(*task, id),
            Self::Answers { given, questions } => {
                let mut message = format!("--answer: expected {}, got {given}", questions.len());
                for (number, question) in (1..).zip(questions) {
                    message.push_str(&format!("\n  {number}. {question}"));
                }
                if !questions.is_empty() {
                    message.push_str("\nGive one --answer TEXT for each question, in this order. Ask the person when you do not know an answer.");
                }
                message
            }
            Self::NoRoom(no_room) => no_room.command_text(),
            Self::Cannot(error) => error.clone(),
            Self::NotSaved(error) => format!("nothing is changed: {error}"),
        }
    }

    fn for_page(self) -> PageRefusal {
        let conflict = |reason: &str, text: &str| (409, says(text).with("reason", reason));
        match self {
            Self::Closed | Self::AlreadyActive => (409, says("This work changed in the meantime, so nothing is changed.")),
            Self::OpenTasks(_) => conflict("open", "This work still has open tasks, so nothing is changed."),
            Self::UnreadAnswer(_) => conflict("unread", "No agent has read your answer yet, so nothing is changed."),
            Self::Answers { .. } => conflict("questions", "The closing questions changed in the meantime, so nothing is changed."),
            Self::NoRoom(NoRoom { max, active }) => {
                let text = format!("{} works are active and the limit is {max}, so nothing is changed.", active.len());
                let active: Vec<Value> = active.into_iter().map(|(id, _)| id.into()).collect();
                (409, says(&text).with("limit", max).with("active", active))
            }
            Self::Cannot(error) | Self::NotSaved(error) => (500, says(&format!("Nothing is changed. {error}"))),
        }
    }
}

fn says(text: &str) -> Object {
    Object::new().with("error", text)
}

pub(crate) fn closed_text(id: &str) -> String {
    format!("the work {id} is closed. Do not reopen it yourself; when the user wants it back, `senpai work resume {id}` makes it active again")
}

pub(crate) type Keys<'a> = Vec<(&'a str, Option<&'a str>)>;

pub(crate) struct Planned<'a> {
    work: &'a Work,
    old: String,
    new: String,
    entry: Option<Object>,
}

impl<'a> Planned<'a> {
    pub(crate) fn new(work: &'a Work, keys: &Keys, entry: Option<Object>) -> Outcome<Self> {
        let (old, new) = work.old_and_new_text(keys)?;
        Ok(Self { work, old, new, entry })
    }

    fn stage(&self, text: &str) -> Result<Staged, Refused> {
        Staged::new(&self.work.path_of_details(), text.as_bytes()).map_err(Refused::NotSaved)
    }
}

fn open_tasks(work: &Work) -> Outcome<Vec<(u32, String)>> {
    let tasks = work.tasks()?.into_iter().filter(|(_, task)| OPEN_STATUSES.contains(&task.status.as_str()));
    Ok(tasks.map(|(id, task)| (id, task.name)).collect())
}

fn unread_answer(work: &Work) -> Outcome<Option<u32>> {
    let is_unread = |id: &u32| work.task(*id).and_then(|task| Question::read(work, *id, &task)).is_ok_and(|question| question.has_unread_answer());
    Ok(work.ids()?.into_iter().find(is_unread))
}

fn answered(questions: &[String], answers: &[String]) -> Result<Vec<Value>, Refused> {
    if answers.len() != questions.len() {
        return Err(Refused::Answers { given: answers.len(), questions: questions.to_vec() });
    }
    let pair = |(question, answer): (&String, &String)| {
        Ok(Value::Object(Object::new().with("question", question.as_str()).with("answer", one_line("answer", answer)?)))
    };
    questions.iter().zip(answers).map(pair).collect()
}

fn plan<'a>(store: &Store, work: &'a Work, change: &Change, parked_before: &[&str]) -> Result<Planned<'a>, Refused> {
    let entry = |text: String| Object::new().with("ts", os::utc_timestamp()).with("text", text);
    let was_closed = work.state() == "closed";
    if was_closed && !matches!(change, Change::Resume) {
        return Err(Refused::Closed);
    }
    let close = |outcome: &str, note: Option<&str>, answers: &[String]| {
        if let Some(task) = unread_answer(work)? {
            return Err(Refused::UnreadAnswer(task));
        }
        let answers = answered(&work_rules()?.close_questions, answers)?;
        let mut entry = entry(closed_as(outcome, note));
        if !answers.is_empty() {
            entry.insert("answers", Value::Array(answers));
        }
        Ok(Planned::new(work, &vec![("state", Some("closed")), ("outcome", Some(outcome)), ("note", note)], Some(entry))?)
    };
    match change {
        Change::Park { reason } => {
            Ok(Planned::new(work, &vec![("state", Some("parked")), ("note", Some(reason))], Some(entry(parked(reason))))?)
        }
        Change::Finish { note, answers } => {
            let open = open_tasks(work)?;
            if !open.is_empty() {
                return Err(Refused::OpenTasks(open));
            }
            close("done", note.as_deref(), answers)
        }
        Change::Drop { reason, answers } => close("dropped", Some(reason), answers),
        Change::Resume => {
            if work.state() == "active" {
                return Err(Refused::AlreadyActive);
            }
            if let Some(no_room) = store.no_room(work_rules()?.max_active, parked_before)? {
                return Err(Refused::NoRoom(no_room));
            }
            let note = work.text("note");
            let before = if was_closed {
                format!("Reopened; it was closed as {}", work.text("outcome").unwrap_or_default())
            } else {
                "Resumed; it was parked".to_string()
            };
            let entry = entry(before + &with_reason(note.as_deref()));
            Ok(Planned::new(work, &vec![("state", None), ("outcome", None), ("note", None)], Some(entry))?)
        }
    }
}

fn parked(reason: &str) -> String {
    format!("Parked: {reason}")
}

fn closed_as(outcome: &str, note: Option<&str>) -> String {
    format!("Closed as {outcome}{}", with_reason(note))
}

fn with_reason(note: Option<&str>) -> String {
    note.map(|note| format!(": {note}")).unwrap_or_default()
}

pub(crate) fn make(store: &Store, changes: &[(Work, Change)]) -> Result<Saved, Refused> {
    let mut parked = Vec::new();
    let mut planned = Vec::new();
    for (work, change) in changes {
        planned.push(plan(store, work, change, &parked)?);
        if matches!(change, Change::Park { .. }) {
            parked.push(work.id.as_str());
        }
    }
    save(store, planned)
}

pub(crate) struct Saved {
    pub(crate) not_in_history: Option<String>,
}

struct LogEntry {
    path: PathBuf,
    length: Option<u64>,
}

impl LogEntry {
    fn add(work: &Work, entry: &Object) -> Outcome<Self> {
        let path = work.log_path();
        let added = Self { length: fs::metadata(&path).ok().map(|file| file.len()), path };
        work.add_to_log(entry).map_err(|error| added.undo().map_or(error.clone(), |why| format!("{error}; {why}")))?;
        Ok(added)
    }

    fn undo(&self) -> Option<String> {
        let undone = match self.length {
            Some(length) => OpenOptions::new().write(true).open(&self.path).and_then(|file| file.set_len(length)),
            None => fs::remove_file(&self.path),
        };
        let error = undone.err().filter(|error| error.kind() != std::io::ErrorKind::NotFound)?;
        Some(format!("{} still tells of it: {error}", self.path.display()))
    }
}

pub(crate) fn save(store: &Store, planned: Vec<Planned>) -> Result<Saved, Refused> {
    store.commit("edits by hand").map_err(Refused::NotSaved)?;
    let new = planned.iter().map(|change| change.stage(&change.new)).collect::<Result<Vec<_>, _>>()?;
    // Written before the first change, so that a full disk cannot stop the way back.
    let earlier = &planned[..planned.len().saturating_sub(1)];
    let mut old = earlier.iter().map(|change| change.stage(&change.old)).collect::<Result<Vec<_>, _>>()?.into_iter();
    let mut entries: Vec<LogEntry> = Vec::new();
    let undo = |entries: &[LogEntry], replaced: Vec<Staged>, mut error: String| {
        let undone = replaced.into_iter().filter_map(|old| old.replace().err()).chain(entries.iter().filter_map(LogEntry::undo));
        for why in undone.collect::<Vec<_>>() {
            error.push_str(&format!("; {why}"));
        }
        Refused::NotSaved(error)
    };
    for change in &planned {
        if let Some(entry) = &change.entry {
            entries.push(LogEntry::add(change.work, entry).map_err(|error| undo(&entries, Vec::new(), error))?);
        }
    }
    let mut replaced = Vec::new();
    for new in new {
        if let Err(error) = new.replace() {
            return Err(undo(&entries, replaced, error));
        }
        replaced.extend(old.next());
    }
    let names: Vec<String> = planned.iter().map(|change| format!("work {}", change.work.id)).collect();
    Ok(Saved { not_in_history: store.record(&names.join(" and ")).err() })
}

const LOG_END_BYTES: u64 = 64 * 1024;
const CHANGES: [&str; 4] = ["Parked: ", "Closed as ", "Resumed; ", "Reopened; "];

/// The last entry of a change of the state that is wanted.
fn last_entry(work: &Work, is_wanted: impl Fn(&str) -> bool, most_bytes: u64) -> Option<(u64, Value)> {
    let mut log = File::open(work.log_path()).ok()?;
    let start = log.metadata().ok()?.len().saturating_sub(most_bytes);
    log.seek(SeekFrom::Start(start)).ok()?;
    let mut end = Vec::new();
    log.read_to_end(&mut end).ok()?;
    let mut line_end = end.len();
    for line in end.rsplit(|byte| *byte == b'\n') {
        let line_start = line_end - line.len();
        let line = std::str::from_utf8(line).ok().filter(|line| CHANGES.iter().any(|start| line.contains(start)));
        let entry = line.and_then(|line| json::loads_str(line).ok());
        if let Some(entry) = entry.filter(|entry| entry.get("text").and_then(Value::as_pystr).is_some_and(|text| is_wanted(&text.display()))) {
            return Some((start + line_start as u64, entry));
        }
        line_end = line_start.saturating_sub(1);
    }
    None
}

/// Another one for each park and close, also with the same reason.
pub(crate) fn stop_key(work: &Work) -> Option<String> {
    let (outcome, note) = (work.text("outcome").unwrap_or_default(), work.text("note").unwrap_or_default());
    let text = match work.state().as_str() {
        "active" => return None,
        "parked" => parked(&note),
        _ => closed_as(&outcome, work.text("note").as_deref()),
    };
    let place = last_entry(work, |found| found == text, u64::MAX).map(|(place, _)| place.to_string()).unwrap_or_default();
    Some([work.id.clone(), work.state(), outcome, note, place].join("\n"))
}

/// Another one after each change of the state, so that a late copy of a request
/// does not change it again.
pub(crate) fn since(work: &Work) -> Option<i128> {
    let is_change = |text: &str| CHANGES.iter().any(|start| text.starts_with(start));
    last_entry(work, is_change, LOG_END_BYTES).map(|(place, _)| place.into())
}

/// The page asks for them every 3 seconds, so this reads only the end of a long log.
pub(crate) fn closing_answers(work: &Work) -> Option<Value> {
    if work.state() != "closed" {
        return None;
    }
    let closing = closed_as(&work.text("outcome").unwrap_or_default(), work.text("note").as_deref());
    last_entry(work, |found| found == closing, LOG_END_BYTES)?.1.get("answers").cloned()
}

pub(crate) type PageRefusal = (u16, Object);

struct Asked {
    id: String,
    /// The state that the person saw.
    from: String,
    /// What `since` was for the person. A page from an earlier senpai does not send it.
    since: Option<Option<i128>>,
    change: Change,
    questions: Option<Vec<String>>,
}

impl Asked {
    /// The work that the person parks to make room comes first.
    fn parse(body: &[u8]) -> Outcome<Vec<Self>> {
        let sent = std::str::from_utf8(body).ok().and_then(|text| json::loads_str(text).ok()).ok_or("the request is not valid JSON")?;
        let text = |value: &Value, key: &str| value.get(key).and_then(Value::as_pystr).map(PyStr::display);
        let id = |value: &Value| {
            let id = text(value, "work").ok_or("name the work")?;
            check_work_id(&id)?;
            Ok::<_, String>(id)
        };
        let since = |value: &Value| match value.get("since") {
            None => Ok(None),
            Some(Value::Null) => Ok(Some(None)),
            Some(since) => since.as_int().map(|since| Some(Some(since))).ok_or("since must be a number of the list"),
        };
        let reason = |value: &Value| one_line("reason", &text(value, "note").unwrap_or_default());
        let pairs = sent.get("answers").and_then(Value::as_array).into_iter().flatten().map(|pair| match pair.as_array().map(|pair| pair.as_slice()) {
            Some([question, answer]) => Some((question.as_pystr()?.display(), answer.as_pystr()?.display())),
            _ => None,
        });
        let (questions, answers) = pairs.collect::<Option<Vec<_>>>().ok_or("each answer needs its question")?.into_iter().unzip();
        let to = text(&sent, "to").unwrap_or_default();
        let change = match to.as_str() {
            "active" => Change::Resume,
            "parked" => Change::Park { reason: reason(&sent)? },
            "done" => Change::Finish { note: None, answers },
            "dropped" => Change::Drop { reason: reason(&sent)?, answers },
            _ => return Err("the new state must be active, parked, done or dropped".into()),
        };
        let mut asked = Vec::new();
        if let Some(first) = sent.get("first").filter(|first| **first != Value::Null) {
            if to != "active" {
                return Err("only a work that starts again needs another one parked first".into());
            }
            asked.push(Self { id: id(first)?, from: "active".into(), since: since(first)?, change: Change::Park { reason: reason(first)? }, questions: None });
        }
        let from = text(&sent, "from").ok_or("name the state that the work has now")?;
        asked.push(Self { id: id(&sent)?, from, since: since(&sent)?, change, questions: ["done", "dropped"].contains(&to.as_str()).then_some(questions) });
        Ok(asked)
    }
}

pub(crate) fn change_from_page(body: &[u8]) -> Result<(), PageRefusal> {
    let asked = Asked::parse(body).map_err(|error| (400, says(&format!("Nothing is changed: {error}."))))?;
    let failure = |error| Refused::Cannot(error).for_page();
    let store = Store::open_existing().map_err(failure)?.ok_or_else(|| (409, says("This work is not there any more.")))?;
    let mut works = Vec::new();
    for Asked { id, from, since: seen, change, questions } in asked {
        let work = store.work(&id).map_err(failure)?;
        let now = work.state();
        if now != from || seen.is_some_and(|seen| seen != since(&work)) {
            return Err((409, says(&format!("{} changed in the meantime and is {now} now, so nothing is changed.", work.title)).with("reason", "moved")));
        }
        if let Some(questions) = questions {
            if questions != work_rules().map_err(failure)?.close_questions {
                return Err(Refused::Answers { given: 0, questions }.for_page());
            }
        }
        works.push((work, change));
    }
    let saved = make(&store, &works).map_err(Refused::for_page)?;
    if let Some(error) = saved.not_in_history {
        diag::write(&format!("senpai serve: {error}\n"));
    }
    Ok(())
}
