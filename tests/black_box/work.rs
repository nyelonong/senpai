use std::path::{Path, PathBuf};
use std::process::Command;

use crate::support::*;

pub const TESTS: &[(&str, fn())] = &[
    ("tasks_are_files_with_a_status_and_a_reason", tasks_are_files_with_a_status_and_a_reason),
    ("a_status_that_needs_a_reason_is_refused_without_one", a_status_that_needs_a_reason_is_refused_without_one),
    ("a_new_status_drops_the_old_reason", a_new_status_drops_the_old_reason),
    ("a_name_that_does_not_fit_a_line_is_saved_with_a_warning", a_name_that_does_not_fit_a_line_is_saved_with_a_warning),
    ("the_next_step_stays_until_the_task_is_done", the_next_step_stays_until_the_task_is_done),
    ("parallel_writers_never_share_an_id_or_lose_a_task", parallel_writers_never_share_an_id_or_lose_a_task),
    ("a_sketch_keeps_its_old_version_and_a_status_change_keeps_the_sketch", a_sketch_keeps_its_old_version_and_a_status_change_keeps_the_sketch),
    ("a_status_change_keeps_the_approval_of_a_sketch", a_status_change_keeps_the_approval_of_a_sketch),
    ("attachments_are_copied_into_the_task", attachments_are_copied_into_the_task),
    ("history_ignores_the_git_setup_of_the_person", history_ignores_the_git_setup_of_the_person),
    ("text_survives_quotes_colons_and_comments", text_survives_quotes_colons_and_comments),
    ("work_ids_and_task_ids_cannot_leave_the_folder", work_ids_and_task_ids_cannot_leave_the_folder),
    ("a_list_without_any_work_creates_nothing", a_list_without_any_work_creates_nothing),
    ("a_damaged_task_file_is_an_error", a_damaged_task_file_is_an_error),
    ("a_failed_history_says_that_the_change_is_saved", a_failed_history_says_that_the_change_is_saved),
    ("the_work_log_takes_one_line_for_each_entry", the_work_log_takes_one_line_for_each_entry),
    ("a_killed_command_does_not_block_the_next_one", a_killed_command_does_not_block_the_next_one),
    ("leftovers_of_a_killed_write_stay_out_of_the_history", leftovers_of_a_killed_write_stay_out_of_the_history),
    ("a_broken_history_never_reaches_a_repository_around_it", a_broken_history_never_reaches_a_repository_around_it),
    ("files_that_the_person_ignores_are_in_the_history", files_that_the_person_ignores_are_in_the_history),
    ("names_that_differ_only_in_case_are_refused_together", names_that_differ_only_in_case_are_refused_together),
    ("a_reply_without_a_reader_is_an_error_not_a_panic", a_reply_without_a_reader_is_an_error_not_a_panic),
    ("an_attachment_name_can_be_long", an_attachment_name_can_be_long),
    ("a_relative_home_keeps_its_history", a_relative_home_keeps_its_history),
    ("names_that_are_one_file_on_this_disk_never_lose_content", names_that_are_one_file_on_this_disk_never_lose_content),
    ("a_work_keeps_the_main_folder_of_its_repository", a_work_keeps_the_main_folder_of_its_repository),
    ("without_a_config_there_is_no_limit_and_no_question", without_a_config_there_is_no_limit_and_no_question),
    ("a_work_over_the_limit_is_refused_and_names_the_active_ones", a_work_over_the_limit_is_refused_and_names_the_active_ones),
    ("only_active_work_counts_and_resume_meets_the_same_limit", only_active_work_counts_and_resume_meets_the_same_limit),
    ("a_goal_is_reached_only_without_open_tasks", a_goal_is_reached_only_without_open_tasks),
    ("a_dropped_work_needs_its_reason", a_dropped_work_needs_its_reason),
    ("a_close_answers_each_question", a_close_answers_each_question),
    ("a_closed_work_takes_no_change_until_it_is_resumed", a_closed_work_takes_no_change_until_it_is_resumed),
    ("a_change_of_a_work_keeps_the_keys_that_a_person_added", a_change_of_a_work_keeps_the_keys_that_a_person_added),
    ("parallel_new_works_never_pass_the_limit", parallel_new_works_never_pass_the_limit),
    ("finished_work_without_a_goal_does_not_fill_the_limit", finished_work_without_a_goal_does_not_fill_the_limit),
    ("an_active_state_can_be_written_by_hand", an_active_state_can_be_written_by_hand),
    ("edits_of_a_person_reach_the_history_before_a_change", edits_of_a_person_reach_the_history_before_a_change),
    ("a_form_that_cannot_be_changed_safely_is_refused_without_a_log_entry", a_form_that_cannot_be_changed_safely_is_refused_without_a_log_entry),
    ("no_place_for_a_config_means_no_rules", no_place_for_a_config_means_no_rules),
    ("a_damaged_task_blocks_no_new_work_and_no_drop", a_damaged_task_blocks_no_new_work_and_no_drop),
    ("the_list_says_what_comes_next_and_that_a_work_is_parked", the_list_says_what_comes_next_and_that_a_work_is_parked),
    ("help_and_usage_errors", help_and_usage_errors),
];

pub struct Desk {
    pub tmp: TempDir,
}

impl Desk {
    pub fn new() -> Self {
        let desk = Self { tmp: TempDir::new() };
        assert_eq!(desk.ok(&["work", "new", "Build with AI"]), json!({"work": "build-with-ai"}));
        desk
    }

    pub fn home(&self) -> PathBuf {
        self.tmp.path().join("senpai")
    }

    pub fn root(&self) -> PathBuf {
        self.home().join("work")
    }

