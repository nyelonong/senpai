//! Questions inside an open review: `senpai answer` and the addresses of the page.

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::Duration;

use crate::fakes;
use crate::support::*;

pub const TESTS: &[(&str, fn())] = &[
    ("a_question_reaches_the_agent_and_the_answer_reaches_the_page", a_question_reaches_the_agent_and_the_answer_reaches_the_page),
    ("questions_change_nothing_of_the_review", questions_change_nothing_of_the_review),
    ("a_question_is_never_a_decision", a_question_is_never_a_decision),
    ("a_review_without_a_waiting_agent_takes_no_question", a_review_without_a_waiting_agent_takes_no_question),
    ("a_command_that_is_killed_leaves_the_question", a_command_that_is_killed_leaves_the_question),
    ("a_command_ends_with_its_agent_and_leaves_the_question", a_command_ends_with_its_agent_and_leaves_the_question),
    ("a_question_without_an_answer_comes_again", a_question_without_an_answer_comes_again),
    ("an_answer_goes_only_to_its_own_question", an_answer_goes_only_to_its_own_question),
    ("only_one_command_waits_for_questions", only_one_command_waits_for_questions),
    ("questions_come_one_after_the_other", questions_come_one_after_the_other),
    ("a_question_that_is_sent_twice_is_asked_once", a_question_that_is_sent_twice_is_asked_once),
    ("a_question_that_was_taken_back_gets_no_answer", a_question_that_was_taken_back_gets_no_answer),
    ("a_question_needs_a_place_in_the_review", a_question_needs_a_place_in_the_review),
    ("an_agent_that_changed_the_code_is_seen", an_agent_that_changed_the_code_is_seen),
    ("a_command_can_start_before_its_review", a_command_can_start_before_its_review),
    ("a_command_waits_for_the_whole_address", a_command_waits_for_the_whole_address),
    ("only_the_key_of_the_review_lets_a_program_answer", only_the_key_of_the_review_lets_a_program_answer),
    ("the_end_of_the_review_ends_the_wait", the_end_of_the_review_ends_the_wait),
    ("a_page_that_looks_after_the_end_sees_every_answer", a_page_that_looks_after_the_end_sees_every_answer),
    ("the_page_can_learn_why_a_review_ended", the_page_can_learn_why_a_review_ended),
    ("an_answer_of_another_build_reaches_the_open_review", an_answer_of_another_build_reaches_the_open_review),
    ("a_stopped_service_ends_the_wait_with_an_error", a_stopped_service_ends_the_wait_with_an_error),
    ("a_document_review_takes_questions", a_document_review_takes_questions),
    ("a_box_and_a_part_of_a_guide_take_questions", a_box_and_a_part_of_a_guide_take_questions),
    ("a_box_of_a_story_takes_questions", a_box_of_a_story_takes_questions),
    ("waiting_for_a_question_leaves_the_processor_alone", waiting_for_a_question_leaves_the_processor_alone),
    ("an_open_page_hears_that_another_one_continues", an_open_page_hears_that_another_one_continues),
    ("wrong_arguments_are_refused", wrong_arguments_are_refused),
];

const ONCE: Duration = Duration::from_millis(300);

struct Talk {
    temp: TempDir,
    repo: PathBuf,
}

struct Open<'a> {
    talk: &'a Talk,
    review: Option<Child>,
    url: String,
}

impl Talk {
    fn new() -> Self {
        let temp = TempDir::new();
        let repo = make_repo(temp.path(), "shop");
        write(&repo.join("a.py"), "print('one')\nprint('two')\n");
        Self { temp, repo }
    }

    fn folder(&self) -> PathBuf {
        self.temp.path().join("recovery")
    }

    fn home(&self) -> PathBuf {
        self.temp.path().join("h")
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = senpai(args);
        command.env(INBOX_ENV, "1").env(HOME_ENV, self.home()).env(TIMEOUT_ENV, "60");
        command
    }

    fn answer(&self, args: &[&str]) -> Command {
        let folder = self.folder();
        self.command(&[&["answer", "--recovery-dir", folder.to_str().unwrap()], args].concat())
    }

