use std::os::unix::process::CommandExt;
use std::process::{Child, Command};
use std::time::Duration;

use crate::support::*;
use crate::work::Desk;

pub const TESTS: &[(&str, fn())] = &[
    ("a_question_has_a_deadline_and_choices", a_question_has_a_deadline_and_choices),
    ("a_wrong_deadline_or_choice_is_refused", a_wrong_deadline_or_choice_is_refused),
    ("a_new_question_drops_the_old_choices", a_new_question_drops_the_old_choices),
    ("a_change_by_an_older_senpai_makes_a_new_question", a_change_by_an_older_senpai_makes_a_new_question),
    ("a_waiting_agent_gets_the_answer_and_starts_the_task", a_waiting_agent_gets_the_answer_and_starts_the_task),
    ("an_answer_from_before_the_wait_is_printed_at_once", an_answer_from_before_the_wait_is_printed_at_once),
    ("a_task_without_choices_takes_an_answer_in_words", a_task_without_choices_takes_an_answer_in_words),
    ("an_answer_to_an_old_question_is_refused", an_answer_to_an_old_question_is_refused),
    ("only_one_of_many_answers_at_once_is_saved", only_one_of_many_answers_at_once_is_saved),
    ("an_answer_can_change_until_it_is_read", an_answer_can_change_until_it_is_read),
    ("an_answer_that_nobody_read_stops_a_change_of_the_task", an_answer_that_nobody_read_stops_a_change_of_the_task),
    ("an_answer_survives_a_wait_that_was_killed", an_answer_survives_a_wait_that_was_killed),
    ("a_wait_ends_when_nobody_can_answer_any_more", a_wait_ends_when_nobody_can_answer_any_more),
    ("a_wait_never_gets_the_answer_to_another_question", a_wait_never_gets_the_answer_to_another_question),
    ("the_page_gets_choices_and_question_from_one_look", the_page_gets_choices_and_question_from_one_look),
    ("one_answer_goes_to_one_waiting_agent", one_answer_goes_to_one_waiting_agent),
    ("a_wait_without_its_agent_leaves_the_answer", a_wait_without_its_agent_leaves_the_answer),
    ("an_answer_waits_for_the_next_session", an_answer_waits_for_the_next_session),
    ("an_answer_is_saved_when_the_history_fails", an_answer_is_saved_when_the_history_fails),
];

const AGENT_ENV: [&str; 3] = ["CLAUDE_CODE_SESSION_ID", "PI_SESSION_ID", "ANTIGRAVITY_CONVERSATION_ID"];
const REFUNDS: [&str; 10] =
    ["--status", "waiting", "--waits", "me", "--note", "The bank closes on Monday", "--choice", "Back to the card", "--choice", "Shop credit"];

struct Page {
    desk: Desk,
    base: String,
}

impl Page {
    fn new() -> Self {
        let desk = Desk::new();
        let opened = desk.ok(&["open"]);
        let base = opened["url"].as_str().unwrap().strip_suffix("work/").unwrap().to_string();
        Self { desk, base }
    }

    fn with_refunds() -> Self {
        let page = Self::new();
        page.desk.ok(&[&["task", "add", "Refunds"], &REFUNDS[..]].concat());
        page
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = self.desk.command(args);
        AGENT_ENV.iter().for_each(|name| {
            command.env_remove(name);
        });
        command
    }

    fn task(&self) -> Value {
        let response = get(&format!("{}api/works/build-with-ai/1", self.base));
        assert_eq!(response.status, 200, "{}", response.text());
        response.json()
    }

    fn listed(&self) -> Value {
        self.desk.ok(&["task", "list", "--json"])["tasks"][0].clone()
    }

    fn body(&self, option: Value, text: &str) -> Value {
        json!({"work": "build-with-ai", "task": 1, "question": self.task()["question"], "option": option, "text": text})
    }

    fn post(&self, body: &Value) -> Response {
        post(&format!("{}api/task-answer", self.base), body)
    }

    fn answer(&self, option: Value, text: &str) {
        let answer = self.post(&self.body(option, text));
        assert_eq!(answer.status, 204, "{}", answer.text());
    }

    fn wait(&self) -> Child {
        self.wait_as(None)
    }

