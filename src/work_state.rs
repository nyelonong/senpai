//! How the state of a work changes. The commands and the page follow the same rules here.

use std::fs::{self, OpenOptions};
use std::path::PathBuf;

use crate::json::{Object, Value};
use crate::os::{self, Staged};
use crate::question::Question;
use crate::work::{one_line, work_rules, NoRoom, Outcome, Store, Work, OPEN_STATUSES};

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
}

pub(crate) fn closed_text(id: &str) -> String {
    format!("the work {id} is closed; `senpai work resume {id}` makes it active again")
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
        let (old, new) = work.replace_keys(keys)?;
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
        let mut entry = entry(format!("Closed as {outcome}{}", with_reason(note)));
        if !answers.is_empty() {
            entry.insert("answers", Value::Array(answers));
        }
        Ok(Planned::new(work, &vec![("state", Some("closed")), ("outcome", Some(outcome)), ("note", note)], Some(entry))?)
    };
    match change {
        Change::Park { reason } => {
            Ok(Planned::new(work, &vec![("state", Some("parked")), ("note", Some(reason))], Some(entry(format!("Parked: {reason}"))))?)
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

fn with_reason(note: Option<&str>) -> String {
    note.map(|note| format!(": {note}")).unwrap_or_default()
}

/// All of `changes` or none, in this order. A work that an earlier one parks leaves its place to the next.
pub(crate) fn make(store: &Store, changes: &[(&Work, Change)]) -> Result<Saved, Refused> {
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

/// The state is saved. The history can still miss it, and then says why.
pub(crate) struct Saved {
    pub(crate) not_in_history: Option<String>,
}

/// Puts a log back to its old length when the change of its work was not saved.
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
