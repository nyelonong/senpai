use crate::support::*;
use crate::work::Desk;

#[cfg(not(target_os = "macos"))]
pub const TESTS: &[(&str, fn())] = &[("the_list_says_that_it_needs_macos", the_list_says_that_it_needs_macos)];

#[cfg(target_os = "macos")]
pub const TESTS: &[(&str, fn())] = &[
    ("a_service_is_marked_when_its_terminal_closes", macos::a_service_is_marked_when_its_terminal_closes),
    ("a_service_names_the_agent_that_started_it", macos::a_service_names_the_agent_that_started_it),
    ("a_kept_service_stays_kept_when_it_starts_again", macos::a_kept_service_stays_kept_when_it_starts_again),
    ("a_program_without_a_port_is_kept_until_it_ends", macos::a_program_without_a_port_is_kept_until_it_ends),
    ("a_wrong_keep_request_changes_nothing", macos::a_wrong_keep_request_changes_nothing),
    ("a_damaged_list_of_kept_programs_is_not_replaced", macos::a_damaged_list_of_kept_programs_is_not_replaced),
    ("an_agent_without_a_report_for_days_is_marked", macos::an_agent_without_a_report_for_days_is_marked),
    ("a_program_with_an_owner_ends_when_asked", macos::a_program_with_an_owner_ends_when_asked),
    ("a_program_that_ignores_the_question_ends_only_by_force", macos::a_program_that_ignores_the_question_ends_only_by_force),
    ("an_agent_is_never_stopped", macos::an_agent_is_never_stopped),
    ("a_wrong_stop_request_stops_nothing", macos::a_wrong_stop_request_stops_nothing),
    ("the_list_shows_no_command_line", macos::the_list_shows_no_command_line),
];

struct Running {
    desk: Desk,
    base: String,
}

impl Running {
    fn new(config: &str) -> Self {
        let desk = Desk::new();
        desk.configure(config);
        let page = desk.ok(&["open"])["url"].as_str().unwrap().to_string();
        Self { desk, base: page.strip_suffix("work/").unwrap().to_string() }
    }

    fn answer(&self) -> Response {
        get(&format!("{}api/running", self.base))
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        run(&mut self.desk.command(&["serve", "--stop"]));
    }
}

#[cfg(not(target_os = "macos"))]
fn the_list_says_that_it_needs_macos() {
    let answer = Running::new("").answer();
    assert_eq!(answer.status, 500);
    assert!(answer.json()["error"].as_str().unwrap().contains("macOS"), "{}", answer.text());
}