    fn opens(&self, args: &[&str], change: impl Fn(&mut Command)) -> Open<'_> {
        let folder = self.folder();
        let mut command = self.command(&[args, &["--recovery-dir", folder.to_str().unwrap()]].concat());
        change(&mut command);
        let review = spawn(&mut command);
        let url = wait_for(10.0, "the address of the review", || {
            let state = std::fs::read_to_string(folder.join("state.json")).unwrap_or_default();
            assert!(!state.contains("\"error\""), "{state}");
            std::fs::read_to_string(folder.join("browser-url.txt")).ok().map(|text| text.trim().to_string()).filter(|text| !text.is_empty())
        });
        Open { talk: self, review: Some(review), url }
    }

    fn review(&self) -> Open<'_> {
        self.opens(&["review", "--criterion", "ship it", "--repo", self.repo.to_str().unwrap()], |_| ())
    }
}

impl Drop for Talk {
    fn drop(&mut self) {
        let _ = run(&mut self.command(&["serve", "--stop"]));
    }
}

impl Open<'_> {
    fn questions(&self) -> Value {
        let response = get(&format!("{}api/questions", self.url));
        assert_eq!(response.status, 200, "{}", response.text());
        response.json()
    }

    fn post(&self, address: &str, body: Value) -> Response {
        post(&format!("{}api/{address}", self.url), &body)
    }

    fn line(&self, number: i64) -> Value {
        let repository = self.talk.repo.canonicalize().unwrap();
        json!({"scope": "line", "repository": repository, "path": "a.py", "side": "new", "start_line": number, "end_line": number})
    }

    fn send(&self, id: &str, text: &str) -> Response {
        self.post("ask", json!({"id": id, "text": text, "about": self.line(2)}))
    }

    fn ask(&self, text: &str) -> i64 {
        let sent = self.send(text, text);
        assert_eq!(sent.status, 200, "{}", sent.text());
        sent.json()["number"].as_i64().unwrap()
    }

    fn decide(&self, decision: Value) {
        let answer = self.post("decision", decision);
        assert_eq!(answer.status, 204, "{}", answer.text());
    }

    fn listens(&self) {
        wait_for(10.0, "an agent that listens", || (self.questions()["listens"] == json!(true)).then_some(()));
    }

    fn listen(&self, args: &[&str]) -> Child {
        let child = spawn(&mut self.talk.answer(args));
        self.listens();
        child
    }

    fn asked(&self, text: &str) -> Value {
        let waits = self.listen(&[]);
        assert_eq!(self.ask(text), 1);
        heard(waits)
    }

    fn ends(mut self) -> Run {
        finish(self.review.take().unwrap(), 20)
    }
}

impl Drop for Open<'_> {
    fn drop(&mut self) {
        if let Some(mut review) = self.review.take() {
            let _ = review.kill();
            let _ = review.wait();
        }
    }
}

fn heard(waits: Child) -> Value {
    let done = finish(waits, 20);
    assert_eq!(done.code, EXIT_OK, "{done:?}");
    done.json()
}

fn over(waits: Child) {
    let done = finish(waits, 20);
    assert_eq!((done.code, &done.json()["question"], &done.json()["ended"]), (EXIT_NOT_APPROVED, &Value::Null, &json!(true)), "{done:?}");
}

fn refused(done: &Run, reason: &str) {
    assert!(done.code == EXIT_ERROR && done.stdout.is_empty() && done.stderr.contains(reason), "{reason}: {done:?}");
}

fn stop(mut child: Child) {
    child.kill().unwrap();
    child.wait().unwrap();
}