    pub fn command(&self, args: &[&str]) -> Command {
        let mut command = senpai(args);
        command.env(HOME_ENV, self.home()).env("SENPAI_WORK", "build-with-ai").current_dir(self.tmp.path());
        let config = self.tmp.path().join("config.yaml");
        if config.exists() {
            command.env(CONFIG_ENV, config);
        }
        if self.person().exists() {
            command.env("HOME", self.person());
        }
        command
    }

    pub fn person(&self) -> PathBuf {
        self.tmp.path().join("home/ada")
    }

    pub fn configure(&self, text: &str) {
        write(&self.tmp.path().join("config.yaml"), text);
    }

    pub fn work(&self, id: &str) -> Value {
        let list = self.ok(&["work", "list", "--json"]);
        list["works"].as_array().unwrap().iter().find(|w| w["id"] == json!(id)).unwrap_or_else(|| panic!("work {id}: {list}")).clone()
    }

    pub fn ok(&self, args: &[&str]) -> Value {
        let done = run(&mut self.command(args));
        assert_eq!(done.code, EXIT_OK, "{args:?}: {done:?}");
        done.json()
    }

    pub fn refused(&self, args: &[&str], reason: &str) {
        let before = self.snapshot();
        let done = run(&mut self.command(args));
        assert_eq!(done.code, EXIT_ERROR, "{args:?}: {done:?}");
        assert!(done.stderr.contains(reason), "{args:?}: {:?} lacks {reason:?}", done.stderr);
        assert_eq!(done.stdout, "", "{args:?}");
        assert_eq!(self.snapshot(), before, "{args:?} changed the history");
    }

    pub fn snapshot(&self) -> (String, String) {
        (git(&self.root(), &["rev-list", "--count", "HEAD"]), git(&self.root(), &["status", "--porcelain"]))
    }

    fn task(&self, id: usize) -> Value {
        let list = self.ok(&["task", "list", "--json"]);
        list["tasks"].as_array().unwrap().iter().find(|t| t["id"] == json!(id)).unwrap_or_else(|| panic!("task {id}: {list}")).clone()
    }

    pub fn file(&self, name: &str) -> PathBuf {
        self.root().join("build-with-ai").join(name)
    }

    pub fn sketch(&self, task: usize, text: &str) {
        let source = self.tmp.path().join("sketch.md");
        write(&source, text);
        self.ok(&["task", "sketch", &task.to_string(), "sketch.md"]);
    }

    pub fn document(&self, command: &str, task: usize) -> i32 {
        let sketch = self.file(&format!("sketches/{task}.md"));
        let sketch = sketch.to_str().unwrap();
        let reviewer = self.tmp.path().join("reviewer");
        let exe = std::env::current_exe().unwrap();
        let role = format!("{}reviewer", crate::fakes::ROLE_FLAG);
        script(&reviewer, &format!("#!/bin/sh\nexec {} {} \"$@\"\n", shell_quote(&exe.to_string_lossy()), shell_quote(&role)));
        let mut call = self.command(&[command, "--criterion", "Sketch", "--doc", sketch]);
        call.env(REVIEWER_ENV, &reviewer).env("STUB_RESULT", crate::client::DOC_APPROVE.replace("__DOC__", sketch));
        run(&mut call).code
    }
}

fn tasks_are_files_with_a_status_and_a_reason() {
    use std::os::unix::fs::PermissionsExt;
    let desk = Desk::new();
    assert_eq!(desk.ok(&["task", "add", "Dashboard review"]), json!({"work": "build-with-ai", "task": 1}));
    assert_eq!(desk.ok(&["task", "add", "First release", "--status", "waiting", "--waits", "task 1"])["task"], json!(2));
    desk.ok(&["task", "set", "1", "--status", "waiting", "--waits", "Alex", "--note", "The pull request is open"]);

    let first = desk.task(1);
    assert_eq!((&first["status"], &first["waits"], &first["note"]), (&json!("waiting"), &json!("Alex"), &json!("The pull request is open")));
    assert_eq!(first["sketch"], json!(false));
    assert_eq!(desk.task(2)["waits"], json!("task 1"));
    assert!(read(&desk.file("tasks/1.yaml")).contains("name: \"Dashboard review\"\nstatus: waiting\nwaits: \"Alex\"\n"));

    desk.ok(&["task", "set", "1", "--status=done"]);
    let works = desk.ok(&["work", "list", "--json"]);
    assert_eq!(works["works"][0]["id"], json!("build-with-ai"));
    assert_eq!(works["works"][0]["title"], json!("Build with AI"));
    assert_eq!((&works["works"][0]["done"], &works["works"][0]["total"]), (&json!(1), &json!(2)));

    let text = run(&mut desk.command(&["task", "list"]));
    assert!(text.stdout.starts_with("Build with AI: 1 of 2 done\n"), "{text:?}");
    assert!(text.stdout.contains("2  waiting for task 1  First release"), "{text:?}");

    assert_eq!(desk.snapshot(), ("5\n".into(), String::new()), "one commit for each change");
    assert_eq!(std::fs::metadata(desk.home()).unwrap().permissions().mode() & 0o777, 0o700);
}