    fn wait_as(&self, agent: Option<&str>) -> Child {
        let waits = self.waits();
        let mut command = self.command(&["task", "wait", "1"]);
        if let Some(agent) = agent {
            command.env(agent, "s1");
        }
        let child = spawn(&mut command);
        wait_for(10.0, "the wait", || (self.waits() > waits).then_some(()));
        child
    }

    fn waits(&self) -> usize {
        std::fs::read_dir(self.desk.home().join("waits")).map_or(0, |entries| entries.count())
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        let _ = run(&mut self.desk.command(&["serve", "--stop"]));
    }
}

fn refused(done: &Run, reason: &str) {
    assert!(done.code == EXIT_ERROR && done.stdout.is_empty() && done.stderr.contains(reason), "{reason}: {done:?}");
}

fn a_question_has_a_deadline_and_choices() {
    let page = Page::new();
    let mut add = page.command(&[&["task", "add", "Refunds"], &REFUNDS[..], &["--why", "No new screen", "--due", "2026-12-28 05:00"]].concat());
    let done = run(add.env("TZ", "Asia/Jakarta"));
    assert_eq!(done.code, EXIT_OK, "{done:?}");
    let task = page.listed();
    assert_eq!((&task["due"], &task["why"]), (&json!("2026-12-27T22:00:00Z"), &json!("No new screen")));
    assert_eq!((&task["choices"], &task["answer"]), (&json!(["Back to the card", "Shop credit"]), &Value::Null));
    let text = run(page.command(&["task", "list"]).env("TZ", "Asia/Jakarta"));
    assert!(text.stdout.contains("\n      due: 2026-12-28 05:00\n"), "{text:?}");

    let known = ["name:", "status:", "waits:", "note:", "next:", "updated:"];
    let file = read(&page.desk.file("tasks/1.yaml"));
    assert!(file.lines().all(|line| known.iter().any(|key| line.starts_with(key))), "an older senpai refuses other keys: {file}");

    page.desk.ok(&["task", "add", "Plain"]);
    assert_eq!(std::fs::read_dir(page.desk.file("tasks")).unwrap().count(), 3, "a task without a question has one file");
}

fn a_wrong_deadline_or_choice_is_refused() {
    let page = Page::with_refunds();
    let set = |args: &[&str]| run(&mut page.command(&[&["task", "set", "1"], args].concat()));
    for due in ["tomorrow", "2026-12-28", "2026-02-30 10:00", "2026-12-28 25:00", "2026-12-28 05", "28-12-2026 05:00", ""] {
        refused(&set(&["--due", due]), "2026-12-28 17:00");
    }
    refused(&set(&["--choice", "Card", "--choice", "Card"]), "given twice");
    refused(&set(&["--choice", " "]), "empty");
    refused(&set(&["--choice", "Card", "--why", "It is fast"]), "two or more");
    refused(&set(&["--status", "doing", "--choice", "Card"]), "--waits me");
    refused(&set(&["--waits", "Alex", "--choice", "Card"]), "--waits me");
    refused(&set(&["--status", "done", "--due", "2026-12-28 05:00"]), "--due");
    assert_eq!(page.listed()["choices"], json!(["Back to the card", "Shop credit"]));
}

fn a_new_question_drops_the_old_choices() {
    let page = Page::with_refunds();
    let set = |args: &[&str]| {
        page.desk.ok(&[&["task", "set", "1"], args].concat());
        page.listed()
    };
    let task = set(&["--why", "No new screen", "--due", "2026-12-28 05:00"]);
    assert_eq!((&task["why"], task["choices"].as_array().unwrap().len()), (&json!("No new screen"), 2));
    assert_eq!(set(&["--note", "The bank closes today"])["why"], json!("No new screen"));
    let task = set(&["--choice", "I called the bank"]);
    assert_eq!((&task["choices"], &task["why"]), (&json!(["I called the bank"]), &Value::Null), "the reason was for another choice");
    let task = set(&["--status", "waiting", "--waits", "me", "--note", "Which bank?"]);
    assert_eq!((&task["choices"], task["due"].is_null()), (&json!([]), false));
    assert_eq!(set(&["--due", "none"])["due"], Value::Null);
    set(&["--due", "2026-12-28 05:00"]);
    assert!(!set(&["--status", "doing"])["due"].is_null());
    assert_eq!(set(&["--status", "done"])["due"], Value::Null);
}