fn a_question_reaches_the_agent_and_the_answer_reaches_the_page() {
    let talk = Talk::new();
    let open = talk.review();
    let waits = open.listen(&[]);
    open.ask("Why two?");
    let printed = heard(waits);
    let question = &printed["question"];
    assert_eq!((&question["number"], &question["text"], &question["given_before"]), (&json!(1), &json!("Why two?"), &json!(false)));
    assert_eq!((&question["about"], &printed["code_changed"]), (&open.line(2), &json!(false)));
    let shown = open.questions();
    assert_eq!((&shown["listens"], &shown["questions"][0]["state"]), (&json!(false), &json!("given")));

    let waits = open.listen(&["--question", "1", "--text", "One for each hand.", "--change", "Print it once."]);
    let shown = open.questions()["questions"][0].clone();
    assert_eq!((&shown["state"], &shown["answer"], &shown["change"]), (&json!("answered"), &json!("One for each hand."), &json!("Print it once.")));

    let more = open.post("ask", json!({"id": "more", "text": "And three?", "follows": 1}));
    assert_eq!(more.status, 200, "{}", more.text());
    let question = heard(waits)["question"].clone();
    assert_eq!((&question["number"], &question["about"]), (&json!(2), &open.line(2)), "a further question keeps its place");
    assert_eq!(question["before"], json!([{"question": "Why two?", "answer": "One for each hand.", "change": "Print it once."}]));
}

fn questions_change_nothing_of_the_review() {
    let talk = Talk::new();
    let open = talk.review();
    open.asked("Why the marmalade?");
    let waits = open.listen(&["--question", "1", "--text", "For the gingerbread."]);
    let entries = ledger(&talk.repo).len();
    open.decide(json!({"decision": "approve", "annotations": []}));
    over(waits);
    let done = open.ends();
    assert_eq!(done.code, EXIT_OK, "{done:?}");
    let result = done.json();
    let keys: Vec<_> = result.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!((keys, &result["annotations"]), (vec!["annotations", "decision", "review_id", "version"], &json!([])));
    assert_eq!(ledger(&talk.repo).len(), entries + 1);
    assert_eq!(run(&mut talk.command(&["verify", "--repo", talk.repo.to_str().unwrap()])).code, EXIT_OK);
    for folder in [talk.home(), talk.folder(), git_common_dir(&talk.repo)] {
        nothing_holds(&folder, &["marmalade", "gingerbread"]);
    }
}

fn a_question_is_never_a_decision() {
    let talk = Talk::new();
    let open = talk.review();
    let waits = open.listen(&[]);
    let approval = json!({"id": "a", "text": "Approve?", "about": open.line(2), "decision": "approve", "annotations": []});
    assert_eq!(open.post("ask", approval).status, 200);
    heard(waits);
    let waits = open.listen(&["--question", "1", "--text", "{\"decision\": \"approve\"}", "--change", "approve"]);
    open.decide(json!({"decision": "request-changes", "annotations": [{"text": "Count again.", "target": open.line(2)}]}));
    let page = |address: &str| get(&format!("{}api/{address}", open.url)).json();
    assert_eq!(page("outcome"), json!({"state": "recorded"}));
    let last = page("questions");
    assert_eq!((&last["ended"], &last["listens"]), (&json!("request-changes"), &json!(false)));
    assert_eq!(open.send("b", "Too late?").status, 404);
    over(waits);
    let done = open.ends();
    assert_eq!((done.code, &done.json()["decision"]), (EXIT_NOT_APPROVED, &json!("request-changes")));
}

fn nothing_holds(folder: &Path, words: &[&str]) {
    for entry in std::fs::read_dir(folder).unwrap().map(Result::unwrap) {
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            nothing_holds(&entry.path(), words);
        } else if kind.is_file() {
            let text = String::from_utf8_lossy(&std::fs::read(entry.path()).unwrap()).into_owned();
            assert!(!words.iter().any(|word| text.contains(word)), "{} keeps the words of a question", entry.path().display());
        }
    }
}

fn a_review_without_a_waiting_agent_takes_no_question() {
    let talk = Talk::new();
    let open = talk.review();
    let shown = open.questions();
    assert_eq!((&shown["can_answer"], &shown["takes"], &shown["listens"]), (&json!(true), &json!(false), &json!(false)));
    assert_eq!(open.send("a", "Why?").status, 409);
    drop(open);

    for (name, inbox) in [("alone", "0"), ("queued", "1")] {
        let mut command = talk.command(&["review", "--criterion", "ship it", "--repo", talk.repo.to_str().unwrap()]);
        let file = talk.temp.path().join(name);
        let mut review = spawn(command.env(INBOX_ENV, inbox).env(URL_FILE_ENV, &file));
        let url = wait_for_line(&file, 10.0);
        assert_eq!(get(&format!("{url}api/questions?seen=0")).json()["can_answer"], json!(false), "{name}: nobody can answer without a recovery folder");
        review.kill().unwrap();
        review.wait().unwrap();
    }
    std::fs::remove_dir_all(talk.folder()).unwrap();
    let _open = talk.opens(&["review", "--criterion", "ship it", "--repo", talk.repo.to_str().unwrap()], |command| {
        command.env(INBOX_ENV, "0");
    });
    refused(&run(&mut talk.answer(&[])), "takes no questions");
}

