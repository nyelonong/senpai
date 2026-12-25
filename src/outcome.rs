//! What the client did with a decision, so a page never says "Approved." or
//! "Changes requested." too early. The client tells the service only after it
//! has recorded or refused the decision. Nothing here decides anything.

use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::error::{Error, Result};
use crate::json::{Object, Value};
use crate::pystr::PyStr;
use crate::result::ReviewResult;
use crate::{commands, html, inbox, ledger, reviewer};

pub(crate) const ENDED_OP: &str = "review-ended";
pub(crate) const ASK_OP: &str = "outcome";
const ANSWER_WAIT: Duration = Duration::from_secs(30);
const KEPT: Duration = Duration::from_secs(600);

struct Waiting {
    token: String,
    review_id: Value,
    /// A caller can give two reviews the same id, but two running clients never share a pid.
    client: Value,
    decided_at: Option<Instant>,
    decision: String,
    answer: Option<Object>,
}

fn state(name: &str) -> Object {
    Object::new().with("state", name)
}

#[derive(Default)]
pub(crate) struct Outcomes {
    waiting: Mutex<Vec<Waiting>>,
    told: Condvar,
}

impl Outcomes {
    fn lock(&self) -> MutexGuard<'_, Vec<Waiting>> {
        self.waiting.lock().expect("outcomes")
    }

    /// `message` is the submission. One without `client` comes from a program
    /// that never tells how its review ended.
    pub(crate) fn add(&self, token: &str, message: &Object) {
        let field = |key: &str| message.get(key).cloned().unwrap_or(Value::Null);
        let client = field("client");
        let answer = (client == Value::Null).then(|| state("unknown"));
        self.lock().push(Waiting { token: token.into(), review_id: field("review_id"), client, decided_at: None, decision: String::new(), answer });
    }

    pub(crate) fn decided(&self, token: &str, decision: &str) {
        let mut waiting = self.lock();
        waiting.retain(|own| own.decided_at.is_none_or(|at| at.elapsed() < KEPT) && (decision != "cancelled" || own.token != token));
        if let Some(own) = waiting.iter_mut().find(|own| own.token == token) {
            own.decided_at = Some(Instant::now());
            own.decision = decision.into();
        }
    }

    pub(crate) fn end(&self, message: &Object) {
        let is_same = |own: &Waiting| Some(&own.client) == message.get("client") && Some(&own.review_id) == message.get("review_id");
        // A client that runs its reviewer twice takes the result of the last run.
        if let Some(own) = self.lock().iter_mut().rev().find(|own| own.decided_at.is_some() && own.answer.is_none() && is_same(own)) {
            own.answer = Some(match message.get("state") {
                Some(name) if name.is_str("recorded") && message.get("decision").is_some_and(|decision| decision.is_str(&own.decision)) => state("recorded"),
                Some(name) if name.is_str("recorded") => state("unknown"),
                _ => state("refused").with("reason", message.get("reason").cloned()),
            });
            self.told.notify_all();
        }
    }

    pub(crate) fn now(&self, token: &str) -> Object {
        find(&self.lock(), token, Instant::now()).unwrap_or_else(|_| state("waiting"))
    }

    pub(crate) fn wait(&self, token: &str) -> Object {
        let asked_at = Instant::now();
        let mut waiting = self.lock();
        loop {
            match find(&waiting, token, asked_at) {
                Ok(answer) => return answer,
                Err(left) => waiting = self.told.wait_timeout(waiting, left).expect("outcomes").0,
            }
        }
    }
}

fn find(waiting: &[Waiting], token: &str, asked_at: Instant) -> std::result::Result<Object, Duration> {
    let Some(own) = waiting.iter().find(|own| html::constant_time_eq(&own.token, token)) else { return Ok(state("unknown")) };
    if let Some(answer) = &own.answer {
        return Ok(answer.clone());
    }
    match ANSWER_WAIT.saturating_sub(own.decided_at.unwrap_or(asked_at).elapsed()) {
        Duration::ZERO => Ok(state("unknown")),
        left => Err(left),
    }
}

/// Only fixed sentences: a message can hold what a reviewer or Git printed,
/// with the address and the key of a page in it.
fn reason(error: &Error) -> &'static str {
    match error {
        Error::Interrupted => "The command was interrupted.",
        Error::Launcher(message) => match message.as_str() {
            reviewer::INTERRUPTION => "The command was interrupted.",
            commands::REVIEW_TIMED_OUT | commands::DOCUMENT_TIMED_OUT => "The time limit of the review ended before the command could finish.",
            _ => "The reviewer program failed. The details are in the terminal of your agent.",
        },
        Error::Result(message) if message == commands::CODE_CHANGED => "The code changed while the review was open.",
        Error::Result(message) if message == commands::DOCUMENT_CHANGED => "The document changed while the review was open.",
        Error::Other(message) if message.starts_with(ledger::CANNOT_APPEND) => {
            "The approval ledger could not be written. The details are in the terminal of your agent."
        }
        _ => "The command failed. The details are in the terminal of your agent.",
    }
}

/// Never waits for the service: the result of the command does not depend on it.
pub(crate) fn tell(review_id: &PyStr, outcome: &Result<ReviewResult>) {
    let message = match outcome {
        Ok(result) => state("recorded").with("decision", result.decision.as_str()),
        Err(error) => state("refused").with("reason", reason(error)),
    };
    inbox::notify_service(ENDED_OP, message.with("review_id", review_id).with("client", std::process::id()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_belongs_to_the_newest_decision_of_a_client() {
        let outcomes = Outcomes::default();
        let review = Object::new().with("client", 7).with("review_id", "r1");
        for token in ["first", "second"] {
            outcomes.add(token, &review);
            outcomes.decided(token, "approve");
        }
        outcomes.end(&review.with("state", "recorded").with("decision", "approve"));
        let answers = ["first", "second"].map(|token| outcomes.now(token));
        assert_eq!(answers, [state("waiting"), state("recorded")]);
    }

    #[test]
    fn a_record_of_the_other_decision_confirms_nothing() {
        for (decision, recorded) in [("approve", "request-changes"), ("request-changes", "approve"), ("request-changes", "cancelled")] {
            let outcomes = Outcomes::default();
            let review = Object::new().with("client", 7).with("review_id", "r1");
            outcomes.add("one", &review);
            outcomes.decided("one", decision);
            outcomes.end(&review.with("state", "recorded").with("decision", recorded));
            assert_eq!(outcomes.now("one"), state("unknown"), "{decision}");
        }
    }
}
