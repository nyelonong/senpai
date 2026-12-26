use std::process::Child;

use crate::phone::{waiting_review, Phones, HOST, LEFT_OUT};
use crate::support::*;

pub const TESTS: &[(&str, fn())] = &[
    ("a_phone_approves_a_review", a_phone_approves_a_review),
    ("only_its_own_page_acts_from_a_phone", only_its_own_page_acts_from_a_phone),
    ("a_page_acts_only_from_its_own_port", a_page_acts_only_from_its_own_port),
    ("another_page_reads_nothing_with_the_cookie_of_a_phone", another_page_reads_nothing_with_the_cookie_of_a_phone),
    ("no_page_for_a_phone_opens_in_a_frame", no_page_for_a_phone_opens_in_a_frame),
    ("a_strange_phone_gets_no_data_from_any_address", a_strange_phone_gets_no_data_from_any_address),
    ("the_first_decision_wins", the_first_decision_wins),
    ("a_phone_and_the_computer_share_the_draft", a_phone_and_the_computer_share_the_draft),
    ("a_removed_phone_cannot_act", a_removed_phone_cannot_act),
    ("a_phone_removed_while_it_sends_cannot_act", a_phone_removed_while_it_sends_cannot_act),
    ("a_phone_removed_while_it_waits_for_the_outcome_gets_none", a_phone_removed_while_it_waits_for_the_outcome_gets_none),
    ("an_approval_of_a_changed_document_does_not_count", an_approval_of_a_changed_document_does_not_count),
    ("a_phone_cannot_close_a_review", a_phone_cannot_close_a_review),
    ("a_review_that_a_phone_can_decide_stays_open", a_review_that_a_phone_can_decide_stays_open),
    ("a_review_that_ended_leads_a_phone_to_the_list", a_review_that_ended_leads_a_phone_to_the_list),
    ("a_phone_answers_the_question_that_it_shows", a_phone_answers_the_question_that_it_shows),
    ("a_phone_answers_a_task", a_phone_answers_a_task),
    ("a_phone_asks_for_programs", a_phone_asks_for_programs),
    ("a_phone_asks_about_a_review", a_phone_asks_about_a_review),
    ("a_phone_removed_while_it_waits_for_an_answer_gets_none", a_phone_removed_while_it_waits_for_an_answer_gets_none),
];

pub const APPROVE: &str = r#"{"decision":"approve","annotations":[]}"#;
/// A browser sends the cookie also for a page on another port of the same name.
pub const OTHER_PAGE: [(&str, &str); 3] = [("Origin", "https://desk.example.ts.net:8443"), ("Sec-Fetch-Site", "same-site"), ("Senpai-Page", LEFT_OUT)];

fn call_with(phones: &Phones, cookie: &str, more: &[(&str, &str)], method: &str, path: &str, body: &str) -> Response {
    let of_phone = [("Host", phones.host.as_str()), ("Tailscale-User-Login", "ada@example.com"), ("Cookie", cookie)];
    phones.call_as(&[&of_phone[..], more].concat(), method, path, body)
}

pub fn still_waits(review: &mut Child) {
    std::thread::sleep(std::time::Duration::from_millis(400));
    assert!(review.try_wait().unwrap().is_none(), "the review still waits");
}

pub fn stop(mut review: Child) {
    review.kill().unwrap();
    review.wait().unwrap();
}

fn a_phone_approves_a_review() {
    let phones = Phones::new();
    let cookie = phones.add("pocket");
    let (review, path, _) = waiting_review(&phones);
    for page in ["/", "/inbox/", &path] {
        assert!(phones.get(&cookie, page).text().contains("<html lang=\"en\" data-phone>"), "{page}");
    }
    let answer = phones.call(&cookie, "POST", &format!("{path}api/doc-decision"), APPROVE);
    assert_eq!(answer.status, 204, "{}", answer.text());
    let done = finish(review, 15);
    assert_eq!(done.code, EXIT_OK, "{done:?}");
}