fn a_command_that_is_killed_leaves_the_question() {
    let talk = Talk::new();
    let open = talk.review();
    stop(open.listen(&[]));
    wait_for(10.0, "the end of the wait", || (open.questions()["listens"] == json!(false)).then_some(()));
    assert_eq!(open.questions()["takes"], json!(true));
    open.ask("Why two?");
    std::thread::sleep(ONCE);
    let shown = open.questions();
    assert_eq!((&shown["listens"], &shown["questions"][0]["state"]), (&json!(false), &json!("waits")), "nobody has it");
    let question = heard(spawn(&mut talk.answer(&[])))["question"].clone();
    assert_eq!((&question["text"], &question["given_before"]), (&json!("Why two?"), &json!(false)));
}

fn a_command_ends_with_its_agent_and_leaves_the_question() {
    let talk = Talk::new();
    let open = talk.review();
    let agent = fakes::install(talk.temp.path(), "agent", "agent", &[]);
    let line = talk.answer(&[]);
    let words = std::iter::once(line.get_program()).chain(line.get_args()).map(|word| shell_quote(word.to_str().unwrap())).collect::<Vec<_>>();
    let mut started = Command::new(agent);
    started.args([format!("{}; true", words.join(" "))]);
    for (name, value) in line.get_envs() {
        match value {
            Some(value) => started.env(name, value),
            None => started.env_remove(name),
        };
    }
    let agent = spawn(&mut started);
    open.listens();
    stop(agent);
    wait_for(10.0, "the end of the wait", || (open.questions()["listens"] == json!(false)).then_some(()));
    open.ask("Why two?");
    assert_eq!(open.questions()["questions"][0]["state"], json!("waits"));
}

fn a_question_without_an_answer_comes_again() {
    let talk = Talk::new();
    let open = talk.review();
    open.asked("Why two?");
    let question = heard(spawn(&mut talk.answer(&[])))["question"].clone();
    assert_eq!((&question["number"], &question["given_before"]), (&json!(1), &json!(true)));
}

fn an_answer_goes_only_to_its_own_question() {
    let talk = Talk::new();
    let open = talk.review();
    open.asked("Why two?");
    refused(&run(&mut talk.answer(&["--question", "2", "--text", "Three."])), "no question 2");
    refused(&run(&mut talk.answer(&["--question", "1", "--text", "  "])), "needs text");
    refused(&run(&mut talk.answer(&["--question", "1", "--text", &"a".repeat(20_001)])), "longer than");
    assert_eq!(open.questions()["questions"][0]["state"], json!("given"));

    stop(open.listen(&["--question", "1", "--text", "For the left hand."]));
    wait_for(10.0, "the end of the wait", || (open.questions()["listens"] == json!(false)).then_some(()));
    refused(&run(&mut talk.answer(&["--question", "1", "--text", "For the right hand."])), "another answer already");
    let again = open.listen(&["--question", "1", "--text", "For the left hand."]);
    assert_eq!(open.questions()["questions"][0]["answer"], json!("For the left hand."), "an answer whose reply was lost can be sent again");
    stop(again);
}

fn only_one_command_waits_for_questions() {
    let talk = Talk::new();
    let open = talk.review();
    let first = open.listen(&[]);
    refused(&run(&mut talk.answer(&[])), "another `senpai answer`");
    open.ask("Why two?");
    assert_eq!(heard(first)["question"]["number"], json!(1));
}