fn a_change_by_an_older_senpai_makes_a_new_question() {
    let page = Page::with_refunds();
    page.desk.ok(&["task", "set", "1", "--due", "2026-12-28 05:00"]);
    page.answer(json!("Shop credit"), "");
    write(&page.desk.file("tasks/1.yaml"), "name: \"Refunds\"\nstatus: waiting\nwaits: \"me\"\nnote: \"Which bank?\"\n");
    let task = page.task();
    assert_eq!((&task["choices"], &task["answer"], &task["group"]), (&json!([]), &Value::Null, &json!("you")));
    assert!(!task["due"].is_null());
    page.answer(Value::Null, "The one on the corner");
    assert_eq!(page.task()["answer"]["text"], json!("The one on the corner"));
}

fn a_waiting_agent_gets_the_answer_and_starts_the_task() {
    let page = Page::with_refunds();
    let waiting = page.wait_as(Some("CLAUDE_CODE_SESSION_ID"));
    page.answer(json!("Shop credit"), " Tell the buyer.\nToday. ");
    let done = finish(waiting, 10);
    assert_eq!(done.code, EXIT_OK, "{done:?}");
    let question = json!({"name": "Refunds", "note": "The bank closes on Monday", "choices": ["Back to the card", "Shop credit"]});
    let answer = json!({"version": "1", "work": "build-with-ai", "task": 1, "option": "Shop credit", "text": "Tell the buyer.\nToday.", "question": question});
    assert_eq!(done.json(), answer);
    let task = page.listed();
    assert_eq!((&task["status"], &task["waits"], &task["note"]), (&json!("doing"), &Value::Null, &Value::Null));
    assert_eq!((&task["answer"]["option"], &task["answer"]["read"]["by"]), (&json!("Shop credit"), &json!("Claude")));
    assert_eq!(task["answer"]["question"], question);

    let again = run(&mut page.command(&["task", "wait", "1"]));
    assert_eq!((again.code, again.json()), (EXIT_OK, answer), "the output of the first one can get lost");
    assert!(again.stderr.contains("Claude read this answer before"), "{again:?}");
    assert_eq!(page.listed()["answer"], task["answer"], "a second look changes nothing");
}

fn an_answer_from_before_the_wait_is_printed_at_once() {
    let page = Page::with_refunds();
    page.answer(json!("Back to the card"), "");
    let listed = page.listed();
    assert!(listed["answer"]["read"].is_null() && listed["answer"].get("option").is_none(), "only a wait hands it over: {listed}");
    assert!(run(&mut page.command(&["task", "list"])).stdout.contains("senpai task wait 1"));
    let done = run(&mut page.command(&["task", "wait", "1"]));
    assert_eq!((done.code, &done.json()["option"]), (EXIT_OK, &json!("Back to the card")), "{done:?}");
    assert_eq!(page.task()["answer"]["read"]["by"], json!("An agent"));
    assert_eq!(git(&page.desk.root(), &["status", "--porcelain"]), "", "each change is in the history");
}

fn a_task_without_choices_takes_an_answer_in_words() {
    let page = Page::new();
    page.desk.ok(&["task", "add", "Name the field", "--status", "waiting", "--waits", "me"]);
    for (option, text) in [(json!("Card"), ""), (Value::Null, ""), (Value::Null, " \n "), (json!(5), "x")] {
        assert_eq!(page.post(&page.body(option.clone(), text)).status, 400, "{option} {text:?}");
    }
    for bad in [json!({}), json!([]), json!({"work": "../x", "task": 1, "question": "", "text": "x"}), json!({"work": "build-with-ai", "task": "1", "question": "", "text": "x"})] {
        assert_eq!(page.post(&bad).status, 400, "{bad}");
    }
    assert_eq!(page.task()["answer"], Value::Null);
    page.answer(Value::Null, "Discount \"code\" é 先輩\\");
    let done = run(&mut page.command(&["task", "wait", "1"]));
    assert_eq!((&done.json()["option"], &done.json()["text"]), (&Value::Null, &json!("Discount \"code\" é 先輩\\")));
}

