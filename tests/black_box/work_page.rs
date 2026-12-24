use std::path::Path;
use std::time::{Duration, Instant};

use crate::support::*;
use crate::work::Desk;

pub const TESTS: &[(&str, fn())] = &[
    ("open_prints_the_address_of_the_page", open_prints_the_address_of_the_page),
    ("open_without_any_work_creates_no_work", open_without_any_work_creates_no_work),
    ("open_refuses_arguments", open_refuses_arguments),
    ("open_adds_no_second_tab_while_the_page_is_open", open_adds_no_second_tab_while_the_page_is_open),
    ("each_task_is_in_the_group_that_says_who_acts", each_task_is_in_the_group_that_says_who_acts),
    ("the_page_gets_the_goal_and_the_state_of_each_work", the_page_gets_the_goal_and_the_state_of_each_work),
    ("a_damaged_file_does_not_hide_the_other_tasks", a_damaged_file_does_not_hide_the_other_tasks),
    ("a_task_shows_its_sketch_and_files", a_task_shows_its_sketch_and_files),
    ("an_unknown_task_is_not_found", an_unknown_task_is_not_found),
    ("a_sketch_is_approved_only_for_its_own_exact_text", a_sketch_is_approved_only_for_its_own_exact_text),
    ("a_used_approval_still_counts_and_an_unapproved_use_does_not", a_used_approval_still_counts_and_an_unapproved_use_does_not),
    ("a_file_cannot_reach_the_inbox", a_file_cannot_reach_the_inbox),
    ("a_file_name_cannot_leave_the_task", a_file_name_cannot_leave_the_task),
    ("the_page_does_not_wait_for_a_writer", the_page_does_not_wait_for_a_writer),
    ("a_page_in_use_keeps_the_service", a_page_in_use_keeps_the_service),
    ("waiting_questions_are_counted", waiting_questions_are_counted),
];

struct Page {
    desk: Desk,
    url: String,
}

impl Page {
    fn new() -> Self {
        Self::open(Desk::new(), &[])
    }

    fn open(desk: Desk, env: &[(&str, &str)]) -> Self {
        let mut page = Self { desk, url: String::new() };
        let mut command = page.desk.command(&["open"]);
        let done = run(command.env(NO_BROWSER_ENV, "1").envs(env.iter().copied()));
        assert_eq!(done.code, EXIT_OK, "{done:?}");
        page.url = done.json()["url"].as_str().expect("a url").to_string();
        page
    }

    fn base(&self) -> &str {
        self.url.strip_suffix("work/").expect("the page is under the inbox")
    }

    fn host(&self) -> String {
        format!("http://{}", split_url(&self.url).0)
    }

    fn get(&self, path: &str) -> Response {
        get(&format!("{}{path}", self.base()))
    }

    fn works(&self) -> Value {
        let response = self.get("api/works");
        assert_eq!(response.status, 200, "{}", response.text());
        response.json()
    }

    fn task(&self, id: usize) -> Value {
        let response = self.get(&format!("api/works/build-with-ai/{id}"));
        assert_eq!(response.status, 200, "{}", response.text());
        response.json()
    }

    fn approved(&self, id: usize) -> bool {
        let task = self.task(id);
        !task["sketch"]["approved"].is_null()
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        let _ = run(&mut self.desk.command(&["serve", "--stop"]));
    }
}