fn a_status_that_needs_a_reason_is_refused_without_one() {
    let desk = Desk::new();
    desk.ok(&["task", "add", "One"]);
    desk.refused(&["task", "set", "1", "--status", "waiting"], "--waits");
    desk.refused(&["task", "set", "1", "--status", "blocked"], "--note");
    desk.refused(&["task", "set", "1", "--status", "done", "--waits", "Alex"], "--waits");
    desk.refused(&["task", "set", "1", "--waits", "Alex"], "--waits");
    desk.refused(&["task", "set", "1", "--status", "waiting", "--waits", "task 9"], "task 9");
    desk.refused(&["task", "set", "1", "--status", "waiting", "--waits", "task 1"], "itself");
    desk.refused(&["task", "set", "1", "--status", "waiting", "--waits", "task 01"], "task id");
    desk.refused(&["task", "set", "1", "--status", "finished"], "finished");
    desk.refused(&["task", "set", "1"], "nothing to change");
    desk.refused(&["task", "set", "7", "--status", "done"], "no task 7");
    desk.refused(&["task", "add", "  "], "name");
    desk.refused(&["task", "add", "two\nlines"], "one line");
    desk.refused(&["task", "add", "Two", "--status", "waiting"], "--waits");
    assert_eq!(desk.task(1)["status"], json!("todo"));
}

fn a_name_that_does_not_fit_a_line_is_saved_with_a_warning() {
    let desk = Desk::new();
    let (fits, long) = ("é".repeat(45), "é".repeat(46));
    let warned = |args: &[&str]| {
        let done = run(&mut desk.command(args));
        assert_eq!(done.code, EXIT_OK, "{args:?}: {done:?}");
        assert_eq!(done.json(), json!({"work": "build-with-ai", "task": 1}), "{args:?}: {done:?}");
        done.stderr.contains("has 46 characters")
    };
    assert!(warned(&["task", "add", &long]));
    assert!(!warned(&["task", "set", "1", "--status", "doing"]), "a change that leaves the name");
    assert!(!warned(&["task", "set", "1", "--name", &fits]));
    assert!(warned(&["task", "set", "1", "--name", &long]));
    assert_eq!(desk.task(1)["name"], json!(long));
}

fn a_new_status_drops_the_old_reason() {
    let desk = Desk::new();
    desk.ok(&["task", "add", "One", "--status", "waiting", "--waits", "me", "--note", "Choose a color"]);
    desk.ok(&["task", "set", "1", "--name", "Pick a color"]);
    let renamed = desk.task(1);
    assert_eq!((&renamed["name"], &renamed["waits"], &renamed["note"]), (&json!("Pick a color"), &json!("me"), &json!("Choose a color")));
    desk.ok(&["task", "set", "1", "--status", "doing"]);
    let doing = desk.task(1);
    assert_eq!((&doing["waits"], &doing["note"]), (&Value::Null, &Value::Null));
    desk.ok(&["task", "set", "1", "--status", "waiting", "--waits", "task force"]);
    assert_eq!(desk.task(1)["waits"], json!("task force"));
}

fn the_next_step_stays_until_the_task_is_done() {
    let desk = Desk::new();
    desk.ok(&["task", "add", "One", "--next", "Read the notes"]);
    desk.ok(&["task", "add", "Two"]);
    assert_eq!((&desk.task(1)["next"], &desk.task(2)["next"]), (&json!("Read the notes"), &Value::Null));
    let long = "é".repeat(1000);
    desk.ok(&["task", "set", "1", "--next", &long]);
    desk.ok(&["task", "set", "1", "--status", "waiting", "--waits", "me"]);
    assert_eq!(desk.task(1)["next"], json!(long));
    assert_eq!(desk.task(1)["waits"], json!("me"));

    desk.refused(&["task", "set", "1", "--next", &"e".repeat(1001)], "1000 characters");
    desk.refused(&["task", "set", "1", "--next", "two\nlines"], "one line");
    desk.refused(&["task", "set", "1", "--next", " "], "empty");
    desk.refused(&["task", "set", "1", "--status", "done", "--next", "More"], "--next");
    desk.refused(&["task", "add", "Three", "--status", "done", "--next", "More"], "--next");

    desk.ok(&["task", "set", "1", "--status", "done"]);
    assert_eq!(desk.task(1)["next"], Value::Null);
    desk.refused(&["task", "set", "1", "--next", "More"], "--next");
}

fn parallel_writers_never_share_an_id_or_lose_a_task() {
    let desk = Desk::new();
    let writers: Vec<_> = (0..12).map(|n| spawn(&mut desk.command(&["task", "add", &format!("Task {n}")]))).collect();
    let mut ids: Vec<u64> = writers
        .into_iter()
        .map(|child| {
            let done = finish(child, 60);
            assert_eq!(done.code, EXIT_OK, "{done:?}");
            done.json()["task"].as_u64().unwrap()
        })
        .collect();
    ids.sort();
    assert_eq!(ids, (1..=12).collect::<Vec<_>>());
    assert_eq!(desk.ok(&["task", "list", "--json"])["tasks"].as_array().unwrap().len(), 12);
    assert_eq!(desk.snapshot(), ("13\n".into(), String::new()));
}

fn a_sketch_keeps_its_old_version_and_a_status_change_keeps_the_sketch() {
    let desk = Desk::new();
    desk.ok(&["task", "add", "One"]);
    let source = desk.tmp.path().join("sketch.md");
    write(&source, "first\n");
    desk.ok(&["task", "sketch", "1", "sketch.md"]);
    let from_stdin = run_with(&mut desk.command(&["task", "sketch", "1", "-"]), Some(b"second\n"), 60);
    assert_eq!(from_stdin.code, EXIT_OK, "{from_stdin:?}");
    desk.ok(&["task", "set", "1", "--status", "doing"]);

    assert_eq!(read(&desk.file("sketches/1.md")), "second\n");
    assert_eq!(git(&desk.root(), &["show", "HEAD~2:build-with-ai/sketches/1.md"]), "first\n");
    assert_eq!(desk.task(1)["sketch"], json!(true));

    desk.refused(&["task", "sketch", "9", "sketch.md"], "no task 9");
    write(&source, " \n");
    desk.refused(&["task", "sketch", "1", "sketch.md"], "empty");
    desk.refused(&["task", "sketch", "1", "missing.md"], "missing.md");

    write(&source, &"line\n".repeat(61));
    let long = run(&mut desk.command(&["task", "sketch", "1", "sketch.md"]));
    assert_eq!(long.code, EXIT_OK);
    assert!(long.stderr.contains("61 lines"), "{long:?}");
}