fn an_answer_to_an_old_question_is_refused() {
    let page = Page::with_refunds();
    let mut old = page.body(json!("Shop credit"), "");
    for change in [&["--note", "The bank closes today"][..], &["--choice", "Shop credit", "--choice", "Cash"], &["--name", "Pay back"]] {
        page.desk.ok(&[&["task", "set", "1"], change].concat());
        let answer = page.post(&old);
        assert!(answer.status == 409 && answer.text().contains("changed"), "{change:?}: {} {}", answer.status, answer.text());
        old = page.body(json!("Shop credit"), "");
    }
    for change in [&["--next", "Call the bank"][..], &["--due", "2026-12-28 05:00"]] {
        page.desk.ok(&[&["task", "set", "1"], change].concat());
        assert_eq!(page.body(json!("Shop credit"), ""), old, "{change:?} asks nothing new");
    }
    page.desk.ok(&["task", "set", "1", "--status", "doing"]);
    let answer = page.post(&old);
    assert!(answer.status == 409 && answer.text().contains("does not wait for you"), "{}", answer.text());
    page.desk.ok(&[&["task", "set", "1"], &REFUNDS[..]].concat());
    let open = page.body(json!("Shop credit"), "");
    page.desk.ok(&["work", "close", "build-with-ai", "--outcome", "dropped", "--note", "Too large"]);
    assert_eq!(page.post(&open).status, 409, "the work is closed");
    assert_eq!(page.task()["question"], Value::Null);
    assert_eq!(page.task()["answer"], Value::Null);
}

fn only_one_of_many_answers_at_once_is_saved() {
    let page = Page::with_refunds();
    let question = page.task()["question"].clone();
    let url = format!("{}api/task-answer", page.base);
    let senders: Vec<_> = (0..8)
        .map(|n| {
            let (url, question) = (url.clone(), question.clone());
            let text = format!("answer {n}");
            std::thread::spawn(move || {
                let body = json!({"work": "build-with-ai", "task": 1, "question": question, "option": null, "text": text});
                (text, post(&url, &body).status)
            })
        })
        .collect();
    let sent: Vec<_> = senders.into_iter().map(|sender| sender.join().unwrap()).collect();
    let saved: Vec<_> = sent.iter().filter(|(_, status)| *status == 204).collect();
    assert_eq!(saved.len(), 1, "{sent:?}");
    assert!(sent.iter().all(|(_, status)| [204, 409].contains(status)), "{sent:?}");
    assert_eq!(page.task()["answer"]["text"], json!(saved[0].0));
}

fn an_answer_can_change_until_it_is_read() {
    let page = Page::with_refunds();
    let first = page.body(json!("Shop credit"), "");
    assert_eq!(page.post(&first).status, 204);
    let saved = page.task();
    assert_eq!((&saved["group"], &saved["answer"]["option"]), (&json!("answered"), &json!("Shop credit")));
    assert_eq!(page.post(&first).status, 204, "the reply of the first one got lost");
    assert_eq!(page.task()["answer"], saved["answer"]);
    let mut other = first.clone();
    other["option"] = json!("Back to the card");
    let answer = page.post(&other);
    assert!(answer.status == 409 && answer.text().contains("another answer"), "a page that did not see the first: {}", answer.text());
    page.answer(json!("Back to the card"), "");
    let change = page.body(json!("Shop credit"), "");
    let done = run(&mut page.command(&["task", "wait", "1"]));
    assert_eq!(done.json()["option"], json!("Back to the card"));
    let late = page.post(&change);
    assert!(late.status == 409 && late.text().contains("read your answer"), "{}", late.text());
    assert_eq!((&page.task()["group"], &page.task()["question"]), (&json!("doing"), &Value::Null));

    page.desk.ok(&[&["task", "set", "1"], &REFUNDS[..]].concat());
    assert_eq!((&page.task()["group"], &page.task()["answer"]), (&json!("you"), &Value::Null), "a new question has no answer");
    assert_eq!(page.post(&first).status, 409, "the same words again are a new question");
}

fn an_answer_that_nobody_read_stops_a_change_of_the_task() {
    let page = Page::with_refunds();
    page.answer(json!("Shop credit"), "");
    for change in [&["--status", "done"][..], &["--note", "Which bank?"], &["--name", "Pay back"], &["--waits", "Alex"], &["--choice", "Cash"]] {
        refused(&run(&mut page.command(&[&["task", "set", "1"], change].concat())), "senpai task wait 1");
    }
    refused(&run(&mut page.command(&["work", "close", "build-with-ai", "--outcome", "dropped", "--note", "Too large"])), "senpai task wait 1");
    page.desk.ok(&["task", "set", "1", "--next", "Call the bank", "--due", "2026-12-28 05:00"]);
    assert_eq!(page.task()["answer"]["option"], json!("Shop credit"));
    assert_eq!(run(&mut page.command(&["task", "wait", "1"])).code, EXIT_OK);
    page.desk.ok(&["task", "set", "1", "--status", "done"]);
}