fn open_prints_the_address_of_the_page() {
    let page = Page::new();
    let response = get(&page.url);
    assert_eq!(response.status, 200);
    let policy = response.header("Content-Security-Policy").expect("a policy").to_string();
    assert!(policy.contains("default-src 'none'") && policy.contains("img-src 'self'"), "{policy}");
    let script = policy.split("; ").find(|part| part.starts_with("script-src")).expect("a script policy");
    let nonce = script.strip_prefix("script-src 'nonce-").and_then(|n| n.strip_suffix('\'')).expect("only a nonce");
    let text = response.text();
    assert_eq!(text.matches("<script").count(), text.matches(&format!("<script nonce=\"{nonce}\"")).count());
    assert!(!get(&page.url).text().contains(nonce), "each answer has its own nonce");
    assert!(!text.contains("mermaid.min.js"), "a diagram of an agent is drawn only in the sandboxed frame");
    let frame = get(&format!("{}/senpai-diagram/", page.host()));
    let sandbox = frame.header("Content-Security-Policy").expect("a policy");
    assert!(sandbox.contains("sandbox allow-scripts;") && !sandbox.contains("connect-src") && !sandbox.contains("script-src 'unsafe"), "{sandbox}");
    assert!(!text.contains("__SENPAI_"), "every placeholder is filled");
    for name in ["vendor/markdown-it.min.js", "font/allo-latin-var.woff2"] {
        assert!(text.contains(name), "the page loads {name}");
        assert_eq!(page.get(name).status, 200, "{name}");
    }
    assert_eq!(page.get("vendor/missing.js").status, 404);
    page.desk.ok(&["task", "add", "Draw it"]);
    for path in ["api/works", "api/works/build-with-ai/1"] {
        assert_eq!(page.get(path).json()["waiting"], json!(0), "the menu shows the inbox on {path}");
    }
    for path in ["/work/", "/wrong/work/", "/wrong/api/works", "/wrong/vendor/mermaid.min.js"] {
        assert_eq!(get(&format!("{}{path}", page.host())).status, 404, "{path}");
    }
    for path in ["work/", "api/works", "api/works/build-with-ai/1"] {
        assert_eq!(post(&format!("{}{path}", page.base()), &json!({})).status, 404, "{path} only reads");
    }
    assert_eq!(page.desk.ok(&["inbox", "--json"])["inbox"], json!(page.base()), "one service has both pages");
}

fn open_without_any_work_creates_no_work() {
    let desk = Desk::new();
    std::fs::remove_dir_all(desk.root()).unwrap();
    let page = Page::open(desk, &[]);
    assert_eq!(page.works(), json!({"works": [], "agents": [], "waiting": 0}));
    assert!(!page.desk.root().exists());
}

fn open_adds_no_second_tab_while_the_page_is_open() {
    let page = Page::new();
    let bin = page.desk.tmp.path().join("bin");
    let tabs = page.desk.tmp.path().join("tabs");
    std::fs::create_dir(&bin).unwrap();
    for opener in ["open", "xdg-open"] {
        script(&bin.join(opener), &format!("#!/bin/sh\necho \"$1\" >> {}\n", shell_quote(&tabs.to_string_lossy())));
    }
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let open = || {
        let done = run(page.desk.command(&["open"]).env(NO_BROWSER_ENV, "0").env("PATH", &path));
        assert_eq!((done.code, &done.json()["url"]), (EXIT_OK, &json!(page.url)), "{done:?}");
        done.stderr
    };
    let count = |expected: usize| {
        wait_for(5.0, "the tabs", || (tabs.exists() && read(&tabs).lines().count() == expected).then_some(()));
    };
    assert_eq!(open(), "");
    count(1);
    assert!(open().contains("already open"), "a tab that still loads counts");
    assert_eq!(page.get("api/closed").status, 204);
    assert_eq!(open(), "");
    count(2);
    assert_eq!(page.get("api/closed").status, 204);
    assert_eq!(page.get("api/open").status, 204);
    assert!(open().contains("already open"), "a tab in the background counts");
    std::thread::sleep(Duration::from_millis(300));
    count(2);
}

fn open_refuses_arguments() {
    let tmp = TempDir::new();
    let home = tmp.path().join("h");
    let call = |args: &[&str]| run(senpai(args).env(HOME_ENV, &home).env(NO_BROWSER_ENV, "1"));
    let help = call(&["open", "--help"]);
    assert_eq!(help.code, EXIT_OK);
    assert!(help.stdout.starts_with("usage: senpai open"), "{help:?}");
    let refused = call(&["open", "extra"]);
    assert_eq!(refused.code, EXIT_ERROR);
    assert!(refused.stderr.contains("usage: senpai open"), "{refused:?}");
    assert!(!home.exists(), "neither starts a service");
}