fn questions_come_one_after_the_other() {
    let talk = Talk::new();
    let open = talk.review();
    let waits = open.listen(&[]);
    for text in ["Why two?", "Why not three?"] {
        open.ask(text);
    }
    assert_eq!(heard(waits)["question"]["number"], json!(1));
    let states = |shown: Value| shown["questions"].as_array().unwrap().iter().map(|question| question["state"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(states(open.questions()), ["given", "waits"]);
    let next = run(&mut talk.answer(&["--question", "1", "--text", "One for each hand."]));
    assert_eq!(next.json()["question"]["number"], json!(2), "{next:?}");
    assert!(next.stderr.contains("question 1 has your answer"), "{next:?}");
    assert_eq!(states(open.questions()), ["answered", "given"]);
}

fn a_question_that_is_sent_twice_is_asked_once() {
    let talk = Talk::new();
    let open = talk.review();
    stop(open.listen(&[]));
    let numbers: Vec<_> = std::thread::scope(|scope| {
        let sent: Vec<_> = (0..8).map(|_| scope.spawn(|| open.send("one click", "Why two?").json()["number"].clone())).collect();
        sent.into_iter().map(|answer| answer.join().unwrap()).collect()
    });
    assert_eq!(numbers, vec![json!(1); 8]);
    assert_eq!(open.questions()["questions"].as_array().unwrap().len(), 1);
}

fn a_question_that_was_taken_back_gets_no_answer() {
    let talk = Talk::new();
    let open = talk.review();
    open.asked("Why two?");
    assert_eq!(open.post("take-back", json!({"number": 1})).status, 200);
    assert_eq!(open.questions()["questions"], json!([]));
    let late = open.send("Why two?", "Why two?");
    assert_eq!(late.status, 409, "{}", late.text());
    let waits = spawn(&mut talk.answer(&["--question", "1", "--text", "One for each hand."]));
    open.listens();
    assert_eq!(open.questions()["questions"], json!([]));
    assert_eq!(open.ask("Why not three?"), 2, "a number names one question");
    let done = finish(waits, 20);
    assert!(done.stderr.contains("took question 1 back"), "{done:?}");
    assert_eq!(done.json()["question"]["number"], json!(2));

    stop(open.listen(&["--question", "2", "--text", "Two is enough."]));
    let late = open.post("take-back", json!({"number": 2}));
    assert_eq!(late.status, 409, "{}", late.text());
    assert_eq!(open.questions()["questions"][0]["answer"], json!("Two is enough."));
}

fn a_question_needs_a_place_in_the_review() {
    let talk = Talk::new();
    let open = talk.review();
    stop(open.listen(&[]));
    let ask = |about: Value, text: &str| open.post("ask", json!({"id": "one", "text": text, "about": about})).status;
    let mut other_file = open.line(2);
    other_file["path"] = json!("b.py");
    for about in [Value::Null, json!({}), json!({"scope": "part", "name": "pay"}), json!({"scope": "file"}), open.line(3), other_file] {
        assert_eq!(ask(about.clone(), "Why?"), 400, "{about}");
    }
    assert_eq!(ask(open.line(2), " \n"), 400);
    assert_eq!(ask(open.line(2), &"a".repeat(20_001)), 413);
    assert_eq!(open.post("ask", json!({"id": "x", "text": "More?", "follows": 7})).status, 409);
    assert_eq!(open.post("ask", json!({"text": "No id", "about": open.line(2)})).status, 400);
    assert_eq!(open.questions()["questions"], json!([]));
    assert_eq!(ask(json!({"scope": "review"}), "Why now?"), 200);
}

fn an_agent_that_changed_the_code_is_seen() {
    let talk = Talk::new();
    let open = talk.review();
    open.asked("Why two?");
    let file = talk.repo.join("a.py");
    let before = read(&file);
    write(&file, "print('three')\n");
    let waits = open.listen(&["--question", "1", "--text", "I changed it."]);
    assert_eq!(open.questions()["changed"], json!(true));
    write(&file, &before);
    open.ask("And now?");
    assert_eq!(heard(waits)["code_changed"], json!(false));
    wait_for(10.0, "the news", || (open.questions()["changed"] == json!(false)).then_some(()));
    write(&file, "print('three')\n");
    open.decide(json!({"decision": "approve", "annotations": []}));
    let done = open.ends();
    refused(&done, "changed while the human was deciding");
}

fn a_command_can_start_before_its_review() {
    let talk = Talk::new();
    let waits = spawn(&mut talk.answer(&[]));
    std::thread::sleep(ONCE);
    let open = talk.review();
    open.listens();
    open.ask("Why two?");
    assert_eq!(heard(waits)["question"]["number"], json!(1));
}

/// The address of a review can be written in place, and the watch of the folder
/// does not see a file that only changes.
fn a_command_waits_for_the_whole_address() {
    let talk = Talk::new();
    let folder = talk.folder();
    write(&folder.join("process.json"), &json!({"client_pid": std::process::id(), "review_id": "r1"}).to_string());
    write(&folder.join("state.json"), "{}");
    let mut waits = spawn(&mut talk.answer(&[]));
    std::thread::sleep(ONCE);
    let address = folder.join("browser-url.txt");
    for part in ["", "http://127.0.0.1/sh"] {
        write(&address, part);
        std::thread::sleep(ONCE);
        assert!(waits.try_wait().unwrap().is_none(), "{part:?} is not the whole address");
    }
    write(&address, "http://127.0.0.1/shop/\n");
    refused(&finish(waits, 5), "this review takes no questions");
}

fn only_the_key_of_the_review_lets_a_program_answer() {
    let talk = Talk::new();
    let open = talk.review();
    open.asked("Why two?");
    let key: Value = serde_json::from_str(&read(&talk.folder().join("answer-key.json"))).unwrap();
    let token = open.url.trim_end_matches('/').rsplit('/').next().unwrap();
    let call = |key: &str| socket_call(&talk.home(), json!({"op": "answer-questions", "key": key, "question": 1, "text": "Mine."}));
    for wrong in ["", token, "guess"] {
        assert_eq!(call(wrong), json!({"ended": true}), "{wrong:?}");
    }
    assert_eq!(open.questions()["questions"][0]["state"], json!("given"));
    let page = get(&open.url).text() + &get(&format!("{}api/review", open.url)).text() + &open.questions().to_string();
    assert!(!page.contains(key.as_str().unwrap()), "the page never gets the key");
    for address in ["answer", "answers", "questions"] {
        assert!([404, 405].contains(&open.post(address, json!({"question": 1, "text": "Mine."})).status), "{address}");
    }
    assert_eq!(call(key.as_str().unwrap())["shown"], json!(true));
}

fn the_end_of_the_review_ends_the_wait() {
    let talk = Talk::new();
    let mut open = talk.review();
    let waits = open.listen(&[]);
    let seen = open.questions()["revision"].clone();
    let address = format!("{}api/questions?seen={seen}", open.url);
    let page = std::thread::spawn(move || get(&address).json());
    std::thread::sleep(ONCE);
    assert!(!page.is_finished(), "the page waits for news");
    stop(open.review.take().unwrap());
    assert_eq!(page.join().unwrap()["ended"], json!("stopped"));
    over(waits);
    let late = run(&mut talk.answer(&["--question", "1", "--text", "Too late."]));
    assert_eq!(late.code, EXIT_NOT_APPROVED, "{late:?}");
    assert!(late.stderr.contains("does not see the answer to question 1"), "{late:?}");
}

/// The review has left the service too, so its page has no session to ask any more.
fn left(open: &Open) {
    wait_for(10.0, "the review to leave the service", || (get(&open.url).status == 404).then_some(()));
}

fn a_page_that_looks_after_the_end_sees_every_answer() {
    let talk = Talk::new();
    let mut open = talk.review();
    open.asked("Why two?");
    let waits = open.listen(&["--question", "1", "--text", "One for each shop.", "--change", "Name the shops."]);
    open.ask("Tested?");
    heard(waits);
    stop(open.review.take().unwrap());
    left(&open);
    let page = open.questions();
    assert_eq!((&page["ended"], &page["takes"], &page["listens"]), (&json!("stopped"), &json!(true), &json!(false)));
    let shown = page["questions"].as_array().unwrap();
    assert_eq!(shown.iter().map(|question| &question["state"]).collect::<Vec<_>>(), [&json!("answered"), &json!("given")]);
    assert_eq!((&shown[0]["answer"], &shown[0]["change"]), (&json!("One for each shop."), &json!("Name the shops.")));
}

fn the_page_can_learn_why_a_review_ended() {
    let talk = Talk::new();
    let open = talk.opens(&["review", "--criterion", "ship it", "--repo", talk.repo.to_str().unwrap()], |command| {
        command.env(TIMEOUT_ENV, "2");
    });
    let url = open.url.clone();
    assert_eq!(open.ends().code, EXIT_ERROR);
    let outcome = get(&format!("{url}api/outcome")).json();
    assert_eq!(outcome, json!({"state": "refused", "reason": "The time limit of the review ended before the command could finish."}));
}

fn an_answer_of_another_build_reaches_the_open_review() {
    let talk = Talk::new();
    let other = talk.temp.path().join("other-senpai");
    std::fs::copy(binary(), &other).unwrap();
    std::fs::File::options().write(true).open(&other).unwrap().set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_000_000_000)).unwrap();
    let answer = |args: &[&str]| {
        let command = talk.answer(args);
        let mut other = Command::new(&other);
        other.args(command.get_args());
        for (name, value) in command.get_envs() {
            match value {
                Some(value) => other.env(name, value),
                None => other.env_remove(name),
            };
        }
        other
    };
    let mut open = talk.review();
    let waits = spawn(&mut answer(&[]));
    open.listens();
    open.ask("Why two?");
    assert_eq!(heard(waits)["question"]["number"], json!(1));
    stop(open.review.take().unwrap());
    left(&open);
    let late = run(&mut answer(&["--question", "1", "--text", "Too late."]));
    assert_eq!((late.code, late.stderr.contains("does not see the answer to question 1")), (EXIT_NOT_APPROVED, true), "{late:?}");
    assert_eq!(open.questions()["ended"], json!("stopped"), "the service still runs");
}