fn an_answer_survives_a_wait_that_was_killed() {
    for status in ["doing", "later"] {
        let page = Page::with_refunds();
        page.answer(json!("Shop credit"), "Tell the buyer");
        write(&page.desk.file("tasks/1.yaml"), &format!("name: \"Refunds\"\nstatus: {status}\n"));
        refused(&run(&mut page.command(&[&["task", "set", "1"], &REFUNDS[..]].concat())), "senpai task wait 1");
        assert!(run(&mut page.command(&["task", "list"])).stdout.contains("senpai task wait 1"));
        let done = run(&mut page.command(&["task", "wait", "1"]));
        assert_eq!((done.code, &done.json()["text"]), (EXIT_OK, &json!("Tell the buyer")), "{done:?}");
        page.desk.ok(&[&["task", "set", "1"], &REFUNDS[..]].concat());
    }
}

fn a_wait_ends_when_nobody_can_answer_any_more() {
    let page = Page::with_refunds();
    refused(&run(&mut page.command(&["task", "wait", "2"])), "no task 2");
    page.desk.ok(&["task", "add", "Paint", "--status", "doing"]);
    refused(&run(&mut page.command(&["task", "wait", "2"])), "--waits me");
    let late = run(page.command(&["task", "wait", "1"]).env(TIMEOUT_ENV, "1"));
    refused(&late, "within 1 second");

    let waiting = page.wait();
    page.desk.ok(&["task", "set", "1", "--next", "Call the bank"]);
    page.desk.ok(&["task", "set", "1", "--status", "later"]);
    refused(&finish(waiting, 10), "--waits me");
    page.desk.ok(&[&["task", "set", "1"], &REFUNDS[..]].concat());
    let waiting = page.wait();
    page.desk.ok(&["work", "close", "build-with-ai", "--outcome", "dropped", "--note", "Too large"]);
    refused(&finish(waiting, 10), "is closed");
    refused(&run(&mut page.command(&["task", "wait", "1"])), "is closed");
}

fn a_wait_never_gets_the_answer_to_another_question() {
    let page = Page::with_refunds();
    let logo = ["task", "set", "1", "--note", "Keep the new logo?", "--choice", "Yes", "--choice", "No"];
    let first = page.wait();
    page.desk.ok(&["task", "set", "1", "--next", "Call the bank", "--due", "2026-12-28 05:00"]);
    page.desk.ok(&logo);
    refused(&finish(first, 10), "the question of task 1 changed");

    let same_words = page.wait();
    page.desk.ok(&logo);
    refused(&finish(same_words, 10), "the question of task 1 changed");

    let stopped = page.wait();
    let pid = stopped.id().to_string();
    assert!(Command::new("kill").args(["-STOP", &pid]).status().unwrap().success());
    page.desk.ok(&["task", "set", "1", "--note", "Paint it red?", "--choice", "Yes", "--choice", "No"]);
    page.answer(json!("Yes"), "");
    assert!(Command::new("kill").args(["-CONT", &pid]).status().unwrap().success());
    refused(&finish(stopped, 10), "the question of task 1 changed");
    let done = run(&mut page.command(&["task", "wait", "1"]));
    assert_eq!((done.code, &done.json()["question"]["note"]), (EXIT_OK, &json!("Paint it red?")), "{done:?}");
}

fn the_page_gets_choices_and_question_from_one_look() {
    let page = Page::with_refunds();
    let shown = page.task();
    let file = page.desk.file("tasks/1.question.json");
    let (old, new) = (page.desk.tmp.path().join("old"), page.desk.tmp.path().join("new"));
    std::fs::rename(&file, &old).unwrap();
    page.desk.ok(&["task", "set", "1", "--choice", "Cash", "--choice", "Shop credit"]);
    std::fs::rename(&file, &new).unwrap();
    assert!(Command::new("mkfifo").arg(&file).status().unwrap().success());
    let mut change = Command::new("/bin/sh")
        .args(["-c", "cat \"$1\" >\"$3\"; cat \"$2\" >\"$3\"", "change"])
        .args([&old, &new, &file])
        .process_group(0)
        .spawn()
        .unwrap();
    let raced = page.task();
    // SAFETY: the group holds only this shell and its `cat`, which outlives the shell alone.
    unsafe { libc::kill(-(change.id() as i32), libc::SIGKILL) };
    let _ = change.wait();
    assert_eq!((&raced["choices"], &raced["question"]), (&shown["choices"], &shown["question"]));
}