fn each_task_is_in_the_group_that_says_who_acts() {
    let page = Page::new();
    let add = |args: &[&str]| page.desk.ok(&[&["task", "add"], args].concat());
    add(&["Colors", "--status", "waiting", "--waits", "me", "--note", "Pick one"]);
    add(&["Review", "--status", "waiting", "--waits", "Alex"]);
    add(&["Release", "--status", "waiting", "--waits", "task 2"]);
    add(&["Limits", "--status", "blocked", "--note", "The vendor has an outage"]);
    add(&["Editor", "--status", "doing"]);
    add(&["Docs"]);
    add(&["Themes", "--status", "later"]);
    add(&["Setup", "--status", "done"]);
    let works = page.works();
    let work = &works["works"][0];
    assert_eq!((&work["id"], &work["title"]), (&json!("build-with-ai"), &json!("Build with AI")));
    let tasks = work["tasks"].as_array().expect("tasks");
    let groups: Vec<_> = tasks.iter().map(|t| t["group"].as_str().unwrap()).collect();
    assert_eq!(groups, ["you", "people", "tasks", "blocked", "doing", "todo", "later", "done"]);
    assert_eq!((&tasks[0]["note"], &tasks[1]["waits"]), (&json!("Pick one"), &json!("Alex")));
    assert_eq!(tasks[2]["after"], json!({"id": 2, "name": "Review", "done": false}));
    page.desk.ok(&["task", "set", "2", "--status", "done"]);
    assert_eq!(page.task(3)["after"]["done"], json!(true));
}

fn the_page_gets_the_goal_and_the_state_of_each_work() {
    let page = Page::new();
    page.desk.ok(&["work", "new", "Shop", "--goal", "A buyer can pay"]);
    page.desk.ok(&["work", "park", "shop", "--note", "Waits for a budget"]);
    page.desk.ok(&["work", "close", "build-with-ai", "--outcome", "dropped", "--note", "Too large"]);
    let works = page.works();
    let facts = |id: &str| {
        let work = works["works"].as_array().unwrap().iter().find(|w| w["id"] == json!(id)).unwrap();
        ["goal", "state", "outcome", "note"].map(|key| work[key].clone())
    };
    assert_eq!(facts("shop"), [json!("A buyer can pay"), json!("parked"), Value::Null, json!("Waits for a budget")]);
    assert_eq!(facts("build-with-ai"), [Value::Null, json!("closed"), json!("dropped"), json!("Too large")]);

    page.desk.ok(&["work", "new", "Old"]);
    page.desk.ok(&["task", "add", "One", "--status", "done", "--work", "old"]);
    page.desk.ok(&["work", "new", "Reached", "--goal", "It is live"]);
    page.desk.ok(&["task", "add", "One", "--status", "done", "--work", "reached"]);
    let works = page.works();
    let over: Vec<_> = works["works"].as_array().unwrap().iter().map(|w| (w["id"].as_str().unwrap(), w["over"].as_bool().unwrap())).collect();
    assert_eq!(over, [("build-with-ai", true), ("old", true), ("reached", false), ("shop", false)]);
}

fn a_damaged_file_does_not_hide_the_other_tasks() {
    let page = Page::new();
    page.desk.ok(&["task", "add", "One"]);
    page.desk.ok(&["task", "add", "Two", "--status", "waiting", "--waits", "task 1"]);
    write(&page.desk.file("tasks/1.yaml"), "name: One\n");
    write(&page.desk.root().join("broken/work.yaml"), "label: x\n");
    let works = page.works();
    let list = works["works"].as_array().unwrap();
    assert_eq!(list.len(), 2, "{works}");
    let tasks = &list.iter().find(|w| w["id"] == "build-with-ai").unwrap()["tasks"];
    assert_eq!((&tasks[0]["group"], &tasks[1]["name"]), (&json!("damaged"), &json!("Two")));
    assert!(tasks[0]["note"].as_str().unwrap().contains("status is missing"), "{tasks}");
    let broken = list.iter().find(|w| w["id"] == "broken").unwrap();
    assert!(broken["error"].as_str().unwrap().contains("title is missing"), "{broken}");
}