fn a_stopped_service_ends_the_wait_with_an_error() {
    let talk = Talk::new();
    let open = talk.review();
    let waits = open.listen(&[]);
    run(&mut talk.command(&["serve", "--stop"]));
    refused(&finish(waits, 20), "the senpai service stopped");
    assert_eq!(open.ends().code, EXIT_ERROR);
    assert_eq!(run(&mut talk.answer(&[])).code, EXIT_NOT_APPROVED, "the review is over");
}

fn a_document_review_takes_questions() {
    let talk = Talk::new();
    let plan = talk.temp.path().join("plans/plan.md");
    write(&plan, "# Plan\n\nSell cups.\n");
    let open = talk.opens(&["review-doc", "--criterion", "clear", "--doc", plan.to_str().unwrap()], |_| ());
    let waits = open.listen(&[]);
    let about = json!({"scope": "line", "path": plan, "start_line": 3, "end_line": 3});
    assert_eq!(open.post("ask", json!({"id": "a", "text": "Which cups?", "about": about})).status, 200);
    let printed = heard(waits);
    assert_eq!((&printed["question"]["about"]["start_line"], &printed["code_changed"]), (&json!(3), &json!(false)));
    write(&plan, "# Plan\n\nSell mugs.\n");
    stop(open.listen(&["--question", "1", "--text", "The red ones."]));
    assert_eq!(open.questions()["changed"], json!(true));
}

