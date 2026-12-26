//! Questions that the person asks inside an open review, and the answers of the
//! agent. They live in memory and end with the review. Nothing here writes or
//! changes a decision, a result or the ledger.

use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::html::constant_time_eq;
use crate::json::{self, Object, Value};
use crate::pystr::PyStr;

pub(crate) const OP: &str = "answer-questions";
pub(crate) const MAX_TEXT: usize = 20_000;
const MAX_QUESTIONS: usize = 200;
/// A page that went away keeps its thread until the request ends.
const HOLD: Duration = Duration::from_secs(300);
const KEPT_ENDS: usize = 50;
const KEPT_BYTES: usize = 4 << 20;

pub(crate) type Refusal = (u16, String);

enum Stage {
    Waits,
    Given(Instant),
    Answered { text: PyStr, change: Option<PyStr> },
}

struct Question {
    number: i128,
    /// Chosen by the page, so a question that is sent twice is asked once.
    id: PyStr,
    follows: Option<i128>,
    about: Object,
    text: PyStr,
    asked: Instant,
    stage: Stage,
}

impl Question {
    fn is_open(&self) -> bool {
        !matches!(self.stage, Stage::Answered { .. })
    }
}

#[derive(Default)]
struct State {
    questions: Vec<Question>,
    taken_back: Vec<PyStr>,
    asked: i128,
    /// The `senpai answer` that waits now. One that is replaced can never get a question.
    listener: Option<u64>,
    listeners: u64,
    is_changed: bool,
    end: Option<PyStr>,
    revision: i128,
}

pub(crate) struct Talk {
    key: Option<String>,
    parts: Vec<(PyStr, PyStr)>,
    sections: Vec<PyStr>,
    state: Mutex<State>,
    changed: Condvar,
}

pub(crate) enum Heard {
    Question(Object),
    Ended,
    /// The command that waited is gone, or its question is delivered.
    Nothing,
}

/// What the pages of the last reviews showed at the end. A page that nobody
/// looked at then asks later, and an agent that was told "the person has your
/// answer" must be right. The oldest go first, and the newest always stays.
#[derive(Default)]
pub(crate) struct Ends(Mutex<Vec<End>>);

struct End {
    token: String,
    last: Object,
    bytes: usize,
}

impl Ends {
    pub(crate) fn add(&self, token: &str, talk: &Talk) {
        let last = talk.page_value(None);
        let bytes = json::dumps(&Value::Object(last.clone()), json::COMPACT).len();
        let mut ends = self.0.lock().expect("ends");
        ends.push(End { token: token.into(), last, bytes });
        while ends.len() > 1 && (ends.len() > KEPT_ENDS || ends.iter().map(|end| end.bytes).sum::<usize>() > KEPT_BYTES) {
            ends.remove(0);
        }
    }

    pub(crate) fn of(&self, token: &str) -> Option<Object> {
        let ends = self.0.lock().expect("ends");
        ends.iter().find(|end| constant_time_eq(&end.token, token)).map(|end| end.last.clone())
    }
}

fn text_of(value: &Value, key: &str) -> Option<PyStr> {
    value.get(key).and_then(Value::as_pystr).cloned()
}

fn refuse<T>(status: u16, text: &str) -> Result<T, Refusal> {
    Err((status, text.into()))
}

fn short(text: Option<PyStr>, empty: &str) -> Result<PyStr, Refusal> {
    let text = text.unwrap_or_default().strip();
    if text.is_empty() {
        return refuse(400, empty);
    }
    if text.display().chars().count() > MAX_TEXT {
        return Err((413, format!("This text is longer than {MAX_TEXT} letters.")));
    }
    Ok(text)
}