fn a_task_shows_its_sketch_and_files() {
    let page = Page::new();
    page.desk.ok(&["task", "add", "One", "--status", "doing", "--next", "Draw it"]);
    let bare = page.task(1);
    assert_eq!(bare["next"], json!("Draw it"));
    assert_eq!((&bare["sketch"], &bare["files"]), (&Value::Null, &json!([])));
    assert_eq!(bare["work"], json!({"id": "build-with-ai", "title": "Build with AI"}));

    let text = "```mermaid\nflowchart LR\n A --> B\n```\n";
    page.desk.sketch(1, text);
    std::fs::write(page.desk.tmp.path().join("after 100% é.png"), b"image").unwrap();
    page.desk.ok(&["task", "attach", "1", "after 100% é.png"]);
    let task = page.task(1);
    assert_eq!((&task["sketch"]["text"], &task["sketch"]["long"]), (&json!(text), &json!(false)));
    assert!(task["sketch"]["saved"].as_u64().unwrap() > 1_700_000_000, "{task}");
    let file = &task["files"][0];
    assert_eq!((&file["name"], &file["image"]), (&json!("after 100% é.png"), &json!(true)));
    let served = get(&format!("{}{}", page.host(), file["url"].as_str().unwrap()));
    assert_eq!((served.status, served.header("Content-Type"), served.body.as_slice()), (200, Some("image/png"), b"image".as_slice()));

    page.desk.sketch(1, &"line\n".repeat(61));
    assert_eq!(page.task(1)["sketch"]["long"], json!(true));
}

fn an_unknown_task_is_not_found() {
    let page = Page::new();
    page.desk.ok(&["task", "add", "One"]);
    for path in ["build-with-ai/2", "build-with-ai/01", "build-with-ai/x", "other/1", "../1", "%2e%2e/1", ".git/1", "build-with-ai/1/more"] {
        assert_eq!(page.get(&format!("api/works/{path}")).status, 404, "{path}");
    }
}

fn a_sketch_is_approved_only_for_its_own_exact_text() {
    let page = Page::new();
    let desk = &page.desk;
    for (task, name) in [(1, "One"), (2, "Two")] {
        desk.ok(&["task", "add", name]);
        desk.sketch(task, "first\n");
    }
    assert!(!page.approved(1));
    assert_eq!(desk.document("review-doc", 1), EXIT_OK);
    assert!(page.approved(1) && !page.approved(2));
    assert_eq!(desk.document("review-doc", 2), EXIT_OK);
    desk.ok(&["task", "set", "1", "--status", "doing"]);
    assert!(page.approved(1) && page.approved(2), "a review of another sketch and a new status keep the label");

    desk.sketch(1, "second\n");
    assert!(!page.approved(1) && page.approved(2));
    desk.sketch(1, "first\n");
    assert!(page.approved(1), "the approved text is back");

    let sketch = desk.file("sketches/1.md");
    let mut failed = desk.command(&["review-doc", "--criterion", "Sketch", "--doc", sketch.to_str().unwrap()]);
    assert_eq!(run(failed.env(REVIEWER_ENV, "/usr/bin/false")).code, EXIT_ERROR);
    assert!(!page.approved(1), "a new review ends the old approval");
}

fn a_used_approval_still_counts_and_an_unapproved_use_does_not() {
    let page = Page::new();
    let desk = &page.desk;
    for (task, name) in [(1, "One"), (2, "Two")] {
        desk.ok(&["task", "add", name]);
        desk.sketch(task, "first\n");
    }
    assert_eq!(desk.document("review-doc", 1), EXIT_OK);
    assert_eq!(desk.document("consume-doc", 1), EXIT_OK);
    assert_eq!(desk.document("consume-doc", 2), EXIT_OK);
    assert!(page.approved(1));
    assert!(!page.approved(2), "nobody approved this sketch");
}

