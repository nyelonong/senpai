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
    ("an_attached_markdown_file_opens_on_the_page", an_attached_markdown_file_opens_on_the_page),
    ("an_unknown_task_is_not_found", an_unknown_task_is_not_found),
    ("a_sketch_is_approved_only_for_its_own_exact_text", a_sketch_is_approved_only_for_its_own_exact_text),
    ("a_used_approval_still_counts_and_an_unapproved_use_does_not", a_used_approval_still_counts_and_an_unapproved_use_does_not),
    ("a_file_cannot_reach_the_inbox", a_file_cannot_reach_the_inbox),
    ("a_file_name_cannot_leave_the_task", a_file_name_cannot_leave_the_task),
    ("the_page_does_not_wait_for_a_writer", the_page_does_not_wait_for_a_writer),
    ("a_page_in_use_keeps_the_service", a_page_in_use_keeps_the_service),
    ("waiting_questions_are_counted", waiting_questions_are_counted),
    ("the_page_gets_the_items_that_wait", the_page_gets_the_items_that_wait),
    ("a_work_folder_that_cannot_be_read_hides_no_item", a_work_folder_that_cannot_be_read_hides_no_item),
    ("an_item_opens_no_tab_beside_the_open_page", an_item_opens_no_tab_beside_the_open_page),
    ("a_page_that_stopped_reporting_is_not_open", a_page_that_stopped_reporting_is_not_open),
    ("a_browser_that_did_not_start_is_not_an_open_page", a_browser_that_did_not_start_is_not_an_open_page),
    ("a_hidden_page_without_a_notification_gets_a_tab", a_hidden_page_without_a_notification_gets_a_tab),
    ("words_in_a_sketch_are_found", words_in_a_sketch_are_found),
    ("documents_come_from_the_folders_of_the_config", documents_come_from_the_folders_of_the_config),
    #[cfg(target_os = "macos")]
    ("a_folder_named_through_the_data_volume_shows_its_documents", a_folder_named_through_the_data_volume_shows_its_documents),
    ("without_folders_there_are_no_documents", without_folders_there_are_no_documents),
    ("a_document_opens_only_from_a_listed_folder", a_document_opens_only_from_a_listed_folder),
    ("a_config_that_cannot_be_read_opens_no_document", a_config_that_cannot_be_read_opens_no_document),
    ("a_search_ranks_the_title_before_a_heading_before_the_text", a_search_ranks_the_title_before_a_heading_before_the_text),
    ("a_search_reads_only_what_a_document_opens", a_search_reads_only_what_a_document_opens),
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
    assert!(page.get("vendor/markdown-it.min.js").gunzipped().starts_with("/*! markdown-it"));
    assert!(get(&format!("{}/senpai-diagram/mermaid.js", page.host())).gunzipped().contains("mermaid"));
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
    assert_eq!(page.works(), json!({"works": [], "agents": [], "waiting": 0, "items": []}));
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
    assert_eq!(page.get("api/works?page=hidden").status, 200);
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