impl Talk {
    /// Without a `key` nobody can answer, so the page offers no question.
    pub(crate) fn new(key: Option<String>, payload: &Value) -> Self {
        let guide = |list: &str| {
            let guide = payload.get("guide").and_then(|guide| guide.get(list));
            guide.and_then(Value::as_array).into_iter().flatten().collect::<Vec<_>>()
        };
        Self {
            key: key.filter(|key| !key.is_empty()),
            parts: guide("parts").into_iter().filter_map(|part| Some((text_of(part, "id")?, text_of(part, "name")?))).collect(),
            sections: guide("sections").into_iter().filter_map(|section| text_of(section, "title")).collect(),
            state: Mutex::default(),
            changed: Condvar::new(),
        }
    }

    pub(crate) fn is_answered_by(&self, key: &str) -> bool {
        self.key.as_ref().is_some_and(|own| constant_time_eq(own, key))
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("questions")
    }

    fn change(&self, state: &mut State) {
        state.revision += 1;
        self.changed.notify_all();
    }

    pub(crate) fn wake(&self) {
        self.change(&mut self.lock());
    }

    pub(crate) fn end(&self, how: &PyStr) {
        let mut state = self.lock();
        if state.end.is_none() {
            state.end = Some(how.clone());
            self.change(&mut state);
        }
    }

    fn about(&self, target: &Value, line: impl Fn(&Value) -> Result<Value, String>) -> Result<Object, Refusal> {
        let scope = text_of(target, "scope").unwrap_or_default().display();
        let is_named = |wanted: &str| text_of(target, "name").is_some_and(|name| name == wanted);
        let found = match scope.as_str() {
            "review" => Some(Object::new()),
            "part" => self.parts.iter().find(|(id, _)| is_named(&id.display())).map(|(id, name)| Object::new().with("id", id).with("name", name)),
            "section" => self.sections.iter().find(|title| is_named(&title.display())).map(|title| Object::new().with("name", title)),
            "line" => return line(target).map_err(|error| (400, error)).map(|line| line.as_object().cloned().unwrap_or_default()),
            _ => None,
        };
        let mut about = Object::new().with("scope", scope);
        found.ok_or((400, "This review has no such place.".to_string()))?.iter().for_each(|(key, value)| about.insert(key.clone(), value.clone()));
        Ok(about)
    }

    /// `line` checks a target against the lines of the review.
    pub(crate) fn ask(&self, body: &[u8], line: impl Fn(&Value) -> Result<Value, String>) -> Result<Object, Refusal> {
        let sent = std::str::from_utf8(body).ok().and_then(|text| json::loads_str(text).ok());
        let Some(sent) = sent.filter(|sent| sent.as_object().is_some()) else { return refuse(400, "The question is not valid JSON.") };
        let id = text_of(&sent, "id").filter(|id| !id.is_empty() && id.display().len() <= 100);
        let Some(id) = id else { return refuse(400, "The question needs an id.") };
        let text = short(text_of(&sent, "text"), "Write a question first.")?;
        let follows = sent.get("follows").and_then(Value::as_int);
        let about = follows.is_none().then(|| self.about(sent.get("about").unwrap_or(&Value::Null), line)).transpose()?;

        let mut state = self.lock();
        if let Some(known) = state.questions.iter().find(|question| question.id == id) {
            return Ok(Object::new().with("number", Value::Int(known.number)));
        }
        if state.taken_back.contains(&id) {
            return refuse(409, "You took this question back. Ask it again to send it.");
        }
        if state.end.is_some() {
            return refuse(409, "This review is over, so the question was not sent.");
        }
        if state.listeners == 0 {
            return refuse(409, "This agent takes no questions.");
        }
        if state.questions.len() >= MAX_QUESTIONS {
            return refuse(409, "This review has too many questions. Write a comment instead.");
        }
        let first = state.questions.iter().find(|question| Some(question.number) == follows && question.follows.is_none());
        let Some(about) = about.or_else(|| first.map(|first| first.about.clone())) else {
            return refuse(409, "The question before this one is not there any more.");
        };
        state.asked += 1;
        let number = state.asked;
        state.questions.push(Question { number, id, follows, about, text, asked: Instant::now(), stage: Stage::Waits });
        self.change(&mut state);
        Ok(Object::new().with("number", Value::Int(number)))
    }

