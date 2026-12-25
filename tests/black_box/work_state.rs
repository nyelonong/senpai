use crate::address::ActivatedService;
use crate::phone::Phones;
use crate::phone_acts::OTHER_PAGE;
use crate::support::*;
use crate::work::Desk;

pub const TESTS: &[(&str, fn())] = &[
    ("the_log_keeps_each_reason", the_log_keeps_each_reason),
    ("a_change_that_was_not_saved_leaves_no_entry", a_change_that_was_not_saved_leaves_no_entry),
    ("a_damaged_config_stops_only_what_needs_it", a_damaged_config_stops_only_what_needs_it),
    ("the_page_follows_the_rules_of_the_command", the_page_follows_the_rules_of_the_command),
    ("a_full_limit_parks_one_and_resumes_the_other_or_changes_nothing", a_full_limit_parks_one_and_resumes_the_other_or_changes_nothing),
    ("changes_at_once_never_pass_the_limit", changes_at_once_never_pass_the_limit),
    ("a_work_that_changed_in_the_meantime_is_not_overwritten", a_work_that_changed_in_the_meantime_is_not_overwritten),
    ("a_late_copy_of_a_change_does_not_act_again", a_late_copy_of_a_change_does_not_act_again),
    ("a_change_that_is_not_understood_changes_nothing", a_change_that_is_not_understood_changes_nothing),
    ("the_page_learns_that_a_change_was_not_saved", the_page_learns_that_a_change_was_not_saved),
    ("the_page_gets_the_rules_of_the_config_and_the_closing_answers", the_page_gets_the_rules_of_the_config_and_the_closing_answers),
    ("only_a_signed_in_browser_at_the_fixed_address_changes_a_work", only_a_signed_in_browser_at_the_fixed_address_changes_a_work),
    ("a_phone_changes_a_work_only_from_its_own_page", a_phone_changes_a_work_only_from_its_own_page),
];

fn log(desk: &Desk, id: &str) -> Vec<String> {
    let path = desk.root().join(id).join("log.jsonl");
    let entries = if path.exists() { read_entries(&path) } else { Vec::new() };
    entries.iter().map(|entry| entry["text"].as_str().unwrap().to_string()).collect()
}