fn a_status_change_keeps_the_approval_of_a_sketch() {
    let desk = Desk::new();
    desk.ok(&["task", "add", "One"]);
    desk.sketch(1, "first\n");
    assert_eq!(desk.document("review-doc", 1), EXIT_OK);
    desk.ok(&["task", "set", "1", "--status", "doing"]);
    assert_eq!(desk.document("verify-doc", 1), EXIT_OK);
    desk.sketch(1, "second\n");
    assert_eq!(desk.document("verify-doc", 1), EXIT_NOT_APPROVED);
}

fn attachments_are_copied_into_the_task() {
    let desk = Desk::new();
    desk.ok(&["task", "add", "One"]);
    write(&desk.tmp.path().join("out/mockup.html"), "<p>one</p>");
    std::fs::write(desk.tmp.path().join("shot.png"), [0x89, b'P', 0xff, 0]).unwrap();
    desk.ok(&["task", "attach", "1", "out/mockup.html", "shot.png"]);
    assert_eq!(read(&desk.file("files/1/mockup.html")), "<p>one</p>");
    assert_eq!(std::fs::read(desk.file("files/1/shot.png")).unwrap(), [0x89, b'P', 0xff, 0]);
    assert_eq!(desk.task(1)["files"], json!(["mockup.html", "shot.png"]));

    desk.refused(&["task", "attach", "1", "out"], "not a file");
    desk.refused(&["task", "attach", "1", "shot.png", "gone.png"], "gone.png");
    write(&desk.tmp.path().join("other/shot.png"), "x");
    desk.refused(&["task", "attach", "1", "shot.png", "other/shot.png"], "twice");
    write(&desk.tmp.path().join(".env"), "x");
    desk.refused(&["task", "attach", "1", ".env"], "hidden");
}

fn history_ignores_the_git_setup_of_the_person() {
    let desk = Desk::new();
    let hooks = desk.tmp.path().join("hooks");
    script(&hooks.join("pre-commit"), "exit 1");
    script(&hooks.join("commit-msg"), "exit 1");
    let config = desk.tmp.path().join("gitconfig");
    write(
        &config,
        &format!(
            "[core]\n\thooksPath = {}\n[commit]\n\tgpgSign = true\n[gpg]\n\tprogram = /usr/bin/false\n[hook \"senpai\"]\n\tevent = pre-commit\n\tcommand = /usr/bin/false\n",
            hooks.display()
        ),
    );
    let mut command = desk.command(&["task", "add", "One"]);
    command.env("GIT_CONFIG_GLOBAL", &config).env("GIT_DIR", "/nonexistent").env("GIT_INDEX_FILE", "/nonexistent/index");
    let done = run(&mut command);
    assert_eq!(done.code, EXIT_OK, "{done:?}");
    assert_eq!(desk.snapshot(), ("2\n".into(), String::new()));
}

fn text_survives_quotes_colons_and_comments() {
    let desk = Desk::new();
    let name = r#"Fix: "a\b" # not a comment, 'ok' é 先輩"#;
    desk.ok(&["task", "add", name]);
    desk.ok(&["task", "add", "123"]);
    desk.ok(&["task", "add", "true", "--status", "blocked", "--note", "null"]);
    assert_eq!(desk.task(1)["name"], json!(name));
    assert_eq!(desk.task(2)["name"], json!("123"));
    assert_eq!((&desk.task(3)["name"], &desk.task(3)["note"]), (&json!("true"), &json!("null")));
}

fn work_ids_and_task_ids_cannot_leave_the_folder() {
    let desk = Desk::new();
    desk.ok(&["task", "add", "One"]);
    for id in ["../build-with-ai", "/tmp", ".", "", ".git", "Build-With-AI"] {
        desk.refused(&["task", "add", "Two", "--work", id], "work id");
    }
    for id in ["../1", "0", "01", "-1", "1.yaml", "+1"] {
        desk.refused(&["task", "set", "--status", "done", "--", id], "task id");
    }
    desk.refused(&["task", "add", "Two", "--work", "other"], "no work \"other\"");
    desk.refused(&["work", "new", "build with ai!"], "already exists");
    desk.refused(&["work", "new", "先輩"], "letter or digit");
}

fn a_list_without_any_work_creates_nothing() {
    let tmp = TempDir::new();
    let home = tmp.path().join("senpai");
    let done = run(senpai(["work", "list", "--json"]).env(HOME_ENV, &home));
    assert_eq!((done.code, done.json()), (EXIT_OK, json!({"works": []})));
    assert!(!home.exists());
}

fn a_damaged_task_file_is_an_error() {
    let desk = Desk::new();
    desk.ok(&["task", "add", "One"]);
    for body in ["name: One\n", "name: \"One\"\nstatus: finished\n", "name: \"One\"\nstatus: todo\nextra: 1\n", "name: \"One\"\nstatus: waiting\n", "- 1\n"] {
        write(&desk.file("tasks/1.yaml"), body);
        let done = run(&mut desk.command(&["task", "list"]));
        assert_eq!(done.code, EXIT_ERROR, "{body:?}: {done:?}");
        assert!(done.stderr.contains("tasks/1.yaml"), "{done:?}");
    }
}