    pub(crate) fn take_back(&self, body: &[u8]) -> Result<Object, Refusal> {
        let sent = std::str::from_utf8(body).ok().and_then(|text| json::loads_str(text).ok());
        let Some(number) = sent.as_ref().and_then(|sent| sent.get("number")).and_then(Value::as_int) else {
            return refuse(400, "Name the question.");
        };
        let mut state = self.lock();
        if state.questions.iter().any(|question| question.number == number && !question.is_open()) {
            return refuse(409, "The agent answered this question already.");
        }
        let gone: Vec<Question> = state.questions.extract_if(.., |question| question.number == number).collect();
        state.taken_back.extend(gone.into_iter().map(|question| question.id));
        self.change(&mut state);
        Ok(Object::new())
    }

    pub(crate) fn page_value(&self, seen: Option<i128>) -> Object {
        let until = Instant::now() + HOLD;
        let mut state = self.lock();
        while self.key.is_some() && seen == Some(state.revision) && state.end.is_none() {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            state = self.changed.wait_timeout(state, left).expect("questions").0;
        }
        let seconds = |since: Instant| Value::Int(since.elapsed().as_secs().into());
        let shown = |question: &Question| {
            let base = Object::new()
                .with("number", Value::Int(question.number))
                .with("id", &question.id)
                .with("follows", question.follows.map(Value::Int))
                .with("about", question.about.clone())
                .with("text", &question.text)
                .with("age", seconds(question.asked));
            Value::Object(match &question.stage {
                Stage::Waits => base.with("state", "waits"),
                Stage::Given(at) => base.with("state", "given").with("given_age", seconds(*at)),
                Stage::Answered { text, change } => base.with("state", "answered").with("answer", text).with("change", change.clone()),
            })
        };
        Object::new()
            .with("can_answer", self.key.is_some())
            .with("takes", state.listeners > 0)
            .with("listens", state.listener.is_some() && state.end.is_none())
            .with("changed", state.is_changed)
            .with("ended", state.end.clone())
            .with("revision", Value::Int(state.revision))
            .with("questions", state.questions.iter().map(shown).collect::<Vec<_>>())
    }

    pub(crate) fn note_change(&self, is_changed: Option<&Value>) {
        let mut state = self.lock();
        if let Some(Value::Bool(now)) = is_changed {
            if *now != state.is_changed {
                state.is_changed = *now;
                self.change(&mut state);
            }
        }
    }

    /// Says whether the person sees the answer. False means that they took the
    /// question back, and None that the review is over.
    pub(crate) fn answer(&self, number: i128, text: Option<PyStr>, change: Option<PyStr>) -> Result<Option<bool>, String> {
        let text = short(text, "The answer needs text.").map_err(|(_, error)| error)?;
        let change = change.map(|change| short(Some(change), "The change needs text.")).transpose().map_err(|(_, error)| error)?;
        let mut state = self.lock();
        if state.end.is_some() {
            return Ok(None);
        }
        if number < 1 || number > state.asked {
            return Err(format!("this review has no question {number}"));
        }
        let Some(question) = state.questions.iter_mut().find(|question| question.number == number) else { return Ok(Some(false)) };
        if let Stage::Answered { text: said, change: proposed } = &question.stage {
            let is_repeat = *said == text && *proposed == change;
            return if is_repeat { Ok(Some(true)) } else { Err(format!("question {number} has another answer already, so the person does not see this one")) };
        }
        question.stage = Stage::Answered { text, change };
        self.change(&mut state);
        Ok(Some(true))
    }

    pub(crate) fn has_ended(&self) -> bool {
        self.lock().end.is_some()
    }