fn set_mode(path: &std::path::Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

fn the_log_keeps_each_reason() {
    let desk = Desk::new();
    let id = "build-with-ai";
    desk.ok(&["work", "park", id, "--note", "Waits for the bank"]);
    desk.ok(&["work", "park", id, "--note", "Holiday"]);
    desk.ok(&["work", "resume", id]);
    desk.ok(&["work", "close", id, "--outcome", "dropped", "--note", "Too large"]);
    desk.ok(&["work", "resume", id]);
    desk.ok(&["work", "close", id, "--outcome", "done"]);
    desk.ok(&["work", "resume", id]);
    let expected = [
        "Parked: Waits for the bank",
        "Parked: Holiday",
        "Resumed; it was parked: Holiday",
        "Closed as dropped: Too large",
        "Reopened; it was closed as dropped: Too large",
        "Closed as done",
        "Reopened; it was closed as done",
    ];
    assert_eq!(log(&desk, id), expected);
    assert_eq!(read(&desk.file("work.yaml")), "title: \"Build with AI\"\n");
}

fn a_change_that_was_not_saved_leaves_no_entry() {
    let desk = Desk::new();
    let id = "build-with-ai";
    desk.ok(&["work", "log", "Started"]);
    let before = read(&desk.file("work.yaml"));
    set_mode(&desk.root().join(id), 0o500);
    desk.refused(&["work", "park", id, "--note", "Holiday"], "nothing is changed");
    set_mode(&desk.root().join(id), 0o700);
    set_mode(&desk.file("log.jsonl"), 0o400);
    desk.refused(&["work", "park", id, "--note", "Holiday"], "nothing is changed");
    set_mode(&desk.file("log.jsonl"), 0o600);
    assert_eq!((log(&desk, id), read(&desk.file("work.yaml"))), (vec!["Started".to_string()], before));
    let left = std::fs::read_dir(desk.root().join(id)).unwrap().map(|file| file.unwrap().file_name().into_string().unwrap());
    assert_eq!(left.filter(|name| name.starts_with('.')).count(), 0);
}

fn a_damaged_config_stops_only_what_needs_it() {
    let desk = Desk::new();
    desk.configure("work:\n  max_active: none\n");
    desk.ok(&["work", "park", "build-with-ai", "--note", "Holiday"]);
    desk.refused(&["work", "resume", "build-with-ai"], "max_active");
    desk.refused(&["work", "close", "build-with-ai", "--outcome", "done"], "max_active");
}

const ID: &str = "build-with-ai";

struct Page {
    service: ActivatedService,
    key: String,
}

impl Page {
    fn new() -> Self {
        let desk = Desk::new();
        desk.configure("");
        let service = ActivatedService::at(desk, None);
        let key = service.sign_in();
        Self { service, key }
    }

    fn desk(&self) -> &Desk {
        &self.service.desk
    }

    fn send(&self, body: &Value) -> Response {
        self.service.call("POST", &self.service.host(), "/api/work-state", Some(&self.key), &[], &body.to_string())
    }

    fn ok(&self, body: Value) {
        let answer = self.send(&body);
        assert_eq!(answer.status, 204, "{body}: {}", answer.text());
    }

    fn refused(&self, body: Value, status: u16) -> Value {
        let before = self.desk().snapshot();
        let answer = self.send(&body);
        assert_eq!(answer.status, status, "{body}: {}", answer.text());
        assert_eq!(self.desk().snapshot(), before, "{body} changed something");
        answer.json()
    }

    fn state(&self, id: &str) -> String {
        self.desk().work(id)["state"].as_str().unwrap().to_string()
    }
}

fn park(id: &str) -> Value {
    json!({"work": id, "from": "active", "to": "parked", "note": "Waits for somebody: the bank"})
}

fn the_page_follows_the_rules_of_the_command() {
    let page = Page::new();
    let desk = page.desk();
    desk.ok(&["task", "add", "Refunds", "--status", "waiting", "--waits", "me"]);
    let question = page.service.get("/api/works/build-with-ai/1", Some(&page.key)).json()["question"].clone();
    let finish = json!({"work": ID, "from": "active", "to": "done", "answers": []});
    let drop = json!({"work": ID, "from": "active", "to": "dropped", "note": "Too large", "answers": []});
    assert_eq!(page.refused(finish.clone(), 409)["reason"], json!("open"));
    let answer = json!({"work": ID, "task": 1, "question": question, "text": "By card"}).to_string();
    assert_eq!(page.service.call("POST", &page.service.host(), "/api/task-answer", Some(&page.key), &[], &answer).status, 204);
    assert_eq!(page.refused(drop.clone(), 409)["reason"], json!("unread"));
    let by_hand = desk.file("tasks/1.yaml");
    let waiting = read(&by_hand);
    let done = waiting.lines().filter(|line| !line.starts_with("waits:")).map(|line| if line.starts_with("status:") { "status: done\n".into() } else { format!("{line}\n") });
    write(&by_hand, &done.collect::<String>());
    assert_eq!(page.refused(finish.clone(), 409)["reason"], json!("unread"));
    write(&by_hand, &waiting);
    let mut no_reason = drop.clone();
    no_reason["note"] = json!(" ");
    page.refused(no_reason, 400);
    page.ok(park(ID));
    assert_eq!((page.state(ID), &desk.work(ID)["note"]), ("parked".into(), &json!("Waits for somebody: the bank")));
    page.ok(json!({"work": ID, "from": "parked", "to": "active"}));
    desk.ok(&["task", "wait", "1"]);
    assert_eq!(page.refused(finish.clone(), 409)["reason"], json!("open"));
    desk.ok(&["task", "set", "1", "--status", "later"]);

    desk.configure("work:\n  close_questions:\n    - What still runs?\n");
    assert_eq!(page.refused(finish.clone(), 409)["reason"], json!("questions"));
    let answered = |body: &Value, question: &str, answer: &str| { let mut body = body.clone(); body["answers"] = json!([[question, answer]]); body };
    assert_eq!(page.refused(answered(&finish, "What did it cost?", "Nothing"), 409)["reason"], json!("questions"));
    assert!(page.refused(answered(&finish, "What still runs?", " "), 500)["error"].as_str().unwrap().contains("empty"));
    page.ok(answered(&finish, "What still runs?", "Nothing"));
    assert_eq!(desk.work(ID)["outcome"], json!("done"));
    page.ok(json!({"work": ID, "from": "closed", "to": "active"}));
    page.ok(answered(&drop, "What still runs?", "The mail"));
    assert_eq!((&desk.work(ID)["outcome"], &desk.work(ID)["note"]), (&json!("dropped"), &json!("Too large")));
    let entries = read_entries(&desk.file("log.jsonl"));
    let last = entries.last().unwrap();
    assert_eq!((&last["text"], &last["answers"]), (&json!("Closed as dropped: Too large"), &json!([{"question": "What still runs?", "answer": "The mail"}])));
}

fn a_full_limit_parks_one_and_resumes_the_other_or_changes_nothing() {
    let page = Page::new();
    let desk = page.desk();
    desk.ok(&["work", "park", ID, "--note", "Holiday"]);
    desk.ok(&["work", "new", "Shop"]);
    desk.ok(&["work", "new", "Stock"]);
    desk.configure("work:\n  max_active: 2\n");
    let resume = json!({"work": ID, "from": "parked", "to": "active"});
    let full = page.refused(resume.clone(), 409);
    assert_eq!((&full["limit"], &full["active"]), (&json!(2), &json!(["shop", "stock"])));
    let swap = |first: Value| json!({"work": ID, "from": "parked", "to": "active", "first": first});
    page.refused(swap(json!({"work": "shop", "note": " "})), 400);
    page.refused(swap(json!({"work": ID, "note": "Other work first"})), 409);
    page.refused(swap(json!({"work": "no-such-work", "note": "Other work first"})), 500);

    set_mode(&desk.root().join(ID), 0o500);
    let failed = page.refused(swap(json!({"work": "shop", "note": "Other work first"})), 500);
    set_mode(&desk.root().join(ID), 0o700);
    assert!(failed["error"].as_str().unwrap().starts_with("Nothing is changed"), "{failed}");
    let shop = || (page.state("shop"), page.state(ID), log(desk, "shop"), log(desk, ID).len());
    assert_eq!(shop(), ("active".into(), "parked".into(), vec![], 1));
    set_mode(&desk.file("log.jsonl"), 0o400);
    page.refused(swap(json!({"work": "shop", "note": "Other work first"})), 500);
    set_mode(&desk.file("log.jsonl"), 0o600);
    assert_eq!(shop(), ("active".into(), "parked".into(), vec![], 1));
    #[cfg(target_os = "macos")]
    {
        let lock = |flag: &str| assert!(std::process::Command::new("chflags").arg(flag).arg(desk.file("work.yaml")).status().unwrap().success());
        lock("uchg");
        let failed = page.send(&swap(json!({"work": "shop", "note": "Other work first"})));
        lock("nouchg");
        assert!(failed.status == 500 && failed.text().contains("Nothing is changed"), "{}", failed.text());
        assert_eq!(shop(), ("active".into(), "parked".into(), vec![], 1), "the first one is active again");
    }

    page.ok(swap(json!({"work": "shop", "note": "Other work first"})));
    assert_eq!((page.state("shop"), page.state(ID), page.state("stock")), ("parked".into(), "active".into(), "active".into()));
    assert_eq!(desk.work("shop")["note"], json!("Other work first"));
    assert_eq!(log(desk, "shop"), ["Parked: Other work first"]);
    let count: usize = git(&desk.root(), &["rev-list", "--count", "HEAD"]).trim().parse().unwrap();
    page.ok(json!({"work": "shop", "from": "parked", "to": "active", "first": {"work": "stock", "note": "Other work first"}}));
    assert_eq!(git(&desk.root(), &["rev-list", "--count", "HEAD"]).trim().parse::<usize>().unwrap(), count + 1, "both are one step of the history");
}

fn changes_at_once_never_pass_the_limit() {
    let page = Page::new();
    let desk = page.desk();
    let ids: Vec<String> = (1..=6).map(|n| format!("shop-{n}")).collect();
    for id in &ids {
        desk.ok(&["work", "new", id]);
        desk.ok(&["work", "park", id, "--note", "Later"]);
    }
    desk.configure("work:\n  max_active: 3\n");
    let commands: Vec<_> = ids[..3].iter().map(|id| spawn(&mut desk.command(&["work", "resume", id]))).collect();
    let sent: Vec<u16> = std::thread::scope(|scope| {
        let page = &page;
        let threads: Vec<_> = ids[3..].iter().map(|id| scope.spawn(move || page.send(&json!({"work": id, "from": "parked", "to": "active"})).status)).collect();
        threads.into_iter().map(|thread| thread.join().unwrap()).collect()
    });
    let made = commands.into_iter().map(|child| finish(child, 60)).filter(|done| done.code == EXIT_OK).count();
    assert_eq!(made + sent.iter().filter(|status| **status == 204).count(), 2, "{sent:?}");
    let list = desk.ok(&["work", "list", "--json"]);
    assert_eq!(list["works"].as_array().unwrap().iter().filter(|work| work["state"] == json!("active")).count(), 3);
}

fn a_work_that_changed_in_the_meantime_is_not_overwritten() {
    let page = Page::new();
    let desk = page.desk();
    desk.ok(&["work", "park", ID, "--note", "The bank answers in May"]);
    let refused = page.refused(park(ID), 409);
    assert!(refused["error"].as_str().unwrap().contains("parked now"), "{refused}");
    assert_eq!(desk.work(ID)["note"], json!("The bank answers in May"));
    desk.ok(&["work", "close", ID, "--outcome", "done"]);
    assert!(page.refused(json!({"work": ID, "from": "parked", "to": "active"}), 409)["error"].as_str().unwrap().contains("closed now"));
}

fn a_late_copy_of_a_change_does_not_act_again() {
    let page = Page::new();
    let desk = page.desk();
    desk.ok(&["work", "new", "Shop"]);
    let since = |id: &str| {
        let works = page.service.get("/api/works", Some(&page.key)).json()["works"].clone();
        works.as_array().unwrap().iter().find(|work| work["id"] == json!(id)).expect("the work")["since"].clone()
    };
    let with_since = |mut body: Value, since: Value| { body["since"] = since; body };
    assert_eq!(since(ID), Value::Null);

    let first_park = with_since(park(ID), since(ID));
    page.ok(first_park.clone());
    let resume = with_since(json!({"work": ID, "from": "parked", "to": "active"}), since(ID));
    page.ok(resume.clone());
    let refused = page.refused(first_park, 409);
    assert_eq!(refused["reason"], json!("moved"));

    let second_park = with_since(park(ID), since(ID));
    desk.ok(&["work", "log", "The bank called"]);
    page.ok(second_park);
    page.refused(resume, 409);

    let swap = json!({"work": ID, "from": "parked", "since": since(ID), "to": "active", "first": {"work": "shop", "since": since("shop"), "note": "Other work first"}});
    page.ok(swap.clone());
    page.ok(with_since(park(ID), since(ID)));
    page.ok(json!({"work": "shop", "from": "parked", "since": since("shop"), "to": "active"}));
    page.refused(swap.clone(), 409);
    let mut late_first = swap;
    late_first["since"] = since(ID);
    page.refused(late_first, 409);
}

fn a_change_that_is_not_understood_changes_nothing() {
    let page = Page::new();
    page.refused(json!([]), 400);
    let bad = [
        ("work", json!("../shop")), ("work", json!(7)), ("to", json!("deleted")), ("note", json!("  ")), ("note", json!("two\nlines")), ("since", json!("now")),
        ("note", json!("long ".repeat(50))), ("answers", json!([["What still runs?"]])), ("from", Value::Null),
        ("first", json!({"work": "shop", "note": "Other work first"})),
    ];
    for (key, value) in bad {
        let mut body = park(ID);
        body[key] = value;
        let refused = page.refused(body.clone(), 400);
        assert!(refused["error"].as_str().unwrap().starts_with("Nothing is changed: "), "{body}: {refused}");
    }
    assert_eq!(page.state(ID), "active");
}

fn the_page_learns_that_a_change_was_not_saved() {
    let page = Page::new();
    let desk = page.desk();
    set_mode(&desk.root().join(ID), 0o500);
    let refused = page.refused(park(ID), 500);
    set_mode(&desk.root().join(ID), 0o700);
    assert!(refused["error"].as_str().unwrap().starts_with("Nothing is changed"), "{refused}");
    write(&desk.file("work.yaml"), "title: \"Build with AI\"\nstate: paused\n");
    let damaged = page.send(&park(ID));
    assert!(damaged.status == 500 && damaged.text().contains("work.yaml"), "{}", damaged.text());
    assert!(!desk.file("log.jsonl").exists());
}

fn the_page_gets_the_rules_of_the_config_and_the_closing_answers() {
    let page = Page::new();
    let desk = page.desk();
    let data = || page.service.get("/api/works", Some(&page.key)).json();
    assert!(data().get("max_active").is_none() && data().get("close_questions").is_none());
    desk.configure("work:\n  max_active: 3\n  close_questions:\n    - What still runs?\n");
    assert_eq!((&data()["max_active"], &data()["close_questions"]), (&json!(3), &json!(["What still runs?"])));
    assert_eq!(data()["works"][0]["closing"], Value::Null);
    let answers = json!([{"question": "What still runs?", "answer": "The mail"}]);
    desk.ok(&["work", "close", ID, "--outcome", "done", "--answer", "The mail"]);
    assert_eq!(data()["works"][0]["closing"], answers);
    desk.ok(&["work", "log", "Closed as planned, the notes are in the wiki"]);
    desk.ok(&["work", "log", &"A long note. ".repeat(4000)]);
    assert_eq!(data()["works"][0]["closing"], answers);
    desk.ok(&["work", "log", &"A long note. ".repeat(4000)]);
    assert_eq!(data()["works"][0]["closing"], Value::Null, "too far back in the log");
    desk.ok(&["work", "resume", ID]);
    assert_eq!(data()["works"][0]["closing"], Value::Null);
    desk.configure("work:\n  max_active: none\n");
    assert_eq!(data()["works"][0]["state"], json!("active"), "a damaged config hides no work");
}

fn only_a_signed_in_browser_at_the_fixed_address_changes_a_work() {
    let page = Page::new();
    let service = &page.service;
    let body = park(ID).to_string();
    let host = service.host();
    let send = |host: &str, path: &str, key: Option<&str>| service.call("POST", host, path, key, &[("Origin", "http://shop.localhost:3000")], &body).status;
    for path in ["/api/work-state", "/inbox/api/work-state"] {
        assert_eq!((send(&host, path, None), send(&host, path, Some("wrong"))), (401, 401), "{path}");
        for other in ["example.com", &format!("shop.localhost:{}", service.port()), &format!("127.0.0.1:{}", service.port())] {
            assert_eq!(send(other, path, Some(&page.key)), 404, "{other} {path}");
        }
    }
    let asked = service.call("OPTIONS", &host, "/api/work-state", None, &[("Access-Control-Request-Headers", "x-senpai-key")], "");
    assert_eq!(asked.header("Access-Control-Allow-Origin"), None);
    let inbox = page.desk().ok(&["inbox", "--json"])["inbox"].as_str().unwrap().to_string();
    for start in ["", "work/", "inbox/"] {
        assert_eq!(post(&format!("{inbox}{start}api/work-state"), &park(ID)).status, 404, "the address with a token: {start}");
    }
    assert_eq!(service.get("/api/work-state", Some(&page.key)).status, 404);
    assert_eq!(page.state(ID), "active");
}

fn a_phone_changes_a_work_only_from_its_own_page() {
    let phones = Phones::new();
    let cookie = phones.add("pocket");
    let desk = &phones.service.desk;
    let path = "/api/work-state";
    let body = park(ID).to_string();
    let state = || desk.work(ID)["state"].clone();
    let of_phone = [("Host", phones.host.as_str()), ("Tailscale-User-Login", "ada@example.com"), ("Cookie", &cookie)];
    assert_eq!(phones.call_as(&[&of_phone[..], &OTHER_PAGE].concat(), "POST", path, &body).status, 401);
    assert_eq!(state(), json!("active"));
    let accepted = phones.call(&cookie, "POST", path, &body);
    assert_eq!((accepted.status, state()), (204, json!("parked")), "{}", accepted.text());
    let again = phones.call(&cookie, "POST", path, &body);
    assert_eq!((again.status, state()), (409, json!("parked")), "{}", again.text());
    let resume = json!({"work": ID, "from": "parked", "to": "active"}).to_string();
    assert_eq!((phones.call(&cookie, "POST", path, &resume).status, state()), (204, json!("active")));
    let closed = json!({"work": ID, "from": "active", "to": "done", "answers": []}).to_string();
    assert_eq!((phones.call(&cookie, "POST", path, &closed).status, state()), (204, json!("closed")));
}