fn a_failed_history_says_that_the_change_is_saved() {
    let desk = Desk::new();
    let done = run(desk.command(&["task", "add", "One"]).env("PATH", "/nonexistent"));
    assert_eq!(done.code, EXIT_ERROR, "{done:?}");
    assert!(done.stderr.contains("task 1 is saved"), "{done:?}");
    desk.ok(&["task", "add", "Two"]);
    assert_eq!(desk.snapshot(), ("2\n".into(), String::new()), "the next change also records the first");
    assert_eq!(desk.task(1)["name"], json!("One"));
}

fn a_killed_command_does_not_block_the_next_one() {
    let desk = Desk::new();
    for lock in ["index.lock", "HEAD.lock", "config.lock", "refs/heads/main.lock"] {
        write(&desk.root().join(".git").join(lock), "");
    }
    desk.ok(&["task", "add", "One"]);
    assert_eq!(desk.snapshot(), ("2\n".into(), String::new()));

    std::fs::create_dir(desk.root().join("half-made")).unwrap();
    assert_eq!(desk.ok(&["work", "new", "Half made"]), json!({"work": "half-made"}));

    let fresh = desk.tmp.path().join("fresh");
    write(&fresh.join("work.init/.git/config.lock"), "");
    let first = run(senpai(["work", "new", "First"]).env(HOME_ENV, &fresh));
    assert_eq!(first.code, EXIT_OK, "{first:?}");
    assert!(!fresh.join("work.init").exists());
}

fn leftovers_of_a_killed_write_stay_out_of_the_history() {
    let desk = Desk::new();
    write(&desk.file("tasks/.senpai-0123"), "half");
    write(&desk.file("log.jsonl"), "{\"ts\":\"x\",\"te");
    desk.ok(&["work", "log", "Next"]);
    assert!(!git(&desk.root(), &["ls-files"]).contains(".senpai-"));
    assert!(!desk.file("tasks/.senpai-0123").exists());
    let last = read(&desk.file("log.jsonl")).lines().last().unwrap().to_string();
    assert_eq!(serde_json::from_str::<Value>(&last).unwrap()["text"], json!("Next"));
}

fn a_broken_history_never_reaches_a_repository_around_it() {
    let tmp = TempDir::new();
    let outer = make_repo(tmp.path(), "outer");
    write(&outer.join("mine.txt"), "mine");
    git(&outer, &["add", "mine.txt"]);
    let home = outer.join("senpai");
    write(&home.join("work/.git/HEAD"), "ref: refs/heads/main\n");
    let before = git(&outer, &["rev-parse", "HEAD"]);
    let done = run(senpai(["work", "new", "Demo"]).env(HOME_ENV, &home));
    assert_eq!(done.code, EXIT_ERROR, "{done:?}");
    assert_eq!(git(&outer, &["rev-parse", "HEAD"]), before);
}

fn files_that_the_person_ignores_are_in_the_history() {
    let desk = Desk::new();
    desk.ok(&["task", "add", "One"]);
    let config = desk.tmp.path().join("config");
    write(&config.join("git/ignore"), "*.png\n*.md\n");
    write(&config.join("git/attributes"), "*.txt text\n");
    write(&desk.tmp.path().join("shot.png"), "image");
    write(&desk.tmp.path().join("crlf.txt"), "a\r\nb\r\n");
    write(&desk.tmp.path().join("sketch.md"), "sketch");
    for args in [&["task", "attach", "1", "shot.png", "crlf.txt"][..], &["task", "sketch", "1", "sketch.md"]] {
        let done = run(desk.command(args).env("XDG_CONFIG_HOME", &config));
        assert_eq!(done.code, EXIT_OK, "{done:?}");
    }
    let tracked = git(&desk.root(), &["ls-files"]);
    assert!(tracked.contains("files/1/shot.png") && tracked.contains("sketches/1.md"), "{tracked}");
    assert_eq!(git(&desk.root(), &["show", "HEAD:build-with-ai/files/1/crlf.txt"]), "a\r\nb\r\n");
}

fn names_that_differ_only_in_case_are_refused_together() {
    let desk = Desk::new();
    desk.ok(&["task", "add", "One"]);
    write(&desk.tmp.path().join("a/Shot.png"), "a");
    write(&desk.tmp.path().join("b/shot.png"), "b");
    desk.refused(&["task", "attach", "1", "a/Shot.png", "b/shot.png"], "twice");
}

fn names_that_are_one_file_on_this_disk_never_lose_content() {
    let desk = Desk::new();
    desk.ok(&["task", "add", "One"]);
    write(&desk.tmp.path().join("a/caf\u{e9}.png"), "a");
    write(&desk.tmp.path().join("b/cafe\u{301}.png"), "b");
    let done = run(&mut desk.command(&["task", "attach", "1", "a/caf\u{e9}.png", "b/cafe\u{301}.png"]));
    if done.code == EXIT_OK {
        assert_eq!(desk.task(1)["files"].as_array().unwrap().len(), 2, "{done:?}");
    } else {
        assert!(done.stderr.contains("twice"), "{done:?}");
    }
}

fn a_relative_home_keeps_its_history() {
    let tmp = TempDir::new();
    let done = run(senpai(["work", "new", "Demo"]).env(HOME_ENV, "home").current_dir(tmp.path()));
    assert_eq!(done.code, EXIT_OK, "{done:?}");
    assert_eq!(git(&tmp.path().join("home/work"), &["ls-files"]), "demo/work.yaml\n");
}

fn a_reply_without_a_reader_is_an_error_not_a_panic() {
    let desk = Desk::new();
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let mut command = desk.command(&["task", "add", "One"]);
    let done = command.stdout(writer).stderr(std::process::Stdio::piped()).output().unwrap();
    let stderr = String::from_utf8_lossy(&done.stderr);
    assert_eq!(done.status.code(), Some(EXIT_ERROR), "{stderr}");
    assert!(stderr.contains("Do not repeat"), "{stderr}");
    assert_eq!(desk.task(1)["name"], json!("One"));
}