fn only_its_own_page_acts_from_a_phone() {
    let phones = Phones::new();
    let cookie = phones.add("pocket");
    let (mut review, path, _) = waiting_review(&phones);
    let decision = format!("{path}api/doc-decision");
    let own = format!("https://{HOST}");
    let (no_tls, longer, two) = (format!("http://{HOST}"), format!("{own}.example.com"), format!("{own} https://shop.example.com"));
    for (what, origin, header) in [
        ("another site", "https://shop.example.com", "1"),
        ("another port", OTHER_PAGE[0].1, "1"),
        ("the same name without TLS", no_tls.as_str(), "1"),
        ("a longer name", longer.as_str(), "1"),
        ("two origins", two.as_str(), "1"),
        ("a sandboxed file", "null", "1"),
        ("an empty origin", "", "1"),
        ("no origin", LEFT_OUT, "1"),
        ("a form, which cannot send the header", own.as_str(), LEFT_OUT),
    ] {
        for (path, body) in [(decision.as_str(), APPROVE), ("/api/answer", "{}"), ("/api/task-answer", "{}"), ("/api/work-state", "{}"), ("/api/running/stop", "{}"), ("/phone/ask", ""), ("/phone/code", "{}")] {
            let refused = call_with(&phones, &cookie, &[("Origin", origin), ("Senpai-Page", header)], "POST", path, body);
            assert!(refused.status == 401 && refused.text().contains("not from senpai"), "{what} {path}: {} {}", refused.status, refused.text());
        }
    }
    let asked = call_with(&phones, &cookie, &[("Origin", "https://shop.example.com"), ("Access-Control-Request-Headers", "senpai-page")], "OPTIONS", &decision, "");
    assert!(asked.status == 501 && asked.header("Access-Control-Allow-Origin").is_none() && asked.header("Access-Control-Allow-Headers").is_none());
    still_waits(&mut review);
    assert_eq!(phones.call(&cookie, "POST", &decision, APPROVE).status, 204, "a refused try does not end the review");
    assert_eq!(finish(review, 15).code, EXIT_OK);
}

fn a_page_acts_only_from_its_own_port() {
    let phones = Phones::at_port(8443);
    let cookie = phones.add("pocket");
    let (review, path, _) = waiting_review(&phones);
    let decision = format!("{path}api/doc-decision");
    for port in ["", ":443", ":8444", ":08443", ":8443/"] {
        let origin = format!("https://{HOST}{port}");
        assert_eq!(call_with(&phones, &cookie, &[("Origin", &origin)], "POST", &decision, APPROVE).status, 401, "{origin}");
    }
    assert_eq!(phones.call(&cookie, "POST", &decision, APPROVE).status, 204);
    assert_eq!(finish(review, 15).code, EXIT_OK);
}

fn another_page_reads_nothing_with_the_cookie_of_a_phone() {
    let phones = Phones::new();
    let cookie = phones.add("pocket");
    let (review, path, _) = waiting_review(&phones);
    for address in ["/api/works".to_string(), "/inbox/api/items".into(), "/api/phones".into(), format!("{path}api/doc")] {
        for (site, status) in [("same-site", 403), ("cross-site", 403), ("same-origin", 200), ("none", 200)] {
            assert_eq!(call_with(&phones, &cookie, &[("Sec-Fetch-Site", site)], "GET", &address, "").status, status, "{address} {site}");
        }
    }
    assert_eq!(call_with(&phones, &cookie, &[("Sec-Fetch-Site", "cross-site")], "GET", "/", "").status, 200, "a link in a chat opens senpai");
    stop(review);
}

fn no_page_for_a_phone_opens_in_a_frame() {
    let phones = Phones::new();
    let cookie = phones.add("pocket");
    let (review, path, _) = waiting_review(&phones);
    for (cookie, page) in [("", "/"), (&cookie, "/"), (&cookie, "/inbox/"), (&cookie, &path)] {
        let answer = phones.get(cookie, page);
        let policy = answer.header("content-security-policy").expect("a policy");
        assert!(answer.status == 200 && policy.contains("frame-ancestors 'none'"), "{page}: {policy}");
    }
    stop(review);
}