    /// The number of the new listener, or None while another one waits.
    pub(crate) fn listen(&self) -> Option<u64> {
        let mut state = self.lock();
        if state.listener.is_some() {
            return None;
        }
        state.listeners += 1;
        state.listener = Some(state.listeners);
        self.change(&mut state);
        state.listener
    }

    pub(crate) fn leave(&self, listener: u64) {
        let mut state = self.lock();
        if state.listener == Some(listener) {
            state.listener = None;
            self.change(&mut state);
        }
    }

    /// Waits for the oldest question without an answer. A question that was given
    /// to an earlier `senpai answer` comes again, because that agent can be gone.
    pub(crate) fn hear(&self, listener: u64) -> Heard {
        let mut state = self.lock();
        loop {
            if state.end.is_some() {
                return Heard::Ended;
            }
            if state.listener != Some(listener) {
                return Heard::Nothing;
            }
            if let Some(question) = state.questions.iter().find(|question| question.is_open()) {
                let is_before = |other: &&Question| question.follows.is_some_and(|first| other.number == first || other.follows == Some(first));
                let turn = |other: &Question| match &other.stage {
                    Stage::Answered { text, change } => {
                        Some(Value::Object(Object::new().with("question", &other.text).with("answer", text).with("change", change.clone())))
                    }
                    _ => None,
                };
                return Heard::Question(
                    Object::new()
                        .with("number", Value::Int(question.number))
                        .with("text", &question.text)
                        .with("about", question.about.clone())
                        .with("before", state.questions.iter().filter(is_before).filter_map(turn).collect::<Vec<_>>())
                        .with("given_before", matches!(question.stage, Stage::Given(_))),
                );
            }
            state = self.changed.wait(state).expect("questions");
        }
    }

    /// Only this makes a question count as given: a command that was killed
    /// before it printed the question leaves it for the next one.
    pub(crate) fn received(&self, listener: u64, number: i128) {
        let mut state = self.lock();
        if state.listener != Some(listener) {
            return;
        }
        state.listener = None;
        if let Some(question) = state.questions.iter_mut().find(|question| question.number == number && question.is_open()) {
            question.stage = Stage::Given(Instant::now());
        }
        self.change(&mut state);
    }

    pub(crate) fn wait_until_received(&self, listener: u64) {
        let mut state = self.lock();
        while state.listener == Some(listener) && state.end.is_none() {
            state = self.changed.wait(state).expect("questions");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_reviews_of_the_past_make_room() {
        let ends = Ends::default();
        let is_kept = |name: &str| ends.of(name).is_some();
        let long = "n".repeat(MAX_TEXT);
        for name in ["first", "second", "third"] {
            let talk = Talk::new(Some("key".into()), &Value::Null);
            talk.listen().unwrap();
            for number in 1..=90 {
                let sent = json::dumps(&Value::Object(Object::new().with("id", format!("q{number}")).with("text", long.as_str()).with("about", Object::new().with("scope", "review"))), json::COMPACT);
                talk.ask(sent.as_bytes(), |_| Err("no line".into())).unwrap();
            }
            talk.end(&"approve".into());
            ends.add(name, &talk);
            assert!(is_kept(name), "the newest one stays");
        }
        assert_eq!(["first", "second", "third"].map(is_kept), [false, true, true]);
        for _ in 0..KEPT_ENDS {
            ends.add("short", &Talk::new(None, &Value::Null));
        }
        assert!(!is_kept("third"));
    }

    #[test]
    fn nobody_answers_after_the_end() {
        let talk = Talk::new(Some("key".into()), &Value::Null);
        talk.listen().unwrap();
        talk.ask(br#"{"id":"a","text":"Why two?","about":{"scope":"review"}}"#, |_| Err("no line".into())).unwrap();
        talk.end(&"approve".into());
        assert_eq!(talk.answer(1, Some("One for each shop.".into()), None), Ok(None));
        assert_eq!(json::dumps(&Value::Object(talk.page_value(None)), json::COMPACT).matches("answered").count(), 0);
    }
}