fn an_attachment_name_can_be_long() {
    let desk = Desk::new();
    desk.ok(&["task", "add", "One"]);
    let name = format!("{}.png", "a".repeat(246));
    write(&desk.tmp.path().join(&name), "image");
    desk.ok(&["task", "attach", "1", &name]);
    assert_eq!(desk.task(1)["files"], json!([name]));
}

fn the_work_log_takes_one_line_for_each_entry() {
    let desk = Desk::new();
    desk.ok(&["work", "log", "Trial passed:\n6 of 6"]);
    desk.ok(&["work", "log", "Released"]);
    let entries = read_entries(&desk.file("log.jsonl"));
    assert_eq!(entries.iter().map(|e| e["text"].clone()).collect::<Vec<_>>(), [json!("Trial passed:\n6 of 6"), json!("Released")]);
    assert!(entries[0]["ts"].as_str().unwrap().ends_with('Z'));
    desk.refused(&["work", "log", " "], "text");
}

fn a_work_keeps_the_main_folder_of_its_repository() {
    let desk = Desk::new();
    let base = std::fs::canonicalize(desk.tmp.path()).unwrap();
    let (main, tree, plain) = (base.join("main"), base.join("tree"), base.join("plain/sub"));
    for dir in [&main.join("src"), &plain] {
        std::fs::create_dir_all(dir).unwrap();
    }
    git(&main, &["init", "-q"]);
    git(&main, &["-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-q", "--allow-empty", "-m", "one"]);
    git(&main, &["worktree", "add", "-q", tree.to_str().unwrap()]);
    std::fs::create_dir(tree.join("deep")).unwrap();
    for (title, repo, kept) in [("a", &main, &main), ("b", &main.join("src"), &main), ("c", &tree, &main), ("d", &tree.join("deep"), &main), ("e", &plain, &plain)] {
        desk.ok(&["work", "new", title, "--repo", repo.to_str().unwrap()]);
        let works = desk.ok(&["work", "list", "--json"]);
        let work = works["works"].as_array().unwrap().iter().find(|w| w["id"] == json!(title)).unwrap().clone();
        assert_eq!(work["repos"], json!([kept.to_str().unwrap()]), "{title}");
    }
}

fn without_a_config_there_is_no_limit_and_no_question() {
    let desk = Desk::new();
    for title in ["Two", "Three", "Four", "Five"] {
        desk.ok(&["work", "new", title]);
    }
    let plain = desk.work("two");
    assert_eq!((&plain["state"], &plain["goal"], &plain["outcome"], &plain["note"]), (&json!("active"), &Value::Null, &Value::Null, &Value::Null));
    assert_eq!(desk.ok(&["work", "close", "two", "--outcome", "done"]), json!({"work": "two"}));
    let closed = desk.work("two");
    assert_eq!((&closed["state"], &closed["outcome"]), (&json!("closed"), &json!("done")));
    desk.refused(&["work", "close", "three", "--outcome", "done", "--answer", "Nothing runs"], "expected 0, got 1");
}

fn a_work_over_the_limit_is_refused_and_names_the_active_ones() {
    let desk = Desk::new();
    desk.configure("work:\n  max_active: 2\n");
    assert_eq!(desk.ok(&["work", "new", "Shop", "--goal", "A buyer can pay"]), json!({"work": "shop"}));
    assert_eq!(desk.work("shop")["goal"], json!("A buyer can pay"));
    desk.refused(&["work", "new", "Third"], "the limit is 2");
    let done = run(&mut desk.command(&["work", "new", "Third"]));
    for part in ["build-with-ai", "shop", "senpai work close", "senpai work park"] {
        assert!(done.stderr.contains(part), "{part}: {}", done.stderr);
    }
    assert!(!desk.root().join("third").exists());
}

fn only_active_work_counts_and_resume_meets_the_same_limit() {
    let desk = Desk::new();
    desk.configure("work:\n  max_active: 1\n");
    desk.refused(&["work", "park", "build-with-ai"], "--note");
    desk.ok(&["work", "park", "build-with-ai", "--note", "Waits for a budget"]);
    let parked = desk.work("build-with-ai");
    assert_eq!((&parked["state"], &parked["note"]), (&json!("parked"), &json!("Waits for a budget")));
    let text = run(&mut desk.command(&["work", "list"])).stdout;
    assert!(text.contains("build-with-ai  Build with AI: 0 of 0 done, parked: Waits for a budget\n"), "{text}");

    desk.ok(&["work", "new", "Shop"]);
    desk.refused(&["work", "resume", "build-with-ai"], "the limit is 1");
    desk.ok(&["work", "close", "shop", "--outcome", "done"]);
    desk.ok(&["work", "resume", "build-with-ai"]);
    let resumed = desk.work("build-with-ai");
    assert_eq!((&resumed["state"], &resumed["note"]), (&json!("active"), &Value::Null));
    desk.refused(&["work", "resume", "build-with-ai"], "active");
}

fn a_goal_is_reached_only_without_open_tasks() {
    let desk = Desk::new();
    desk.ok(&["task", "add", "Pay by card"]);
    desk.ok(&["task", "add", "Pay by phone", "--status", "later"]);
    desk.refused(&["work", "close", "build-with-ai", "--outcome", "done"], "task 1 Pay by card");
    desk.refused(&["work", "close", "build-with-ai", "--outcome", "finished"], "finished");
    desk.refused(&["work", "close", "build-with-ai"], "--outcome");
    desk.refused(&["work", "close", "nothing", "--outcome", "done"], "no work");
    desk.ok(&["task", "set", "1", "--status", "done"]);
    desk.ok(&["work", "close", "build-with-ai", "--outcome", "done"]);
    desk.refused(&["work", "close", "build-with-ai", "--outcome", "done"], "closed");
}