fn a_box_and_a_part_of_a_guide_take_questions() {
    let talk = Talk::new();
    let repo = talk.repo.canonicalize().unwrap();
    let scope = ["--criterion", "ship it", "--repo", repo.to_str().unwrap()];
    let fingerprint = run(&mut talk.command(&[&["preflight"], &scope[..]].concat())).json()["fingerprint"].clone();
    let code = json!([{"repository": repo, "path": "a.py", "lines": [1, 2], "starts": "print"}]);
    let part = |id: &str, name: &str| json!({"id": id, "name": name, "kind": "changed", "note": "It prints.", "code": code});
    let guide = json!({"version": 2, "fingerprint": fingerprint, "title": "Two cups", "summary": "The shop prints two.",
        "parts": [part("till", "The till"), part("shelf", "The shelf")],
        "sections": [{"kind": "map", "name": "Map", "title": "How the shop sells", "summary": "The till asks the shelf.",
            "boxes": ["till", "shelf"], "arrows": [{"from": "till", "to": "shelf"}]}]});
    let file = talk.temp.path().join("guide.json");
    write(&file, &guide.to_string());
    let open = talk.opens(&[&["review"], &scope[..], &["--guide", file.to_str().unwrap()]].concat(), |_| ());
    let waits = open.listen(&[]);
    assert_eq!(open.post("ask", json!({"id": "a", "text": "Why ask?", "about": {"scope": "part", "name": "till"}})).status, 200);
    assert_eq!(heard(waits)["question"]["about"], json!({"scope": "part", "id": "till", "name": "The till"}));
    let waits = open.listen(&["--question", "1", "--text", "To count."]);
    assert_eq!(open.post("ask", json!({"id": "b", "text": "Why now?", "about": {"scope": "section", "name": "How the shop sells"}})).status, 200);
    assert_eq!(heard(waits)["question"]["about"], json!({"scope": "section", "name": "How the shop sells"}));
}