fn a_file_cannot_reach_the_inbox() {
    let page = Page::new();
    page.desk.ok(&["task", "add", "One"]);
    for name in ["mockup.HTML", "drawing.svg", "notes.md", "data.bin"] {
        write(&page.desk.tmp.path().join(name), "<script>1</script>");
    }
    page.desk.ok(&["task", "attach", "1", "mockup.HTML", "drawing.svg", "notes.md", "data.bin"]);
    let token = split_url(page.base()).1.trim_matches('/').to_string();
    let files = page.task(1)["files"].as_array().unwrap().clone();
    let expected = [
        ("data.bin", "application/octet-stream"),
        ("drawing.svg", "image/svg+xml"),
        ("mockup.HTML", "text/html; charset=utf-8"),
        ("notes.md", "text/plain; charset=utf-8"),
    ];
    assert_eq!(files.len(), expected.len());
    for (name, kind) in expected {
        let url = files.iter().find(|f| f["name"] == name).unwrap()["url"].as_str().unwrap();
        assert!(!url.contains(&token), "a script in the file can read its own address");
        let served = get(&format!("{}{url}", page.host()));
        assert_eq!((served.status, served.header("Content-Type")), (200, Some(kind)), "{name}");
        let policy = served.header("Content-Security-Policy").unwrap();
        assert!(policy.contains("sandbox allow-scripts") && !policy.contains("allow-same-origin"), "{policy}");
        assert!(policy.contains("default-src 'none'") && !policy.contains("connect-src"), "{policy}");
        assert_eq!(served.header("X-Content-Type-Options"), Some("nosniff"));
        let file_token = url.split('/').nth(1).unwrap();
        for path in ["", "work/", "api/items", "api/works", "api/works/build-with-ai/1"] {
            assert_eq!(get(&format!("{}/{file_token}/{path}", page.host())).status, 404, "{path}");
        }
        assert_eq!(page.get(&format!("build-with-ai/1/{name}")).status, 404);
    }
}

fn a_file_name_cannot_leave_the_task() {
    let page = Page::new();
    page.desk.ok(&["task", "add", "One"]);
    write(&page.desk.tmp.path().join("a.txt"), "a");
    page.desk.ok(&["task", "attach", "1", "a.txt"]);
    write(&page.desk.file("files/1/.hidden"), "x");
    let task = page.task(1);
    let url = task["files"][0]["url"].as_str().unwrap();
    let folder = format!("{}{}", page.host(), url.strip_suffix("a.txt").unwrap());
    assert_eq!(get(&format!("{folder}a.txt")).status, 200);
    for name in ["", "..", "../1/a.txt", "..%2f1%2fa.txt", "%2e%2e%2f%2e%2e%2fwork.yaml", ".hidden", "b.txt", "a.txt/more", "%ff", "%"] {
        assert_eq!(get(&format!("{folder}{name}")).status, 404, "{name:?}");
    }
    assert_eq!(post(&format!("{folder}a.txt"), &json!({})).status, 404);
}

fn the_page_does_not_wait_for_a_writer() {
    let page = Page::new();
    page.desk.ok(&["task", "add", "One"]);
    let lock = std::fs::File::options().write(true).open(page.desk.home().join("work.lock")).unwrap();
    lock.lock().unwrap();
    let start = Instant::now();
    assert_eq!(page.works()["works"][0]["tasks"][0]["name"], json!("One"));
    assert_eq!(page.task(1)["name"], json!("One"));
    assert!(start.elapsed() < Duration::from_secs(5));
}

fn a_page_in_use_keeps_the_service() {
    let page = Page::open(Desk::new(), &[(SERVE_IDLE_ENV, "2")]);
    let socket = page.desk.home().join("senpai.sock");
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5) {
        page.works();
        std::thread::sleep(Duration::from_millis(200));
    }
    let gone = |path: &Path| (!path.exists()).then_some(());
    wait_for(10.0, "the unused service to exit", || gone(&socket));
}

fn waiting_questions_are_counted() {
    let page = Page::new();
    let mut ask = spawn(page.desk.command(&["ask", "--question", "Which port?"]).env(NO_BROWSER_ENV, "1"));
    wait_for(10.0, "the question", || (page.works()["waiting"] == 1).then_some(()));
    let _ = ask.kill();
    let _ = ask.wait();
}