fn a_dropped_work_needs_its_reason() {
    let desk = Desk::new();
    desk.ok(&["task", "add", "Pay by card"]);
    desk.refused(&["work", "close", "build-with-ai", "--outcome", "dropped"], "--note");
    desk.ok(&["work", "close", "build-with-ai", "--outcome", "dropped", "--note", "Replaced by the shop"]);
    let work = desk.work("build-with-ai");
    assert_eq!((&work["state"], &work["outcome"], &work["note"]), (&json!("closed"), &json!("dropped"), &json!("Replaced by the shop")));
}

fn a_close_answers_each_question() {
    let desk = Desk::new();
    desk.configure("work:\n  close_questions:\n    - What still runs?\n    - Which keys are revoked?\n");
    let close = ["work", "close", "build-with-ai", "--outcome", "dropped", "--note", "Too large"];
    desk.refused(&close, "1. What still runs?");
    desk.refused(&[&close[..], &["--answer", "Nothing"]].concat(), "2. Which keys are revoked?");
    desk.refused(&[&close[..], &["--answer", "Nothing", "--answer", " "]].concat(), "empty");
    assert_eq!(desk.work("build-with-ai")["state"], json!("active"));
    desk.ok(&[&close[..], &["--answer", "Nothing", "--answer", "The upload key"]].concat());
    let entries = read_entries(&desk.file("log.jsonl"));
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["text"], json!("Closed as dropped: Too large"));
    assert_eq!(
        entries[0]["answers"],
        json!([{"question": "What still runs?", "answer": "Nothing"}, {"question": "Which keys are revoked?", "answer": "The upload key"}])
    );
}

fn a_closed_work_takes_no_change_until_it_is_resumed() {
    let desk = Desk::new();
    desk.ok(&["task", "add", "One", "--status", "later"]);
    desk.ok(&["work", "close", "build-with-ai", "--outcome", "done"]);
    write(&desk.tmp.path().join("sketch.md"), "# Plan\n");
    for change in [&["task", "add", "Two"][..], &["task", "set", "1", "--status", "doing"], &["task", "sketch", "1", "sketch.md"], &["task", "attach", "1", "sketch.md"], &["work", "park", "build-with-ai", "--note", "Later"]] {
        desk.refused(change, "closed");
    }
    desk.ok(&["work", "log", "The invoice is paid"]);
    desk.ok(&["work", "resume", "build-with-ai"]);
    assert_eq!(desk.work("build-with-ai")["outcome"], Value::Null);
    desk.ok(&["task", "add", "Two"]);
}

fn a_change_of_a_work_keeps_the_keys_that_a_person_added() {
    let desk = Desk::new();
    let path = desk.file("work.yaml");
    write(&path, "title: \"Build with AI\"\nlabel: \"shop\"\nowner: \"Alex\"\nrepos:\n  - \"/work/shop\"\n");
    desk.refused(&["work", "set", "build-with-ai"], "--goal");
    desk.refused(&["work", "set", "build-with-ai", "--goal", "two\nlines"], "one line");
    desk.ok(&["work", "set", "build-with-ai", "--goal", "It is \"live\": really"]);
    desk.ok(&["work", "park", "build-with-ai", "--note", "Holiday"]);
    desk.ok(&["work", "set", "build-with-ai", "--title", "Build it", "--goal", "It is live"]);
    desk.ok(&["work", "resume", "build-with-ai"]);
    let work = desk.work("build-with-ai");
    assert_eq!((&work["title"], &work["goal"], &work["label"], &work["repos"]), (&json!("Build it"), &json!("It is live"), &json!("shop"), &json!(["/work/shop"])));
    let text = read(&path);
    assert!(text.contains("owner: \"Alex\"\n"), "{text}");
    assert_eq!((text.matches("title:").count(), text.matches("goal:").count(), text.matches("note:").count()), (1, 1, 0), "{text}");
}

fn parallel_new_works_never_pass_the_limit() {
    let desk = Desk::new();
    desk.configure("work:\n  max_active: 4\n");
    let writers: Vec<_> = (0..8).map(|n| spawn(&mut desk.command(&["work", "new", &format!("Work {n}")]))).collect();
    let made = writers.into_iter().map(|child| finish(child, 60)).filter(|done| done.code == EXIT_OK).count();
    assert_eq!(made, 3);
    assert_eq!(desk.ok(&["work", "list", "--json"])["works"].as_array().unwrap().len(), 4);
}

fn finished_work_without_a_goal_does_not_fill_the_limit() {
    let desk = Desk::new();
    desk.ok(&["task", "add", "One", "--status", "done"]);
    desk.configure("work:\n  max_active: 1\n");
    desk.ok(&["work", "new", "Shop", "--goal", "A buyer can pay"]);
    desk.ok(&["task", "add", "Card", "--status", "done", "--work", "shop"]);
    desk.refused(&["work", "new", "Third"], "shop");
    for args in [
        &["task", "add", "Two", "--work", "build-with-ai"][..],
        &["task", "set", "1", "--status", "todo", "--work", "build-with-ai"],
        &["work", "set", "build-with-ai", "--goal", "It is live"],
    ] {
        desk.refused(args, "the limit is 1");
    }
    desk.ok(&["task", "add", "Two", "--status", "done", "--work", "build-with-ai"]);
    desk.ok(&["work", "close", "shop", "--outcome", "done"]);
    desk.ok(&["task", "add", "Three", "--work", "build-with-ai"]);
    desk.refused(&["work", "new", "Third"], "build-with-ai");
}