fn an_attached_markdown_file_opens_on_the_page() {
    let page = Page::new();
    page.desk.ok(&["task", "add", "Sell cups"]);
    let text = "# Cups\n\n| Size | Price |\n| --- | --- |\n| Small | 12 |\n\n```mermaid\nflowchart LR\n  A --> B\n```\n";
    let files = page.desk.tmp.path();
    write(&files.join("after 100% é.md"), text);
    write(&files.join("Long.MD"), &"a line of cups\n".repeat(80_000));
    write(&files.join("stock.txt"), "12");
    page.desk.ok(&["task", "attach", "1", "after 100% é.md", "Long.MD", "stock.txt"]);
    let file = |name: &str| page.get(&format!("api/works/build-with-ai/1/{name}"));
    let shown = file("after%20100%25%20%C3%A9.md");
    assert_eq!(shown.status, 200, "{}", shown.text());
    let shown = shown.json();
    assert_eq!((&shown["text"], &shown["name"]), (&json!(text), &json!("after 100% é.md")));
    assert_eq!((&shown["task"], &shown["work"]), (&json!({"id": 1, "name": "Sell cups"}), &json!({"id": "build-with-ai", "title": "Build with AI"})));
    assert_eq!(shown["path"], json!(page.desk.file("files/1/after 100% é.md")));
    assert!(shown["changed"].as_u64().unwrap() > 1_700_000_000, "{shown}");

    let long = file("Long.MD");
    assert!(long.status == 413 && long.text().contains("1 MB"), "{}", long.text());
    for name in ["stock.txt", "missing.md", "..%2f..%2fwork.yaml", "..%2f1%2fLong.MD", "Long.MD/more"] {
        assert_eq!(file(name).status, 404, "{name}");
    }
    let address = "api/works/build-with-ai/1/after%20100%25%20%C3%A9.md";
    assert_eq!(post(&format!("{}{address}", page.base()), &json!({})).status, 404);
    assert_eq!(get(&format!("{}/wrong/{address}", page.host())).status, 404);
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

fn the_page_gets_the_items_that_wait() {
    let page = Page::new();
    let mut ask = spawn(page.desk.command(&["ask", "--question", "Which port?", "--option", "8080"]).env(NO_BROWSER_ENV, "1"));
    let item = wait_for(10.0, "the question", || page.works()["items"].as_array().unwrap().first().cloned());
    assert_eq!((&item["title"], &item["options"]), (&json!("Which port?"), &json!(["8080"])));
    let answer = json!({"id": item["id"], "key": item["key"], "option": "8080", "text": ""});
    assert_eq!(post(&format!("{}api/answer", page.base()), &answer).status, 204);
    assert_eq!(ask.wait().unwrap().code(), Some(EXIT_OK));
    assert_eq!(page.works()["items"], json!([]));
}

fn a_work_folder_that_cannot_be_read_hides_no_item() {
    let page = Page::new();
    let mut ask = spawn(page.desk.command(&["ask", "--question", "Which port?"]).env(NO_BROWSER_ENV, "1"));
    wait_for(10.0, "the question", || (page.works()["waiting"] == 1).then_some(()));
    assert_eq!(page.works().get("error"), None);
    std::fs::remove_dir_all(page.desk.root()).unwrap();
    std::fs::write(page.desk.root(), "not a folder").unwrap();
    let answer = page.works();
    assert_eq!((&answer["items"][0]["title"], &answer["waiting"]), (&json!("Which port?"), &json!(1)));
    assert_eq!((&answer["works"], &answer["agents"]), (&json!([]), &json!([])));
    assert!(answer["error"].as_str().is_some_and(|text| text.contains("work")), "{answer}");
    let _ = ask.kill();
    let _ = ask.wait();
}

struct Screen {
    path: String,
    calls: std::path::PathBuf,
}

impl Screen {
    fn new(desk: &Desk, programs: &[&str], end: &str) -> Self {
        let bin = desk.tmp.path().join("bin");
        let calls = desk.tmp.path().join("calls");
        std::fs::create_dir(&bin).unwrap();
        for program in programs {
            script(&bin.join(program), &format!("#!/bin/sh\necho {program} >> {}\n{end}\n", shell_quote(&calls.to_string_lossy())));
        }
        Self { path: bin.display().to_string(), calls }
    }

    fn tabs(&self) -> usize {
        std::fs::read_to_string(&self.calls).unwrap_or_default().lines().filter(|call| call.ends_with("open")).count()
    }

    fn ask_and_expect(&self, page: &Page, tabs: usize, why: &str) {
        let before = self.tabs();
        let mut ask = spawn(page.desk.command(&["ask", "--question", "Which port?"]).env("PATH", &self.path).env_remove(NO_BROWSER_ENV));
        wait_for(10.0, "the question", || (page.works()["waiting"] == 1).then_some(()));
        wait_for(10.0, why, || (self.tabs() >= before + tabs).then_some(()));
        std::thread::sleep(Duration::from_millis(500));
        let _ = ask.kill();
        let _ = ask.wait();
        wait_for(10.0, "the end of the question", || (page.works()["waiting"] == 0).then_some(()));
        assert_eq!(self.tabs() - before, tabs, "{why}");
    }
}

const SCREEN: &[&str] = &["open", "xdg-open", "osascript"];
const PAST_THE_SHORT_WINDOW: Duration = Duration::from_millis(8500);

fn an_item_opens_no_tab_beside_the_open_page() {
    let desk = Desk::new();
    let screen = Screen::new(&desk, SCREEN, "");
    let page = Page::open(desk, &[("PATH", &screen.path)]);
    for state in ["visible", "review"] {
        assert_eq!(page.get(&format!("api/works?page={state}")).status, 200);
        screen.ask_and_expect(&page, 0, state);
    }
    assert_eq!(page.get("api/closed").status, 204);
    for path in ["api/works", "api/items", "api/works?page=other"] {
        assert_eq!(page.get(path).status, 200);
    }
    screen.ask_and_expect(&page, 1, "a program that only reads is not an open page");
    screen.ask_and_expect(&page, 0, "a tab that still loads counts");
}

fn a_page_that_stopped_reporting_is_not_open() {
    let desk = Desk::new();
    let screen = Screen::new(&desk, SCREEN, "");
    let page = Page::open(desk, &[("PATH", &screen.path)]);
    let open = || run(page.desk.command(&["open"]).env(NO_BROWSER_ENV, "0").env("PATH", &screen.path)).stderr;
    page.get("api/works?page=visible");
    std::thread::sleep(PAST_THE_SHORT_WINDOW);
    screen.ask_and_expect(&page, 1, "a visible page reports every few seconds");
    std::thread::sleep(PAST_THE_SHORT_WINDOW);
    assert_eq!(open(), "", "nor does senpai open count on it");
    page.get("api/works?page=hidden");
    std::thread::sleep(PAST_THE_SHORT_WINDOW);
    assert!(open().contains("already open"), "a hidden page reports about once a minute");
    page.get("api/works?page=review");
    assert_eq!(open(), "", "a review is not the page that senpai open promises");
}

fn a_browser_that_did_not_start_is_not_an_open_page() {
    let desk = Desk::new();
    let screen = Screen::new(&desk, SCREEN, "exit 1");
    let page = Page::open(desk, &[("PATH", &screen.path)]);
    for _ in 0..2 {
        screen.ask_and_expect(&page, 1, "each question tries again");
    }

    let nothing = page.desk.tmp.path().join("nothing");
    let open = || run(page.desk.command(&["open"]).env(NO_BROWSER_ENV, "0").env("PATH", &nothing)).stderr;
    for _ in 0..2 {
        let said = open();
        assert!(said.contains("unable to open a browser") && !said.contains("already open"), "{said}");
    }
}

fn a_hidden_page_without_a_notification_gets_a_tab() {
    let desk = Desk::new();
    let screen = Screen::new(&desk, &["open", "xdg-open"], "");
    let page = Page::open(desk, &[("PATH", &screen.path)]);
    for (state, tabs) in [("visible", 0), ("review", 0), ("hidden", 1)] {
        page.get(&format!("api/works?page={state}"));
        screen.ask_and_expect(&page, tabs, state);
    }
}

fn words_in_a_sketch_are_found() {
    let page = Page::new();
    for (id, name) in [(1, "Price"), (2, "Payment")] {
        page.desk.ok(&["task", "add", name]);
        page.desk.sketch(id, &format!("# {name}\n\nThe shop sells Blue Cups, 50% off.\n"));
    }
    page.desk.sketch(2, "Nothing here.\n");
    let find = |words: &str| page.get(&format!("api/find/{words}")).json()["tasks"].clone();
    let first = json!([{"work": "build-with-ai", "task": 1}]);
    assert_eq!(find("blue%20cups"), first);
    assert_eq!(find("50%25%20OFF"), first);
    assert_eq!((find("green"), find("%20")), (json!([]), json!([])));
    std::fs::write(page.desk.file("sketches/1.md"), b"\xff blue cups").unwrap();
    assert_eq!(find("blue"), first);
    assert_eq!(get(&format!("{}/wrong/api/find/blue", page.host())).status, 404);
    assert_eq!(post(&format!("{}api/find/blue", page.base()), &json!({})).status, 404);
}

struct Shelf {
    page: Page,
}

impl Shelf {
    fn new() -> Self {
        let desk = Desk::new();
        let top = desk.tmp.path();
        write(&top.join("notes/ideas/names.md"), "---\ntags: shop\n---\n\n# Names for a *cup* `shop` #\n");
        write(&top.join("code/shop/docs/refund.md"), "Text before.\n\n# Refund\n");
        write(&top.join("code/till/web/docs/plans/pay.MD"), "\u{feff}# Pay\n");
        desk.configure(&format!("folders: [\"{0}/notes\", \"{0}/code/**/docs\"]\n", top.display()));
        Self { page: Page::open(desk, &[]) }
    }

    fn top(&self) -> &Path {
        self.page.desk.tmp.path()
    }

    fn list(&self) -> Value {
        let answer = self.page.get("api/documents");
        assert_eq!(answer.status, 200, "{}", answer.text());
        answer.json()
    }

    fn open(&self, name: &str) -> Response {
        self.page.get(&format!("api/documents{}/{name}", self.top().display()))
    }
}

#[cfg(target_os = "macos")]
fn a_folder_named_through_the_data_volume_shows_its_documents() {
    let shelf = Shelf::new();
    let top = std::fs::canonicalize(shelf.top()).unwrap();
    let on_volume = format!("/System/Volumes/Data{}", top.display());
    if !Path::new(&on_volume).exists() {
        return;
    }
    shelf.page.desk.configure(&format!("folders: [\"{on_volume}/notes\", \"{on_volume}/code/**/docs\"]\n"));
    let list = shelf.list();
    assert_eq!((list["documents"].as_array().unwrap().len(), &list["problems"]), (3, &json!([])), "{list}");
    assert_eq!(shelf.open("notes/ideas/names.md").status, 200);
}

fn change_time(path: &Path, seconds: u64) {
    let time = std::time::UNIX_EPOCH + Duration::from_secs(seconds);
    std::fs::File::options().write(true).open(path).unwrap().set_modified(time).unwrap();
}

fn documents_come_from_the_folders_of_the_config() {
    use std::os::unix::fs::symlink;
    let shelf = Shelf::new();
    let top = shelf.top();
    for name in ["notes/.trash/old.md", "notes/stock.txt", "code/node_modules/x/docs/a.md", "code/shop/vendor/x/docs/a.md", "notes/vendor/a.md", "code/shop/.wt/docs/a.md", "code/shop/docs/build/a.md", "code/shop/README.md", "outside/secret.md"] {
        write(&top.join(name), "# No\n");
    }
    write(&top.join("code/shop-fix/.git"), "gitdir: /code/shop/.git/worktrees/shop-fix\n");
    write(&top.join("code/shop-fix/docs/refund.md"), "# No\n");
    symlink(top.join("outside/secret.md"), top.join("notes/link.md")).unwrap();
    symlink(top.join("outside"), top.join("notes/linked")).unwrap();
    symlink(top.join("outside"), top.join("code/docs")).unwrap();
    for (name, time) in [("notes/ideas/names.md", 3000), ("code/shop/docs/refund.md", 5000), ("code/till/web/docs/plans/pay.MD", 4000)] {
        change_time(&top.join(name), time);
    }
    let folder = |name: &str| json!({"name": name.rsplit('/').next().unwrap(), "path": top.join(name)});
    assert_eq!(
        shelf.list(),
        json!({
            "folders": [folder("code/shop"), folder("code/till/web"), folder("notes")],
            "documents": [
                {"folder": 0, "name": "docs/refund.md", "title": null, "changed": 5000},
                {"folder": 1, "name": "docs/plans/pay.MD", "title": "Pay", "changed": 4000},
                {"folder": 2, "name": "ideas/names.md", "title": "Names for a cup shop", "changed": 3000},
            ],
            "sources": [
                {"folder": top.join("notes"), "path": top.join("notes"), "only": null, "from": "config", "documents": 1, "places": 1, "inside": null, "problem": null},
                {"folder": top.join("code/**/docs"), "path": top.join("code"), "only": "docs", "from": "config", "documents": 2, "places": 2, "inside": null, "problem": null},
            ],
            "problems": [],
            "unread": [],
        })
    );
    assert!(get(&shelf.page.url).text().contains("data-place=\"documents\""));

    std::fs::remove_dir_all(top.join("code/till")).unwrap();
    let list = shelf.list();
    assert_eq!((list["documents"].as_array().unwrap().len(), &list["problems"]), (2, &json!([])), "a remembered folder can go away");

    shelf.page.desk.configure(&format!("folders: [\"{0}/gone\", \"{0}/code/**/dcos\", \"{0}/notes\", \"{0}/notes/ideas\"]\n", top.display()));
    let list = shelf.list();
    assert_eq!(list["documents"].as_array().unwrap().len(), 1, "a file under two folders is one document: {list}");
    let problems = list["problems"].as_array().unwrap();
    assert!(problems[0].as_str().unwrap().contains("/gone") && problems[1].as_str().unwrap().contains("there is no dcos folder in "), "{list}");
    assert!(problems[1].as_str().unwrap().contains("worktrees of Git are left out"), "{list}");
}

fn without_folders_there_are_no_documents() {
    let page = Page::new();
    assert!(get(&page.url).text().contains("data-place=\"documents\" href=\"#/documents\" data-empty>"));
    assert_eq!(page.get("api/documents").json(), json!({"folders": [], "documents": [], "sources": [], "problems": [], "unread": []}));
    let sketch = page.desk.file("sketches/1.md");
    page.desk.ok(&["task", "add", "One"]);
    page.desk.sketch(1, "Sell cups.\n");
    assert_eq!(page.get(&format!("api/documents{}", sketch.display())).status, 404);
}

fn a_document_opens_only_from_a_listed_folder() {
    use std::os::unix::fs::symlink;
    let shelf = Shelf::new();
    let top = shelf.top();
    let shown = shelf.open("code/shop/docs/refund.md").json();
    assert_eq!((&shown["text"], &shown["folder"], &shown["name"]), (&json!("Text before.\n\n# Refund\n"), &json!("shop"), &json!("docs/refund.md")));
    assert_eq!(shown["path"], json!(top.join("code/shop/docs/refund.md")));
    assert!(shown["changed"].as_u64().unwrap() > 1_700_000_000, "{shown}");

    for name in ["outside/secret.md", "code/shop/README.md", "notes/.trash/old.md", "notes/build/a.md", "notes/stock.txt", "notes/.hidden.md", "code/shop/.wt/docs/a.md", "notes/50% off é.md", "notes/folder.md/a.md"] {
        write(&top.join(name), "# Secret\n");
    }
    write(&top.join("notes/long.md"), &"a line of cups\n".repeat(80_000));
    symlink(top.join("outside/secret.md"), top.join("notes/link.md")).unwrap();
    symlink(top.join("outside"), top.join("notes/linked")).unwrap();
    symlink(top.join("notes/ideas/names.md"), top.join("notes/names.md")).unwrap();
    let pipe = std::process::Command::new("mkfifo").arg(top.join("notes/pipe.md")).status().unwrap();
    assert!(pipe.success());
    for name in [
        "outside/secret.md", "notes/../outside/secret.md", "notes/%2e%2e/outside/secret.md", "notes/..%2foutside%2fsecret.md", "notes/link.md", "notes/linked/secret.md",
        "code/shop/README.md", "notes/.trash/old.md", "notes/build/a.md", "notes/stock.txt", "notes/.hidden.md", "code/shop/.wt/docs/a.md", "notes/folder.md", "notes/pipe.md", "notes/missing.md", "notes", "",
    ] {
        let refused = shelf.open(name);
        assert!(refused.status == 404 && !refused.text().contains("Secret"), "{name}: {} {}", refused.status, refused.text());
    }
    assert_eq!(shelf.open("notes/long.md").status, 413);
    shelf.page.desk.configure(&format!("folders: [\"{0}/notes/pipe.md\", \"{0}/notes\", \"{0}/code/**/docs\"]\n", top.display()));
    assert_eq!(shelf.open("notes/50%25%20off%20%C3%A9.md").json()["name"], json!("50% off é.md"));
    assert_eq!(shelf.open("notes/names.md").json()["name"], json!("ideas/names.md"), "a link inside the folder opens its file");
    shelf.list();
    write(&top.join("code/new/docs/a.md"), "# New\n");
    assert_eq!(shelf.open("code/new/docs/a.md").status, 200, "a link of an agent works before the list knows the folder");
    let address = format!("api/documents{}/notes/ideas/names.md", top.display());
    assert_eq!(get(&format!("{}/wrong/{address}", shelf.page.host())).status, 404);
    for path in ["api/documents", address.as_str()] {
        assert_eq!(post(&format!("{}{path}", shelf.page.base()), &json!({})).status, 404, "{path} only reads");
    }
}

fn a_config_that_cannot_be_read_opens_no_document() {
    let shelf = Shelf::new();
    shelf.page.desk.configure("folders: notes\n");
    let list = shelf.list();
    assert_eq!((&list["documents"], &list["unread"]), (&json!([]), &json!([{"file": "config.yaml", "why": "folders must be a list"}])), "{list}");
    let refused = shelf.open("notes/ideas/names.md");
    assert!(refused.status == 500 && refused.text().contains("folders must be a list"), "{}", refused.text());
    assert!(get(&shelf.page.url).text().contains("data-place=\"documents\""), "the page of the documents shows the error");
    assert_eq!(shelf.page.works()["works"].as_array().unwrap().len(), 1);
}

fn search(shelf: &Shelf, words: &str) -> Value {
    let answer = shelf.page.get(&format!("api/search?q={words}"));
    assert_eq!(answer.status, 200, "{words}: {}", answer.text());
    answer.json()
}

fn names(found: &Value) -> Vec<&str> {
    found["hits"].as_array().unwrap().iter().map(|hit| hit["name"].as_str().unwrap()).collect()
}

fn a_search_ranks_the_title_before_a_heading_before_the_text() {
    let shelf = Shelf::new();
    let top = shelf.top();
    for (time, name, text) in [
        (9000, "flow.md", "# Flow\n\nThe **status** of a ReFund comes only from the `bank`, never from the shop, so a late answer changes nothing at all.\n"),
        (8000, "shell.md", "# Shell\n\n```sh\n# refund\n```\n"),
        (7000, "steps.md", "# Payments\n\nA refund starts here.\n\n## Refund steps\n"),
        (2000, "rules.md", "# Refund rules\n\nFrom the bank.\n"),
        (3000, "refund-log.md", "# Money back\n"),
        (6000, "cafe.md", "# Menu\n\nUne Crème brûlée.\n"),
    ] {
        write(&top.join("notes").join(name), text);
        change_time(&top.join("notes").join(name), time);
    }
    change_time(&top.join("code/shop/docs/refund.md"), 1000);

    let found = search(&shelf, "REFUND");
    assert_eq!(names(&found), ["refund-log.md", "rules.md", "docs/refund.md", "steps.md", "flow.md", "shell.md"], "{found}");
    assert_eq!((&found["total"], &found["unsearched"], &found["problems"]), (&json!(6), &json!(0), &json!([])), "{found}");
    let hit = |at: usize| found["hits"][at].clone();
    assert_eq!(hit(1), json!({"path": top.join("notes/rules.md"), "folder": "notes", "name": "rules.md", "title": "Refund rules", "changed": 2000, "text": null}));
    assert_eq!(hit(3)["text"], json!("Refund steps"));
    assert_eq!(hit(4)["text"], json!("The status of a ReFund comes only from the bank, never from the shop, so a late answer…"));
    assert_eq!((&hit(2)["folder"], &hit(2)["title"]), (&json!("shop"), &json!(null)), "the file name counts without a title");

    let both = search(&shelf, "bank%20refund");
    assert_eq!(names(&both), ["flow.md", "rules.md"], "each word must be in the document, and one that only the text has ranks it there: {both}");
    assert_eq!(both["hits"][1]["text"], json!("From the bank."), "the piece shows the word that the title does not have");
    assert_eq!(names(&search(&shelf, "CR%C3%88ME%20br%C3%BBl%C3%A9e")), ["cafe.md"]);
    for words in ["r", "%20r%20", "", "nothing%20like%20this"] {
        assert_eq!(search(&shelf, words)["total"], json!(0), "{words}");
    }
    write(&top.join("notes/long-line.md"), &format!("{} needle {}\n", "cup ".repeat(60), "pot ".repeat(60)));
    let piece = search(&shelf, "needle")["hits"][0]["text"].as_str().unwrap().to_string();
    assert!(piece.starts_with("…cup ") && piece.contains(" needle pot ") && piece.ends_with('…') && piece.chars().count() <= 100, "{piece}");

    for at in 0..55 {
        write(&top.join(format!("notes/many/{at}.md")), "Sell mugs.\n");
    }
    let many = search(&shelf, "mugs");
    assert_eq!((names(&many).len(), &many["total"]), (50, &json!(55)));
}

fn a_search_reads_only_what_a_document_opens() {
    use std::os::unix::fs::symlink;
    let shelf = Shelf::new();
    let top = shelf.top();
    for name in ["outside/secret.md", "code/shop/README.md", "notes/.trash/old.md", "notes/build/a.md", "notes/stock.txt", "notes/.hidden.md", "code/shop/.wt/docs/a.md"] {
        write(&top.join(name), "# Zebra\n");
    }
    symlink(top.join("outside/secret.md"), top.join("notes/link.md")).unwrap();
    symlink(top.join("outside"), top.join("notes/linked")).unwrap();
    write(&top.join("notes/zebra-long.md"), &"a line of zebras\n".repeat(80_000));
    let found = search(&shelf, "zebra");
    assert_eq!((&found["hits"], &found["unsearched"]), (&json!([]), &json!(1)), "{found}");
    assert_eq!(get(&format!("{}/wrong/api/search?q=zebra", shelf.page.host())).status, 404);
    assert_eq!(post(&format!("{}api/search?q=zebra", shelf.page.base()), &json!({})).status, 404);

    shelf.page.desk.configure(&format!("folders: [\"{0}/gone\", \"{0}/notes\"]\n", top.display()));
    assert!(search(&shelf, "names")["problems"][0].as_str().unwrap().contains("/gone"));
    shelf.page.desk.configure("folders: notes\n");
    let unread = search(&shelf, "zebra");
    assert!(unread["total"] == 0 && unread["problems"][0].as_str().unwrap().contains("config.yaml"), "{unread}");
    shelf.page.desk.configure("");
    assert_eq!(search(&shelf, "zebra")["total"], json!(0));
}

fn waiting_questions_are_counted() {
    let page = Page::new();
    let mut ask = spawn(page.desk.command(&["ask", "--question", "Which port?"]).env(NO_BROWSER_ENV, "1"));
    wait_for(10.0, "the question", || (page.works()["waiting"] == 1).then_some(()));
    let _ = ask.kill();
    let _ = ask.wait();
}