#[cfg(target_os = "macos")]
mod macos {
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command};

    use super::*;

    const LISTEN: &str = r#"use IO::Socket::INET; use POSIX; $SIG{HUP} = "IGNORE"; $SIG{TERM} = "IGNORE" if $ENV{DEAF}; POSIX::setsid() if $ENV{ALONE};
        my $s = IO::Socket::INET->new(Listen => 1, LocalAddr => "127.0.0.1", LocalPort => $ENV{PORT} || 0, ReuseAddr => 1) or die $! unless $ENV{NO_PORT};
        open(my $f, ">", "$ENV{SAID}.part"); print $f "$$ ", ($s ? $s->sockport : 0), "\n"; close $f; rename "$ENV{SAID}.part", $ENV{SAID}; sleep 120"#;

    struct Program {
        pid: i32,
        port: u16,
    }

    impl Program {
        fn from(said: &Path) -> Self {
            let line = wait_for_line(said, 10.0);
            let (pid, port) = line.split_once(' ').unwrap();
            Self { pid: pid.parse().unwrap(), port: port.parse().unwrap() }
        }

        fn stop(self) {}
    }

    impl Drop for Program {
        fn drop(&mut self) {
            // SAFETY: kill only sends a signal, here to a process of this test.
            unsafe { libc::kill(self.pid, libc::SIGKILL) };
        }
    }

    struct Ended(Child);

    impl Drop for Ended {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    impl Running {
        /// The name is unique, because every test sees all programs of the user.
        fn project(&self, name: &str) -> PathBuf {
            let base = self.desk.tmp.path();
            make_repo(base, &format!("{name}-{}", base.file_name().unwrap().to_string_lossy()))
        }

        fn programs(&self, project: &Path) -> Vec<Value> {
            let project = project.file_name().unwrap().to_string_lossy();
            let answer = self.answer();
            assert_eq!(answer.status, 200, "{}", answer.text());
            let answer = answer.json();
            let found = answer["projects"].as_array().unwrap().iter().filter(|shown| shown["name"] == json!(project));
            found.flat_map(|project| project["programs"].as_array().unwrap().clone()).collect()
        }

        fn only(&self, project: &Path) -> Value {
            let programs = self.programs(project);
            assert_eq!(programs.len(), 1, "{programs:?}");
            programs[0].clone()
        }

        fn keep(&self, program: &Value, keep: bool) {
            let answer = post(&format!("{}api/running/keep", self.base), &json!({"id": program["id"], "keep": keep}));
            assert_eq!(answer.status, 204, "{}", answer.text());
        }

        fn stop(&self, program: &Value, force: bool) -> Response {
            post(&format!("{}api/running/stop", self.base), &json!({"id": program["id"], "force": force}))
        }

        fn said(&self) -> PathBuf {
            let said = self.desk.tmp.path().join("said");
            let _ = std::fs::remove_file(&said);
            said
        }

        fn start_alone(&self, folder: &Path, env: &[(&str, &str)]) -> Program {
            let said = self.said();
            let mut shell = Command::new("/bin/sh");
            shell.args(["-c", r#"/usr/bin/perl -e "$0" secret-password > /dev/null 2>&1 &"#, LISTEN]).current_dir(folder);
            isolate(&mut shell).env("SAID", &said).env("ALONE", "1").envs(env.iter().copied());
            assert!(shell.status().unwrap().success());
            Program::from(&said)
        }

        fn start_agent(&self, folder: &Path, command: &str) -> Ended {
            let claude = self.desk.tmp.path().join("claude");
            if !claude.exists() {
                std::os::unix::fs::symlink("/bin/bash", &claude).unwrap();
            }
            let mut agent = Command::new(claude);
            agent.args(["-c", command, LISTEN]).current_dir(folder);
            Ended(spawn(isolate(&mut agent).env("SAID", self.said())))
        }
    }

    pub fn a_service_is_marked_when_its_terminal_closes() {
        let running = Running::new("");
        let shop = running.project("shop");
        let said = running.said();
        let mut terminal = Command::new("/usr/bin/script");
        terminal.args(["-q", "/dev/null", "/bin/sh", "-c", r#"/usr/bin/perl -e "$0" & wait"#, LISTEN]).current_dir(&shop);
        let terminal = Ended(spawn(isolate(&mut terminal).env("SAID", &said)));
        let service = Program::from(&said);
        let shown = running.only(&shop);
        assert_eq!((&shown["kind"], &shown["ports"], &shown["check"]), (&json!("service"), &json!([service.port]), &Value::Null), "{shown}");
        assert_ne!(shown["owner"], Value::Null);
        assert!(shown["memory"].as_u64().unwrap() > 0);

        drop(terminal);
        let shown = wait_for(5.0, "the mark", || Some(running.only(&shop)).filter(|shown| !shown["check"].is_null()));
        assert_eq!((&shown["check"], &shown["owner"]), (&json!("no-owner"), &Value::Null));
    }

    pub fn a_service_names_the_agent_that_started_it() {
        let running = Running::new("");
        let shop = running.project("shop");
        let books = running.project("books");
        let agent = running.start_agent(&shop, &format!(r#"ALONE=1 /bin/sh -c 'cd "$1" && exec /usr/bin/perl -e "$0"' "$0" '{}' & wait"#, books.display()));
        let service = Program::from(&running.desk.tmp.path().join("said"));
        let (shown, starter) = (running.only(&books), running.only(&shop));
        assert_eq!((&shown["ports"], &shown["owner"], &shown["check"]), (&json!([service.port]), &json!("Claude Code"), &Value::Null));
        assert_eq!((&starter["name"], &starter["kind"]), (&json!("Claude Code"), &json!("agent")));
        drop(agent);
        assert_eq!(running.only(&books)["check"], json!("no-owner"));
        assert!(running.programs(&shop).is_empty());
    }

    pub fn a_kept_service_stays_kept_when_it_starts_again() {
        let running = Running::new("");
        let shop = running.project("shop");
        let service = running.start_alone(&shop, &[]);
        let port = service.port.to_string();
        let shown = running.only(&shop);
        assert_eq!((&shown["check"], &shown["kept"]), (&json!("no-owner"), &json!(false)));
        running.keep(&shown, true);
        let shown = running.only(&shop);
        assert_eq!((&shown["check"], &shown["kept"]), (&Value::Null, &json!(true)));

        service.stop();
        let _again = running.start_alone(&shop, &[("PORT", &port)]);
        let again = wait_for(5.0, "the new process", || running.programs(&shop).into_iter().find(|program| program["id"] != shown["id"]));
        assert_eq!((&again["check"], &again["kept"]), (&Value::Null, &json!(true)));
        running.keep(&again, false);
        assert_eq!(running.only(&shop)["check"], json!("no-owner"));
    }

    pub fn a_program_without_a_port_is_kept_until_it_ends() {
        let running = Running::new("");
        let shop = running.project("shop");
        let _first = running.start_alone(&shop, &[("NO_PORT", "1")]);
        let first = running.only(&shop);
        assert_eq!((&first["kind"], &first["owner"], &first["check"]), (&json!("other"), &Value::Null, &Value::Null), "a new helper can still end");
        running.keep(&first, true);
        let _second = running.start_alone(&shop, &[("NO_PORT", "1")]);
        for program in running.programs(&shop) {
            assert_eq!(program["kept"], json!(program["id"] == first["id"]), "{program}");
        }
    }

    pub fn a_wrong_keep_request_changes_nothing() {
        let running = Running::new("");
        let shop = running.project("shop");
        let _service = running.start_alone(&shop, &[]);
        let id = running.only(&shop)["id"].clone();
        let url = format!("{}api/running/keep", running.base);
        assert_eq!(post(&url, &json!({"id": "1-1", "keep": true})).status, 404, "a process that ended");
        for wrong in [json!({}), json!([]), json!({"id": id}), json!({"id": id, "keep": "yes"})] {
            assert_eq!(post(&url, &wrong).status, 400, "{wrong}");
        }
        assert_eq!(post_bytes(&url, b"{").status, 400);
        assert_eq!(get(&url).status, 404);
        assert_eq!(running.only(&shop)["check"], json!("no-owner"));
    }

    pub fn a_damaged_list_of_kept_programs_is_not_replaced() {
        let running = Running::new("");
        let shop = running.project("shop");
        let _service = running.start_alone(&shop, &[]);
        let kept = running.desk.home().join("kept.json");
        write(&kept, "[\"one\", 2]");
        let shown = running.only(&shop);
        assert_eq!(shown["check"], json!("no-owner"), "the list itself still works");
        let refused = post(&format!("{}api/running/keep", running.base), &json!({"id": shown["id"], "keep": true}));
        assert_eq!(refused.status, 500);
        assert!(refused.text().contains("kept.json is damaged"), "{}", refused.text());
        assert_eq!(read(&kept), "[\"one\", 2]");
    }

    pub fn an_agent_without_a_report_for_days_is_marked() {
        for (config, days, expected) in
            [("", 2, Value::Null), ("", 4, json!("old-session")), ("running:\n  old_session_days: 1\n", 2, json!("old-session"))]
        {
            let running = Running::new(config);
            let shop = running.project("shop");
            let _agent = running.start_agent(&shop, "/usr/bin/perl -e 'sleep 1 while getppid != 1'; :");
            let shown = wait_for(5.0, "the agent", || running.programs(&shop).into_iter().find(|program| program["kind"] == json!("agent")));
            assert_eq!(shown["check"], Value::Null);
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
            let report = json!({"agent": "claude", "session": "one", "askers": [], "folder": shop, "state": "done", "at": now - days * 86400, "target": null});
            write(&running.desk.home().join("agents").join(shown["id"].as_str().unwrap()), &report.to_string());
            assert_eq!(running.only(&shop)["check"], expected, "{config:?} {days}");
        }
    }

    pub fn a_program_with_an_owner_ends_when_asked() {
        let running = Running::new("");
        let shop = running.project("shop");
        let _agent = running.start_agent(&shop, r#"/usr/bin/perl -e "$0" & wait; sleep 60; :"#);
        let _service = Program::from(&running.desk.tmp.path().join("said"));
        let shown = running.programs(&shop);
        let service = shown.iter().find(|program| program["kind"] == json!("service")).unwrap();
        assert_eq!(service["owner"], json!("Claude Code"));
        let answer = running.stop(service, false);
        assert_eq!((answer.status, answer.json()), (200, json!({"ended": true})));
        let left = running.programs(&shop);
        assert!(left.iter().all(|program| program["id"] != service["id"]), "{left:?}");
        assert!(left.iter().any(|program| program["kind"] == json!("agent")), "the agent still runs: {left:?}");
        assert_eq!(running.stop(service, false).status, 404, "it ended before");
    }

    pub fn a_program_that_ignores_the_question_ends_only_by_force() {
        let running = Running::new("");
        let shop = running.project("shop");
        let _service = running.start_alone(&shop, &[("DEAF", "1")]);
        let shown = running.only(&shop);
        let answer = running.stop(&shown, false);
        assert_eq!((answer.status, answer.json()), (200, json!({"ended": false})));
        assert_eq!(running.only(&shop)["id"], shown["id"]);
        let answer = running.stop(&shown, true);
        assert_eq!((answer.status, answer.json()), (200, json!({"ended": true})));
        assert!(running.programs(&shop).is_empty());
    }

    pub fn an_agent_is_never_stopped() {
        let running = Running::new("");
        let shop = running.project("shop");
        let _agent = running.start_agent(&shop, "sleep 60; :");
        let find = || running.programs(&shop).into_iter().find(|program| program["kind"] == json!("agent"));
        let agent = wait_for(5.0, "the agent", find);
        for force in [false, true] {
            let refused = running.stop(&agent, force);
            assert_eq!(refused.status, 403, "{}", refused.text());
            assert!(refused.text().contains("agent"), "{}", refused.text());
        }
        assert_eq!(find().map(|program| program["id"].clone()), Some(agent["id"].clone()));
    }

    pub fn a_wrong_stop_request_stops_nothing() {
        let running = Running::new("");
        let shop = running.project("shop");
        let _service = running.start_alone(&shop, &[]);
        let id = running.only(&shop)["id"].as_str().unwrap().to_string();
        let (pid, started) = id.split_once('-').unwrap();
        let earlier = format!("{pid}-{}", started.parse::<u64>().unwrap() - 1);
        for force in [false, true] {
            assert_eq!(running.stop(&json!({"id": earlier}), force).status, 404, "another program had this number before");
        }
        let url = format!("{}api/running/stop", running.base);
        for wrong in [json!({}), json!([]), json!({"id": id}), json!({"id": id, "force": "yes"}), json!({"id": pid, "force": 1})] {
            assert_eq!(post(&url, &wrong).status, 400, "{wrong}");
        }
        assert_eq!(get(&url).status, 404);
        assert_eq!(running.only(&shop)["id"], json!(id));
    }

    pub fn the_list_shows_no_command_line() {
        let running = Running::new("");
        let shop = running.project("shop");
        let _service = running.start_alone(&shop, &[]);
        assert_eq!(running.programs(&shop).len(), 1);
        assert!(!running.answer().text().contains("secret-password"));
    }
}