fn one_answer_goes_to_one_waiting_agent() {
    let page = Page::with_refunds();
    let waiting = [page.wait_as(Some("PI_SESSION_ID")), page.wait_as(Some("PI_SESSION_ID"))];
    page.answer(json!("Shop credit"), "");
    let done = waiting.map(|child| finish(child, 10));
    let (got, missed): (Vec<_>, Vec<_>) = done.iter().partition(|done| done.code == EXIT_OK);
    assert_eq!((got.len(), missed.len()), (1, 1), "{done:?}");
    refused(missed[0], "Pi read the answer");
}

fn a_wait_without_its_agent_leaves_the_answer() {
    let page = Page::with_refunds();
    let mut agent = page.command(&[]);
    let program = agent.get_program().to_owned();
    let environment: Vec<_> = agent.get_envs().map(|(name, value)| (name.to_owned(), value.map(ToOwned::to_owned))).collect();
    agent = Command::new("/bin/sh");
    agent.arg("-c").arg("\"$0\" task wait 1 >/dev/null 2>&1 & read line").arg(program).current_dir(page.desk.tmp.path());
    for (name, value) in environment {
        match value {
            Some(value) => agent.env(name, value),
            None => agent.env_remove(name),
        };
    }
    agent.env(TIMEOUT_ENV, "0").stdin(std::process::Stdio::piped());
    let mut agent = agent.spawn().unwrap();
    wait_for(10.0, "the wait", || (page.waits() == 1).then_some(()));
    drop(agent.stdin.take());
    agent.wait().unwrap();
    wait_for(10.0, "the end of the wait, before anything else happens", || (page.waits() == 0).then_some(()));
    page.answer(json!("Shop credit"), "");
    assert_eq!((&page.task()["group"], &page.task()["answer"]["read"]), (&json!("answered"), &Value::Null));
    assert_eq!(run(&mut page.command(&["task", "wait", "1"])).code, EXIT_OK);
}

fn an_answer_waits_for_the_next_session() {
    let page = Page::with_refunds();
    let start = || {
        let mut hook = page.command(&["session", "hook", "claude"]);
        hook.env("SENPAI_TASK", "1");
        let done = run_with(&mut hook, Some(br#"{"session_id":"s1","hook_event_name":"SessionStart","source":"startup"}"#), 30);
        assert_eq!(done.code, EXIT_OK, "{done:?}");
        done.stdout
    };
    let line = || run(&mut page.command(&["session", "show"])).stdout;
    assert!(!start().contains("task wait") && line().contains("open: 1"), "{}", line());
    page.answer(json!("Shop credit"), "");
    assert!(start().contains("`senpai task wait 1 --work build-with-ai`"), "{}", start());
    assert!(line().contains("open: 0"), "an answered task does not wait for the user: {}", line());

    assert_eq!(run(&mut page.command(&["task", "wait", "1"])).code, EXIT_OK);
    let told = start();
    assert!(told.contains("An agent read the user's answer") && told.contains("`senpai task wait 1 --work build-with-ai`"), "the reader can be gone: {told}");
    std::thread::sleep(Duration::from_millis(1100));
    page.desk.ok(&["task", "set", "1", "--next", "Send the money"]);
    assert!(!start().contains("task wait"), "somebody continued with it: {}", start());
}

fn an_answer_is_saved_when_the_history_fails() {
    let page = Page::with_refunds();
    let head = page.desk.root().join(".git/HEAD");
    let good = read(&head);
    write(&head, "damaged\n");
    page.answer(json!("Shop credit"), "");
    let done = run(&mut page.command(&["task", "wait", "1"]));
    assert_eq!((done.code, &done.json()["option"]), (EXIT_OK, &json!("Shop credit")), "{done:?}");
    assert!(done.stderr.contains("history"), "{done:?}");
    write(&head, &good);
    std::thread::sleep(Duration::from_millis(10));
    page.desk.ok(&["task", "add", "Next"]);
    assert_eq!(git(&page.desk.root(), &["status", "--porcelain"]), "");
}