/// Each address in the match arms of the service, with a real name for each
/// variable, so that a new one is in this test without a change here.
fn addresses_in(source: &str, names: &dyn Fn(&str) -> Vec<String>) -> Vec<String> {
    let mut addresses = Vec::new();
    for arm in source.split('[').skip(1).filter_map(|rest| rest.split(']').next()) {
        let parts: Vec<&str> = arm.split(',').map(str::trim).collect();
        let is_address = arm.contains('"') && parts.iter().all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric() || " \"|_-@.()".contains(c)));
        if !is_address {
            continue;
        }
        let mut found = vec![String::new()];
        for part in parts {
            let choices: Vec<String> = match part.contains('"') {
                true => part.split('"').skip(1).step_by(2).map(str::to_string).collect(),
                false => names(part.split(['@', ' ']).next().unwrap()),
            };
            found = found.iter().flat_map(|start| choices.iter().map(move |choice| format!("{start}/{choice}"))).collect();
        }
        addresses.extend(found);
    }
    addresses
}

fn a_strange_phone_gets_no_data_from_any_address() {
    let mut phones = Phones::new();
    let desk = &phones.service.desk;
    let notes = desk.tmp.path().join("notes");
    write(&notes.join("shelf.md"), "# Blue shelf\n\nIt holds cups.\n\n![[cups.png]]\n");
    std::fs::write(notes.join("cups.png"), b"\x89PNG\r\n\x1a\nBlue shelf").unwrap();
    desk.configure(&format!("folders: [\"{}\"]\n", notes.display()));
    phones.service.stop();
    phones.service.start();
    let (kept, lost) = (phones.add("pocket"), phones.add("lost"));
    let desk = &phones.service.desk;
    write(&desk.tmp.path().join("cups.html"), "<p>Sell cups.</p>");
    desk.ok(&["task", "add", "Sell cups", "--status", "waiting", "--waits", "me", "--choice", "By card", "--choice", "By transfer"]);
    desk.ok(&["task", "attach", "1", "cups.html"]);
    let (review, path, key) = waiting_review(&phones);
    let file_of = |cookie: &str| phones.get(cookie, "/api/works/build-with-ai/1").json()["files"][0]["url"].as_str().unwrap().to_string();
    let file = file_of(&lost);
    let token_of = |path: &str| path.split('/').nth(1).unwrap().to_string();
    let search = "/api/search?q=cups";
    assert!(phones.get(&kept, search).text().contains("Blue shelf") && phones.get("", &file).text().contains("Sell cups."));
    let image = format!("/api/images{}/cups.png", notes.display());
    let links = format!("/api/links{}/shelf.md?note=cups.png", notes.display());
    assert!(phones.get(&lost, &image).text().contains("Blue shelf") && phones.get(&lost, &links).text().contains("\"isImage\":true"));
    assert_eq!(phones.command(&["remove", "lost"]).code, EXIT_OK);

    let names = |variable: &str| match variable {
        "work" => vec!["build-with-ai".to_string(), "no-such-work".into()],
        "task" => vec!["1".into(), "9".into()],
        "name" => vec!["cups.html".into(), "markdown-it.min.js".into()],
        "words" => vec!["cups".into()],
        "look" => vec!["inside".into(), "count".into()],
        "action" => vec!["add".into(), "stop".into(), "undo".into()],
        _ => vec!["cups".into()],
    };
    let sources = [include_str!("../../src/inbox.rs"), include_str!("../../src/html.rs"), include_str!("../../src/work_page.rs")];
    let mut found: Vec<String> = sources.iter().flat_map(|source| addresses_in(source, &names)).collect();
    for known in ["/api/works", "/api/works/build-with-ai/1/cups.html", "/api/documents", "/api/links/cups", "/api/images/cups", "/api/phones", "/api/phones/turn-on", "/api/phones/open", "/api/phones/cancel", "/api/phones/allow", "/api/phones/refuse", "/phone/ask", "/phone/ask/wait", "/phone/ask/stop", "/api/running/stop", "/api/doc-decision", "/api/screenshots/cups", "/cups/api/outcome", "/cups/api/questions", "/api/questions", "/api/ask", "/api/take-back", "/api/draft", "/api/activate", "/api/search", "/api/folders/inside", "/api/folders/count", "/api/folders/add", "/api/folders/stop", "/api/folders/undo", "/api/task-answer", "/inbox/api/task-answer", "/api/work-state", "/inbox/api/work-state"] {
        assert!(found.iter().any(|path| path == known), "the walk misses {known}: {found:?}");
    }
    found.sort();
    found.dedup();
    let starts = ["".to_string(), "/inbox".into(), format!("/{}", token_of(&path)), format!("/{}", token_of(&file)), "/no-such-token".into()];
    let mut all: Vec<String> = starts.iter().flat_map(|start| found.iter().map(move |path| format!("{start}{path}"))).collect();
    all.extend([file, "/".into(), path.clone(), "/api/works?page=visible".into(), search.into(), format!("/inbox{search}"), format!("/inbox{image}"), format!("/inbox{links}"), image, links, format!("{path}api/closing?page=1"), format!("{path}api/outcome"), "/new-page/of/tomorrow".into()]);

    let titles = ["Blue shelf", "By card", "Sell cups", "Build with AI", "cups.html\"", "\"isImage\":true", "approve the plan", key.as_str()];
    let mut refused = 0;
    for (cookie, more, of_data) in [("", &[][..], 401), (&lost, &[][..], 401), (&kept, &OTHER_PAGE[..], 403)] {
        for method in ["GET", "POST", "HEAD", "PUT", "DELETE"] {
            for path in &all {
                let is_data = path.contains("/api/");
                if cookie == kept && !is_data {
                    continue;
                }
                let answer = call_with(&phones, cookie, &[more, &[("X-Senpai-Key", key.as_str())]].concat(), method, path, "");
                let (status, text) = (answer.status, answer.text());
                assert!(!titles.iter().any(|title| text.contains(title)), "{method} {path}: {text}");
                match method {
                    "GET" if is_data => assert_eq!(status, of_data, "{path}"),
                    "GET" => assert!(status == 200 || path.contains("/vendor/") || path.contains("/font/") || path.contains("-diagram"), "{path}: {status}"),
                    "POST" if is_data => assert_eq!(status, 401, "{path}"),
                    "POST" => assert!(status != 200 || path == "/phone/ask/wait", "{path}: {status}"),
                    _ => assert_eq!(status, 501, "{method} {path}"),
                }
                refused += usize::from(is_data);
            }
        }
    }
    assert!(refused > 1000, "{refused}");
    stop(review);
}