fn an_active_state_can_be_written_by_hand() {
    let desk = Desk::new();
    let path = desk.file("work.yaml");
    for state in ["state: active\n", "state:\n"] {
        write(&path, &format!("title: \"Build with AI\"\n{state}"));
        assert_eq!(desk.work("build-with-ai")["state"], json!("active"), "{state:?}");
    }
    desk.ok(&["work", "park", "build-with-ai", "--note", "Later"]);
    assert_eq!(read(&path).matches("state:").count(), 1);
    write(&path, "title: \"Build with AI\"\nstate: paused\n");
    let done = run(&mut desk.command(&["work", "list"]));
    assert!(done.stderr.contains("remove the line"), "{done:?}");
}

fn edits_of_a_person_reach_the_history_before_a_change() {
    let desk = Desk::new();
    let path = desk.file("work.yaml");
    write(&path, "title: \"Build with AI\"\nnote: \"my own remark\"\n");
    desk.ok(&["work", "park", "build-with-ai", "--note", "Later"]);
    desk.ok(&["work", "resume", "build-with-ai"]);
    assert!(git(&desk.root(), &["log", "-p"]).contains("my own remark"));
}

fn a_form_that_cannot_be_changed_safely_is_refused_without_a_log_entry() {
    let desk = Desk::new();
    let path = desk.file("work.yaml");
    for text in [
        "title: \"Build with AI\"\n\"note\": \"mine\"\n",
        "title: \"Build with AI\"\nrepos:\n  - \"/work/shop\"\nnote:\n  - \"remember\"\n",
    ] {
        write(&path, text);
        for args in [&["work", "park", "build-with-ai", "--note", "no"][..], &["work", "close", "build-with-ai", "--outcome", "dropped", "--note", "no"]] {
            let done = run(&mut desk.command(args));
            assert_eq!(done.code, EXIT_ERROR, "{text:?}: {done:?}");
            assert!(done.stderr.contains("work.yaml") && done.stderr.contains("by hand"), "{done:?}");
        }
        assert_eq!(read(&path), text);
        assert!(!desk.file("log.jsonl").exists());
    }
    write(&path, "title: \"Build with AI\"\n\"state\": \"parked\"\n");
    assert_eq!(run(&mut desk.command(&["work", "resume", "build-with-ai"])).code, EXIT_ERROR);
}

fn no_place_for_a_config_means_no_rules() {
    let desk = Desk::new();
    let mut command = desk.command(&["work", "new", "Shop"]);
    command.env_remove("HOME").env_remove("XDG_CONFIG_HOME").env_remove(CONFIG_ENV);
    assert_eq!(run(&mut command).code, EXIT_OK);
    desk.configure("work:\n  max_active: none\n");
    desk.refused(&["work", "new", "Third"], "max_active");
}

fn a_damaged_task_blocks_no_new_work_and_no_drop() {
    let desk = Desk::new();
    desk.ok(&["task", "add", "One"]);
    write(&desk.file("tasks/1.yaml"), "status: todo\n");
    desk.configure("work:\n  max_active: 2\n");
    desk.ok(&["work", "new", "Shop"]);
    desk.refused(&["work", "new", "Third"], "its tasks cannot be read");
    let done = run(&mut desk.command(&["work", "close", "build-with-ai", "--outcome", "done"]));
    assert_eq!(done.code, EXIT_ERROR);
    assert_eq!(run(&mut desk.command(&["work", "close", "build-with-ai", "--outcome", "dropped", "--note", "Broken"])).code, EXIT_OK);
}

fn the_list_says_what_comes_next_and_that_a_work_is_parked() {
    let desk = Desk::new();
    desk.ok(&["task", "add", "One", "--status", "doing", "--next", "Check the balance"]);
    desk.ok(&["work", "park", "build-with-ai", "--note", "Later"]);
    let text = run(&mut desk.command(&["task", "list"])).stdout;
    assert_eq!(text, "Build with AI: 0 of 1 done, parked: Later\n   1  doing  One\n      next: Check the balance\n");
    let whole = run(desk.command(&["task", "list"]).env("SENPAI_WORK", "{\"work\": \"build-with-ai\"}"));
    assert!(whole.stderr.contains("such as shop-checkout"), "{whole:?}");
}

fn help_and_usage_errors() {
    let tmp = TempDir::new();
    let call = |args: &[&str]| run(senpai(args).env(HOME_ENV, tmp.path().join("senpai")).env_remove("SENPAI_WORK"));
    for args in [&["work", "--help"][..], &["task", "-h"], &["work", "new", "--help"], &["task", "sketch", "--help"]] {
        let help = call(args);
        assert_eq!(help.code, EXIT_OK);
        assert!(help.stdout.starts_with(&format!("usage: senpai {}", args[0])), "{help:?}");
    }
    for args in [&["work"][..], &["task"], &["work", "drop"], &["task", "bogus", "--help"], &["task", "add"], &["task", "add", "a", "b"], &["task", "add", "a", "--color", "red"], &["task", "add", "a", "--status"], &["work", "new", "a", "--status", "done"], &["task", "add", "a", "--status", "todo", "--status", "done"]] {
        let done = call(args);
        assert_eq!(done.code, EXIT_ERROR, "{args:?}: {done:?}");
        assert!(done.stderr.contains("usage: senpai "), "{args:?}: {done:?}");
    }
    let unnamed = call(&["task", "list"]);
    assert_eq!(unnamed.code, EXIT_ERROR);
    assert!(unnamed.stderr.contains("SENPAI_WORK"), "{unnamed:?}");
    assert!(!Path::new(&tmp.path().join("senpai")).exists());
}