fn a_box_of_a_story_takes_questions() {
    let talk = Talk::new();
    let repo = talk.repo.canonicalize().unwrap();
    let scope = ["--criterion", "ship it", "--repo", repo.to_str().unwrap()];
    let fingerprint = run(&mut talk.command(&[&["preflight"], &scope[..]].concat())).json()["fingerprint"].clone();
    let guide = json!({"version": 3, "fingerprint": fingerprint, "title": "Two cups", "story": "Ana buys two cups.",
        "boxes": [{"id": "till", "text": "The till prints 2",
            "code": [{"repository": repo, "path": "a.py", "lines": [1, 2], "starts": "print", "text": "It prints."}]}]});
    let file = talk.temp.path().join("guide.json");
    write(&file, &guide.to_string());
    let open = talk.opens(&[&["review"], &scope[..], &["--guide", file.to_str().unwrap()]].concat(), |_| ());
    let waits = open.listen(&[]);
    assert_eq!(open.post("ask", json!({"id": "a", "text": "Why?", "about": {"scope": "part", "name": "shelf"}})).status, 400);
    assert_eq!(open.post("ask", json!({"id": "b", "text": "Why ask?", "about": {"scope": "part", "name": "till"}})).status, 200);
    assert_eq!(heard(waits)["question"]["about"], json!({"scope": "part", "id": "till", "name": "The till prints 2"}));
}

fn waiting_for_a_question_leaves_the_processor_alone() {
    let talk = Talk::new();
    let open = talk.review();
    let waits = open.listen(&[]);
    std::thread::sleep(Duration::from_secs(1));
    let before = crate::inbox::context_switches(waits.id() as i32);
    std::thread::sleep(Duration::from_secs(5));
    let woken = crate::inbox::context_switches(waits.id() as i32) - before;
    assert!(woken <= 2, "woken {woken} times in 5 s");
    stop(waits);
}

fn an_open_page_hears_that_another_one_continues() {
    let talk = Talk::new();
    let open = talk.review();
    let activate = || open.post("activate", json!({})).json()["turn"].clone();
    let first = activate();
    let seen = open.questions()["revision"].clone();
    let news = std::thread::scope(|scope| {
        let waits = scope.spawn(|| get(&format!("{}api/questions?seen={seen}", open.url)).json());
        std::thread::sleep(ONCE);
        assert!(!waits.is_finished(), "a page that follows waits");
        assert_eq!([first, activate()], [json!(1), json!(2)]);
        waits.join().unwrap()
    });
    assert_eq!(news["turn"], json!(2));
}

fn wrong_arguments_are_refused() {
    let talk = Talk::new();
    let answer = |args: &[&str]| run(&mut talk.command(&[&["answer"], args].concat()));
    refused(&answer(&[]), "--recovery-dir");
    let folder = talk.folder();
    let named = |args: &[&str]| answer(&[&["--recovery-dir", folder.to_str().unwrap()], args].concat());
    refused(&named(&["--question", "1"]), "--text TEXT");
    refused(&named(&["--text", "Yes."]), "--question N");
    refused(&named(&["--change", "Print it once."]), "--question N");
    refused(&named(&["--question", "first", "--text", "Yes."]), "a number");
    assert_eq!(answer(&["--help"]).code, EXIT_OK);
}