fn the_first_decision_wins() {
    let phones = Phones::new();
    let cookie = phones.add("pocket");
    let (review, path, _) = waiting_review(&phones);
    let decision = format!("{path}api/doc-decision");
    let mut answers: Vec<u16> = std::thread::scope(|scope| {
        let taps: Vec<_> = (0..4).map(|_| scope.spawn(|| phones.call(&cookie, "POST", &decision, APPROVE).status)).collect();
        taps.into_iter().map(|tap| tap.join().unwrap()).collect()
    });
    answers.sort();
    assert!(answers[0] == 204 && answers[1..].iter().all(|status| [403, 409].contains(status)), "{answers:?}");
    assert_eq!(finish(review, 15).code, EXIT_OK);
}

fn a_phone_and_the_computer_share_the_draft() {
    let phones = Phones::new();
    let (cookie, lost) = (phones.add("pocket"), phones.add("lost"));
    let (review, path, key) = waiting_review(&phones);
    let to = |action: &str, turn: u64, number: u64| format!("{path}api/{action}?turn={turn}&number={number}");
    let activate = || phones.call(&cookie, "POST", &format!("{path}api/activate"), "{}").json();
    let (words, other) = (r#"{"threads":[],"comment":"Sell plates too","typed":null}"#, r#"{"threads":[],"comment":"Sell nothing","typed":null}"#);
    let on_computer = |address: &str, body: &str| phones.service.call("POST", &phones.service.host(), address, Some(&key), &[], body);
    activate();
    assert_eq!(phones.call(&cookie, "POST", &to("draft", 1, 1), words).status, 204);
    assert_eq!(on_computer(&format!("{path}api/activate"), "{}").json()["draft"]["comment"], "Sell plates too");
    assert_eq!(phones.call(&cookie, "POST", &to("draft", 1, 2), other).status, 423);
    assert_eq!(phones.call(&cookie, "POST", &to("doc-decision", 1, 1), APPROVE).status, 423);
    assert_eq!(on_computer(&to("draft", 2, 1), words).status, 204);
    assert_eq!(phones.command(&["remove", "lost"]).code, EXIT_OK);
    for action in ["activate", "draft"] {
        assert_eq!(phones.call(&lost, "POST", &to(action, 2, 9), other).status, 401);
        assert_eq!(call_with(&phones, &cookie, &OTHER_PAGE, "POST", &to(action, 2, 9), other).status, 401);
    }
    assert_eq!(on_computer(&to("draft", 2, 2), words).status, 204, "a refused phone takes the review from nobody");
    assert_eq!(activate(), json!({"turn": 3, "stamp": [2, 2], "draft": {"threads": [], "comment": "Sell plates too", "typed": null}}));
    stop(review);
}

fn a_removed_phone_cannot_act() {
    let phones = Phones::new();
    let cookie = phones.add("lost");
    let (mut review, path, _) = waiting_review(&phones);
    assert_eq!(phones.command(&["remove", "lost"]).code, EXIT_OK);
    assert_eq!(phones.call(&cookie, "POST", &format!("{path}api/doc-decision"), APPROVE).status, 401);
    still_waits(&mut review);
    stop(review);
}

/// tiny_http reads a body of at most 1024 bytes before it gives the request to senpai.
const LONG: usize = 4000;

fn remove_during_the_request(phones: &Phones, name: &str) {
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert_eq!(phones.command(&["remove", name]).code, EXIT_OK);
}

fn a_phone_removed_while_it_sends_cannot_act() {
    let phones = Phones::new();
    let cookie = phones.add("lost");
    let (mut review, path, _) = waiting_review(&phones);
    let path = format!("{path}api/doc-decision");
    let note = json!({"text": "n".repeat(LONG), "target": {"scope": "review"}});
    let approve = json!({"decision": "approve", "annotations": [note]}).to_string();
    let of_phone = [("Host", HOST), ("Tailscale-User-Login", "ada@example.com"), ("Cookie", &cookie)];
    let answer = phones.call_slowly(&of_phone, "POST", &path, &approve, || remove_during_the_request(&phones, "lost"));
    assert_eq!(answer.status, 401, "{}", answer.text());
    still_waits(&mut review);
    stop(review);
}

fn a_phone_removed_while_it_waits_for_the_outcome_gets_none() {
    let phones = Phones::new();
    let cookie = phones.add("lost");
    let (review, path, _) = waiting_review(&phones);
    let headers = [("Host", phones.host.as_str()), ("Tailscale-User-Login", "ada@example.com"), ("Cookie", &cookie)];
    let answer = phones.call_slowly(&headers, "GET", &format!("{path}api/outcome"), "", || {
        remove_during_the_request(&phones, "lost");
        let computer = &phones.service;
        assert_eq!(computer.call("POST", &computer.host(), &format!("{path}api/doc-decision"), None, &[], APPROVE).status, 204);
    });
    assert_eq!(answer.status, 401, "{}", answer.text());
    assert_eq!(finish(review, 15).code, EXIT_OK);
}

fn an_approval_of_a_changed_document_does_not_count() {
    let phones = Phones::new();
    let cookie = phones.add("pocket");
    let (review, path, _) = waiting_review(&phones);
    assert_eq!(phones.get(&cookie, &format!("{path}api/doc")).status, 200);
    write(&phones.service.desk.tmp.path().join("plan.md"), "# Plan\n\nSell the shop.\n");
    assert_eq!(phones.call(&cookie, "POST", &format!("{path}api/doc-decision"), APPROVE).status, 204);
    let answer = phones.get(&cookie, &format!("{path}api/outcome"));
    assert_eq!(answer.json(), json!({"state": "refused", "reason": "The document changed while the review was open."}));
    assert_eq!(phones.get("", &format!("{path}api/outcome")).status, 401);
    let done = finish(review, 15);
    assert_ne!(done.code, EXIT_OK, "{done:?}");
}

fn a_phone_cannot_close_a_review() {
    let phones = Phones::new();
    let cookie = phones.add("pocket");
    let (mut review, path, _) = waiting_review(&phones);
    for path in [format!("{path}api/closing"), format!("{path}api/doc"), "/api/works".into(), "/phone/other".into()] {
        assert_eq!(phones.call(&cookie, "POST", &path, "").status, 403, "{path}");
    }
    still_waits(&mut review);
    stop(review);
}

fn a_review_that_a_phone_can_decide_stays_open() {
    let phones = Phones::new();
    let cookie = phones.add("pocket");
    let desk = &phones.service.desk;
    let note = desk.tmp.path().join("plan.md");
    write(&note, "# Plan\n");
    let mut command = desk.command(&["review-doc", "--criterion", "approve the plan", "--doc"]);
    command.arg(&note).env(INBOX_ENV, "1").env(REVIEWER_ENV, "html").env(NO_BROWSER_ENV, "1").env(IDLE_ENV, "2");
    let mut review = spawn(&mut command);
    let path = wait_for(10.0, "the review", || {
        phones.get(&cookie, "/inbox/api/items").json()["items"][0]["url"].as_str().map(str::to_string)
    });
    assert_eq!(phones.get(&cookie, &format!("{path}api/doc")).status, 200);
    std::thread::sleep(std::time::Duration::from_secs(3));
    still_waits(&mut review);
    stop(review);
}

fn a_review_that_ended_leads_a_phone_to_the_list() {
    let phones = Phones::new();
    let cookie = phones.add("pocket");
    let (review, path, _) = waiting_review(&phones);
    stop(review);
    for path in [path.as_str(), path.trim_end_matches('/')] {
        let moved = wait_for(10.0, "the end of the review", || Some(phones.get(&cookie, path)).filter(|answer| answer.status != 200));
        assert_eq!((moved.status, moved.header("Location")), (303, Some("/?ended")), "{path}");
    }
    assert_eq!(phones.get(&cookie, "/?ended").status, 200);
}

fn a_phone_answers_the_question_that_it_shows() {
    let phones = Phones::new();
    let cookie = phones.add("pocket");
    let desk = &phones.service.desk;
    let asking = spawn(desk.command(&["ask", "--question", "Which cup?", "--option", "blue"]).env(INBOX_ENV, "1").env(NO_BROWSER_ENV, "1"));
    let item = wait_for(10.0, "the question", || {
        phones.get(&cookie, "/inbox/api/items").json()["items"].as_array().unwrap().first().cloned()
    });
    let listed = desk.ok(&["inbox", "--json"]);
    assert!(listed["items"][0]["title"] == json!("Which cup?") && listed["items"][0].get("key").is_none(), "only a page needs the key: {listed}");
    let answer = |key: Value| phones.call(&cookie, "POST", "/inbox/api/answer", &json!({"id": item["id"], "key": key, "option": "blue", "text": ""}).to_string());
    for key in [json!(null), json!("other"), json!(5)] {
        assert_eq!(answer(key.clone()).status, 400, "a new question can have the number of an old one: {key}");
    }
    let body = json!({"id": item["id"], "key": "other", "option": "blue", "text": ""}).to_string();
    assert_eq!(phones.call(&cookie, "POST", "/api/answer", &body).status, 400, "the page at /inbox sends to this address");
    let accepted = answer(item["key"].clone());
    assert_eq!(accepted.status, 204, "{}", accepted.text());
    let done = finish(asking, 15);
    assert!(done.code == EXIT_OK && done.stdout.contains("blue"), "{done:?}");
}

fn a_phone_answers_a_task() {
    let phones = Phones::new();
    let cookie = phones.add("pocket");
    let desk = &phones.service.desk;
    desk.ok(&["task", "add", "Refunds", "--status", "waiting", "--waits", "me", "--choice", "Card", "--choice", "Credit"]);
    let task = || phones.get(&cookie, "/api/works/build-with-ai/1").json();
    let body = json!({"work": "build-with-ai", "task": 1, "question": task()["question"], "option": "Card", "text": ""}).to_string();
    let accepted = phones.call(&cookie, "POST", "/api/task-answer", &body);
    assert_eq!(accepted.status, 204, "{}", accepted.text());
    assert_eq!((&task()["group"], &task()["answer"]["option"]), (&json!("answered"), &json!("Card")));
    assert_ne!(phones.call(&cookie, "POST", "/api/task-answer", &body.replace("Card", "Credit")).status, 204);
    assert_eq!(task()["answer"]["option"], json!("Card"), "the first answer stays");
    assert!(read_entries(&desk.root().join(".git").join(LEDGER_NAME)).is_empty(), "an answer approves nothing");
}

fn a_phone_asks_for_programs() {
    let phones = Phones::new();
    let cookie = phones.add("pocket");
    for (action, body) in [("stop", r#"{"id":"none","force":false}"#), ("keep", r#"{"id":"none","keep":true}"#)] {
        let path = format!("/api/running/{action}");
        let known = phones.call(&cookie, "POST", &path, body);
        assert!(known.status != 403 && known.status != 204, "the request came through: {} {}", known.status, known.text());
        assert_eq!(phones.call(&cookie, "POST", &path, "{}").status, 400, "{action}");
    }
}

/// A review whose agent takes questions, and the agent that waits for one.
fn review_that_takes_questions(phones: &Phones, cookie: &str) -> (Child, Child, String) {
    let desk = &phones.service.desk;
    let plan = desk.tmp.path().join("plans/plan.md");
    write(&plan, "# Plan\n\nSell cups.\n");
    let folder = desk.tmp.path().join("recovery");
    let started = |args: &[&str]| spawn(desk.command(args).env(INBOX_ENV, "1").env(NO_BROWSER_ENV, "1").env(REVIEWER_ENV, "html"));
    let folder = folder.to_str().unwrap();
    let review = started(&["review-doc", "--criterion", "clear", "--doc", plan.to_str().unwrap(), "--recovery-dir", folder]);
    let agent = started(&["answer", "--recovery-dir", folder]);
    let key = phones.service.sign_in();
    let path = wait_for(10.0, "the review", || {
        phones.service.get("/inbox/api/items", Some(&key)).json()["items"][0]["url"].as_str().map(str::to_string)
    });
    wait_for(10.0, "the agent", || (questions(phones, cookie, &path)["listens"] == json!(true)).then_some(()));
    (review, agent, path)
}

fn questions(phones: &Phones, cookie: &str, path: &str) -> Value {
    phones.get(cookie, &format!("{path}api/questions")).json()
}

fn a_phone_asks_about_a_review() {
    let phones = Phones::new();
    let cookie = phones.add("pocket");
    let (review, agent, path) = review_that_takes_questions(&phones, &cookie);
    let state = || questions(&phones, &cookie, &path);

    let ask = json!({"id": "a", "text": "Which cups?", "about": {"scope": "review"}}).to_string();
    let address = format!("{path}api/ask");
    let sent_twice = phones.call(&cookie, "POST", &address, &ask);
    assert_eq!(sent_twice.status, 200, "{}", sent_twice.text());
    let sent = phones.call(&cookie, "POST", &address, &ask);
    assert_eq!(sent.status, 200, "{}", sent.text());
    let heard = finish(agent, 15);
    assert_eq!(heard.json()["question"]["text"], json!("Which cups?"), "{heard:?}");
    assert_eq!(state()["questions"].as_array().unwrap().len(), 1, "a page that got no answer sends the same question again");
    assert_eq!(phones.call(&cookie, "POST", &format!("{path}api/take-back"), r#"{"number":1}"#).status, 200);
    assert_eq!(state()["questions"], json!([]));
    stop(review);
    wait_for(10.0, "the end", || (state()["ended"] == json!("stopped")).then_some(()));
}

fn a_phone_removed_while_it_waits_for_an_answer_gets_none() {
    let phones = Phones::new();
    let cookie = phones.add("lost");
    let (review, agent, path) = review_that_takes_questions(&phones, &cookie);
    let seen = questions(&phones, &cookie, &path)["revision"].to_string();
    let headers = [("Host", phones.host.as_str()), ("Tailscale-User-Login", "ada@example.com"), ("Cookie", &cookie)];
    let answer = phones.call_slowly(&headers, "GET", &format!("{path}api/questions?seen={seen}"), "", || {
        remove_during_the_request(&phones, "lost");
        let computer = &phones.service;
        let ask = json!({"id": "a", "text": "Which cups?", "about": {"scope": "review"}}).to_string();
        assert_eq!(computer.call("POST", &computer.host(), &format!("{path}api/ask"), None, &[], &ask).status, 200);
    });
    assert!(answer.status == 401 && !answer.text().contains("cups"), "{}", answer.text());
    finish(agent, 15);
    stop(review);
}
