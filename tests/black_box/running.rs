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
    ("a_program_ends_with_everything_below_it", macos::a_program_ends_with_everything_below_it),
    ("a_program_that_starts_during_the_stop_ends_too", macos::a_program_that_starts_during_the_stop_ends_too),
    ("a_program_of_root_below_another_is_named_and_ends", macos::a_program_of_root_below_another_is_named_and_ends),
    ("an_agent_that_starts_during_the_stop_is_not_stopped", macos::an_agent_that_starts_during_the_stop_is_not_stopped),
    ("what_ignores_the_question_below_a_program_ends_only_by_force", macos::what_ignores_the_question_below_a_program_ends_only_by_force),
    ("an_agent_is_never_stopped", macos::an_agent_is_never_stopped),
    ("a_wrong_stop_request_stops_nothing", macos::a_wrong_stop_request_stops_nothing),
    ("the_list_shows_no_command_line", macos::the_list_shows_no_command_line),
    ("a_container_is_in_the_project_of_its_compose_file", macos::a_container_is_in_the_project_of_its_compose_file),
    ("a_container_left_on_is_marked_until_it_is_kept", macos::a_container_left_on_is_marked_until_it_is_kept),
    ("a_container_ends_when_docker_is_asked", macos::a_container_ends_when_docker_is_asked),
    ("a_container_that_ignores_the_question_ends_only_by_force", macos::a_container_that_ignores_the_question_ends_only_by_force),
    ("the_list_works_when_docker_does_not", macos::the_list_works_when_docker_does_not),
    ("a_container_that_docker_cannot_describe_is_not_reported_as_ended", macos::a_container_that_docker_cannot_describe_is_not_reported_as_ended),
    ("containers_of_one_service_are_told_apart", macos::containers_of_one_service_are_told_apart),
    ("a_simulator_shuts_down_through_simctl", macos::a_simulator_shuts_down_through_simctl),
    ("a_simulator_that_simctl_cannot_shut_down_is_an_error", macos::a_simulator_that_simctl_cannot_shut_down_is_an_error),
];

struct Running {
    desk: Desk,
    base: String,
}

impl Running {
    fn new(config: &str) -> Self {
        Self::with(config, |_, _| ())
    }

    fn with(config: &str, prepare: impl FnOnce(&Desk, &mut std::process::Command)) -> Self {
        let desk = Desk::new();
        desk.configure(config);
        let mut open = desk.command(&["open"]);
        prepare(&desk, &mut open);
        let page = run(&mut open).json()["url"].as_str().unwrap().to_string();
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
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command};
    use std::sync::{Arc, Mutex};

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

        fn force_rest(&self, program: &Value, rest: &Value) -> Response {
            post(&format!("{}api/running/stop", self.base), &json!({"id": program["id"], "force": true, "rest": rest}))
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

        fn agent_program(&self) -> PathBuf {
            let claude = self.desk.tmp.path().join("claude");
            if !claude.exists() {
                std::os::unix::fs::symlink("/bin/bash", &claude).unwrap();
            }
            claude
        }

        fn start_agent(&self, folder: &Path, command: &str) -> Ended {
            let mut agent = Command::new(self.agent_program());
            agent.args(["-c", command, LISTEN]).current_dir(folder);
            Ended(spawn(isolate(&mut agent).env("SAID", self.said())))
        }

        fn start_agent_in_a_terminal(&self, folder: &Path, command: &str) -> Ended {
            let mut terminal = new_terminal(folder);
            terminal.arg(self.agent_program()).args(["-c", command]);
            Ended(spawn(&mut terminal))
        }
    }

    /// Apart from the terminal of the test run, or `script` is a program of the project too.
    fn new_terminal(folder: &Path) -> Command {
        use std::os::unix::process::CommandExt;
        let mut terminal = Command::new("/usr/bin/script");
        isolate(&mut terminal).args(["-q", "/dev/null"]).current_dir(folder);
        // SAFETY: setsid is async-signal-safe and touches no Rust state.
        unsafe {
            terminal.pre_exec(|| match libc::setsid() {
                -1 => Err(std::io::Error::last_os_error()),
                _ => Ok(()),
            })
        };
        terminal
    }

    pub fn a_service_is_marked_when_its_terminal_closes() {
        let running = Running::new("");
        let shop = running.project("shop");
        let said = running.said();
        let mut terminal = new_terminal(&shop);
        terminal.args(["/bin/sh", "-c", r#"/usr/bin/perl -e "$0" & wait"#, LISTEN]);
        let terminal = Ended(spawn(terminal.env("SAID", &said)));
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
            let _terminal = running.start_agent_in_a_terminal(&shop, "echo $$ > pid; /usr/bin/perl -e 'sleep 1 while getppid != 1'; :");
            let agent = wait_for_line(&shop.join("pid"), 10.0).trim().parse::<i32>().unwrap();
            // Its child has the name of the agent too until it becomes `perl`.
            let shown = wait_for(5.0, "the agent alone", || {
                let mut shown = running.programs(&shop);
                (pids(&shown) == [agent]).then(|| shown.remove(0))
            });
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
        assert_eq!((answer.status, &answer.json()["ended"]), (200, &json!(false)));
        assert_eq!(running.only(&shop)["id"], shown["id"]);
        let answer = running.stop(&shown, true);
        assert_eq!((answer.status, answer.json()), (200, json!({"ended": true})));
        assert!(running.programs(&shop).is_empty());
    }

    const SLEEP: &str = r#"$SIG{TERM} = "IGNORE" if $ENV{DEAF}; open(my $f, ">", "$ENV{SAID}-$ARGV[0]"); print $f "$$ 0\n"; close $f; sleep 60"#;

    fn start_xargs_from_an_agent_in_books(running: &Running, folder: &Path, env: &[(&str, &str)]) -> (Ended, [Program; 3]) {
        let claude = running.desk.tmp.path().join("claude");
        std::os::unix::fs::symlink("/bin/bash", &claude).unwrap();
        let mut agent = Command::new(claude);
        let command = r#"/usr/bin/perl -e "$0" beside & /bin/sh -c 'cd "$1"; echo 1 2 | /usr/bin/xargs -n1 -P2 /usr/bin/perl -e "$0"' "$0" "$1" & wait; sleep 60; :"#;
        agent.args(["-c", command, SLEEP]).arg(folder).current_dir(running.project("books"));
        let said = running.said();
        let agent = Ended(spawn(isolate(&mut agent).env("SAID", &said).envs(env.iter().copied())));
        let started = ["beside", "1", "2"].map(|name| Program::from(&said.with_file_name(format!("said-{name}"))));
        (agent, started)
    }

    fn pids(programs: &[Value]) -> Vec<i32> {
        programs.iter().map(|program| program["id"].as_str().unwrap().split_once('-').unwrap().0.parse().unwrap()).collect()
    }

    fn is_alive(program: &Program) -> bool {
        // `ps` also lists a process that is a zombie (Z) or that is exiting (E). Neither runs again.
        let state = run(Command::new("/bin/ps").args(["-o", "stat=", "-p", &program.pid.to_string()])).stdout;
        !state.trim().is_empty() && !state.contains(['Z', 'E'])
    }

    pub fn a_program_ends_with_everything_below_it() {
        let running = Running::new("");
        let shop = running.project("shop");
        let (_agent, [beside, first, second]) = start_xargs_from_an_agent_in_books(&running, &shop, &[]);
        let xargs = running.only(&shop);
        let inside = xargs["inside"].as_array().unwrap();
        assert_eq!((&xargs["name"], inside.len(), &inside[0]["count"]), (&json!("xargs"), 1, &json!(2)), "{xargs}");

        let answer = running.stop(&xargs, false);
        assert_eq!((answer.status, answer.json()), (200, json!({"ended": true})));
        assert_eq!((is_alive(&first), is_alive(&second)), (false, false));
        assert!(is_alive(&beside), "it is in the same process group, but not below xargs");
        assert!(running.programs(&shop).is_empty());
    }

    pub fn what_ignores_the_question_below_a_program_ends_only_by_force() {
        let running = Running::new("");
        let shop = running.project("shop");
        let (_agent, [beside, first, second]) = start_xargs_from_an_agent_in_books(&running, &shop, &[("DEAF", "1")]);
        let xargs = running.only(&shop);
        let answer = running.stop(&xargs, false);
        let (status, answer) = (answer.status, answer.json());
        assert_eq!((status, &answer["ended"]), (200, &json!(false)));
        let mut left = pids(&running.programs(&shop));
        left.sort_unstable();
        let mut expected = [first.pid, second.pid];
        expected.sort_unstable();
        assert_eq!(left, expected, "xargs itself ended");

        assert_eq!(running.stop(&xargs, true).status, 404, "a force that does not say which stop it follows");
        assert_eq!(running.force_rest(&xargs, &json!("1-1 9")).status, 404, "a stop that senpai does not know");
        assert!(is_alive(&first) && is_alive(&second));
        let forced = running.force_rest(&xargs, &answer["rest"]);
        assert_eq!((forced.status, forced.json()), (200, json!({"ended": true})));
        assert_eq!((is_alive(&first), is_alive(&second), is_alive(&beside)), (false, false, true));
        assert_eq!(running.force_rest(&xargs, &answer["rest"]).status, 404, "nothing of it is left");
    }

    /// Runs `script` with `$0` as a perl program that says its number in the file `$SAID-<argument>`.
    fn start_wrapped(running: &Running, folder: &Path, script: &str) {
        let mut shell = Command::new("/bin/sh");
        let wrapper = r#"system("/bin/sh", "-c", @ARGV)"#;
        shell.args(["-c", r#"/usr/bin/perl -e "$0" "$1" "$2" > /dev/null 2>&1 &"#, wrapper, script, SLEEP]).current_dir(folder);
        assert!(isolate(&mut shell).env("SAID", running.said()).env("BASE", running.desk.tmp.path()).status().unwrap().success());
    }

    fn said_by(running: &Running, name: &str) -> Program {
        Program::from(&running.desk.tmp.path().join(format!("said-{name}")))
    }

    pub fn a_program_that_starts_during_the_stop_ends_too() {
        let running = Running::new("");
        let shop = running.project("shop");
        start_wrapped(&running, &shop, r#"/usr/bin/perl -e "$0" first; /usr/bin/perl -e "$0" second; :"#);
        let first = said_by(&running, "first");
        let shown = running.only(&shop);
        let base = running.desk.tmp.path().to_path_buf();
        let end_first = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(400));
            drop(first);
            Program::from(&base.join("said-second"))
        });
        let answer = running.stop(&shown, false);
        assert_eq!((answer.status, answer.json()), (200, json!({"ended": true})));
        assert!(!is_alive(&end_first.join().unwrap()), "its parent was asked only after it started");
    }

    pub fn a_program_of_root_below_another_is_named_and_ends() {
        let running = Running::new("");
        let shop = running.project("shop");
        start_wrapped(&running, &shop, r#"cd /; /usr/bin/top -l 0 -s 60 & echo "$! 0" > "$SAID-top"; wait"#);
        let top = said_by(&running, "top");
        let is_named = |shown: &Value| shown["ends"].as_array().unwrap().iter().any(|end| end["name"] == json!("top"));
        let shown = wait_for(5.0, "top", || Some(running.only(&shop)).filter(is_named));
        let answer = running.stop(&shown, false);
        assert_eq!((answer.status, answer.json()), (200, json!({"ended": true})));
        assert!(!is_alive(&top));
    }

    pub fn an_agent_that_starts_during_the_stop_is_not_stopped() {
        let running = Running::new("");
        let shop = running.project("shop");
        std::os::unix::fs::symlink("/bin/bash", running.desk.tmp.path().join("claude")).unwrap();
        let script = r#"/usr/bin/perl -e "$0" first; "$BASE/claude" -c 'echo "$$ 0" > "$SAID-agent"; sleep 30; :'; :"#;
        start_wrapped(&running, &shop, script);
        let first = said_by(&running, "first");
        let shown = running.only(&shop);
        let end_first = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(400));
            drop(first);
        });
        let answer = running.stop(&shown, false);
        end_first.join().unwrap();
        let agent = said_by(&running, "agent");
        let answer = answer.json();
        assert_eq!(answer["ended"], json!(false));
        assert!(is_alive(&agent));
        let forced = running.force_rest(&shown, &answer["rest"]);
        assert_eq!(forced.status, 403, "{}", forced.text());
        assert!(is_alive(&agent));
    }

    pub fn an_agent_is_never_stopped() {
        let running = Running::new("");
        let shop = running.project("shop");
        let started = running.start_agent(&shop, "sleep 60; :");
        let find = || running.programs(&shop).into_iter().find(|program| pids(std::slice::from_ref(program)) == [started.0.id() as i32]);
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

    const DAY: u64 = 86400;

    fn days_ago(days: u64) -> String {
        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() - days * DAY;
        let done = run(Command::new("/bin/date").args(["-u", "-r", &at.to_string(), "+%Y-%m-%dT%H:%M:%S.844721503Z"]));
        done.stdout.trim().to_string()
    }

    #[derive(Clone)]
    struct Container {
        id: &'static str,
        name: &'static str,
        compose: Option<(&'static str, PathBuf)>,
        started: String,
        is_deaf: bool,
        is_broken: bool,
    }

    impl Container {
        fn new(id: &'static str, name: &'static str, compose: Option<(&'static str, &Path)>, days: u64) -> Self {
            Self { id, name, compose: compose.map(|(service, folder)| (service, folder.to_path_buf())), started: days_ago(days), is_deaf: false, is_broken: false }
        }

        fn listed(&self) -> Value {
            let labels = self.compose.as_ref().map_or(json!({}), |(service, folder)| {
                json!({"com.docker.compose.service": service, "com.docker.compose.project.working_dir": folder})
            });
            let port = |ip: &str| json!({"IP": ip, "PrivatePort": 5432, "PublicPort": 15432, "Type": "tcp"});
            json!({"Id": self.id, "Names": [format!("/{}", self.name)], "Image": "registry.example/shop/postgres:15-alpine", "Labels": labels,
                "Ports": [port("0.0.0.0"), {"PrivatePort": 9009, "Type": "tcp"}, port("::")], "State": "running"})
        }
    }

    #[derive(Clone, Default)]
    struct Docker {
        containers: Arc<Mutex<Vec<Container>>>,
        orders: Arc<Mutex<Vec<String>>>,
    }

    impl Docker {
        fn start(&self, folder: &Path) -> String {
            let socket = folder.join("docker.sock");
            let listener = UnixListener::bind(&socket).unwrap();
            let docker = self.clone();
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    let docker = docker.clone();
                    std::thread::spawn(move || docker.serve(stream.unwrap()));
                }
            });
            format!("unix://{}", socket.display())
        }

        fn set(&self, containers: &[Container]) {
            *self.containers.lock().unwrap() = containers.to_vec();
        }

        fn orders(&self) -> Vec<String> {
            self.orders.lock().unwrap().clone()
        }

        fn serve(&self, mut stream: UnixStream) {
            let mut lines = BufReader::new(stream.try_clone().unwrap()).lines().map_while(Result::ok);
            let first = lines.next().unwrap_or_default();
            let target = first.rsplit_once(' ').map_or("", |(target, _)| target).to_string();
            lines.take_while(|line| !line.is_empty()).for_each(drop);
            let (status, body) = self.answer(&target);
            let _ = write!(stream, "HTTP/1.1 {status} Answer\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{body}\r\n0\r\n\r\n", body.len());
        }

        fn answer(&self, target: &str) -> (u16, String) {
            if target == "GET /containers/json" {
                let listed = self.containers.lock().unwrap().iter().map(Container::listed).collect::<Vec<_>>();
                return (200, json!(listed).to_string());
            }
            let known = self.containers.lock().unwrap().iter().find(|container| target.contains(&format!("/containers/{}/", container.id))).cloned();
            let Some(container) = known else { return (404, json!({"message": "No such container"}).to_string()) };
            if container.is_broken {
                return (500, json!({"message": "driver failed"}).to_string());
            }
            if target.starts_with("POST ") {
                self.orders.lock().unwrap().push(target.to_string());
                while container.is_deaf && target.contains("/stop") {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                }
                self.containers.lock().unwrap().retain(|other| other.id != container.id);
                return (204, String::new());
            }
            let stats = json!({"memory_stats": {"usage": 5000, "stats": {"inactive_file": 1000}}});
            let details = json!({"State": {"StartedAt": container.started, "Running": true}, "HostConfig": {"AutoRemove": container.compose.is_none()},
                "Config": {"Env": ["PASSWORD=secret-password"]}});
            (200, if target.contains("/stats") { stats } else { details }.to_string())
        }
    }

    impl Running {
        fn with_docker(config: &str, docker: &Docker) -> Self {
            Self::with(config, |desk, open| {
                open.env(DOCKER_ENV, docker.start(desk.tmp.path()));
            })
        }

        fn named(&self, name: &str) -> Option<Value> {
            let answer = self.answer().json();
            let outside = answer["projects"].as_array().unwrap().iter().find(|project| project["name"] == json!("Not in a project"))?.clone();
            outside["programs"].as_array().unwrap().iter().find(|program| program["name"] == json!(name)).cloned()
        }
    }

    pub fn a_container_is_in_the_project_of_its_compose_file() {
        let docker = Docker::default();
        let running = Running::with_docker("", &docker);
        let shop = running.project("shop");
        docker.set(&[Container::new("a1", "shop-db-1", Some(("db", &shop)), 0), Container::new("b2", "quiet_fox", None, 0)]);
        let shown = running.only(&shop);
        for (key, expected) in [
            ("name", json!("db")), ("container", json!("shop-db-1")), ("kind", json!("container")), ("image", json!("postgres")), ("ports", json!([15432])),
            ("memory", json!(4000)), ("owner", Value::Null), ("check", Value::Null), ("kept", json!(false)), ("deleted", json!(false)),
        ] {
            assert_eq!(shown[key], expected, "{key}: {shown}");
        }
        assert_eq!(running.named("quiet_fox").unwrap()["deleted"], json!(true));
        let answer = running.answer();
        assert_eq!(answer.json()["problems"], json!([]));
        assert!(!answer.text().contains("secret-password"));
    }

    pub fn a_container_left_on_is_marked_until_it_is_kept() {
        let docker = Docker::default();
        let running = Running::with_docker("", &docker);
        let shop = running.project("shop");
        let db = |id| Container::new(id, "shop-db-1", Some(("db", &shop)), 2);
        docker.set(&[db("a1"), Container::new("b2", "shop-web-1", Some(("web", &shop)), 2)]);
        let find = |name: &str| running.programs(&shop).into_iter().find(|program| program["name"] == json!(name)).unwrap();
        assert_eq!(find("db")["check"], json!("left-on"));
        running.keep(&find("db"), true);
        docker.set(&[db("c3"), Container::new("b2", "shop-web-1", Some(("web", &shop)), 2)]);
        assert_eq!((&find("db")["check"], &find("db")["kept"]), (&Value::Null, &json!(true)), "it was created again");
        assert_eq!(find("web")["check"], json!("left-on"));
        running.keep(&find("db"), false);
        assert_eq!(find("db")["check"], json!("left-on"));

        let patient = Running::with_docker("running:\n  left_on_days: 3\n", &docker);
        let shown = patient.programs(&shop);
        assert!(shown.len() == 2 && shown.iter().all(|program| program["check"].is_null()), "{shown:?}");
    }

    pub fn a_container_ends_when_docker_is_asked() {
        let docker = Docker::default();
        let running = Running::with_docker("", &docker);
        let shop = running.project("shop");
        docker.set(&[Container::new("a1", "shop-db-1", Some(("db", &shop)), 1)]);
        let before = running.only(&shop);
        docker.set(&[Container::new("a1", "shop-db-1", Some(("db", &shop)), 0)]);
        assert_eq!(running.stop(&before, false).status, 404, "it started again after the page showed it");
        assert_eq!(docker.orders(), [""; 0]);
        let answer = running.stop(&running.only(&shop), false);
        assert_eq!((answer.status, answer.json()), (200, json!({"ended": true})));
        assert_eq!(docker.orders(), ["POST /containers/a1/stop?t=-1"]);
        assert!(running.programs(&shop).is_empty());
    }

    pub fn a_container_that_ignores_the_question_ends_only_by_force() {
        let docker = Docker::default();
        let running = Running::with_docker("", &docker);
        let shop = running.project("shop");
        docker.set(&[Container { is_deaf: true, ..Container::new("a1", "shop-db-1", Some(("db", &shop)), 0) }]);
        let shown = running.only(&shop);
        assert_eq!(running.stop(&shown, false).json()["ended"], json!(false));
        assert_eq!(running.stop(&shown, true).json(), json!({"ended": true}));
        assert_eq!(docker.orders(), ["POST /containers/a1/stop?t=-1", "POST /containers/a1/kill"]);
    }

    pub fn the_list_works_when_docker_does_not() {
        let running = Running::new("");
        let shop = running.project("shop");
        let _service = running.start_alone(&shop, &[]);
        assert_eq!(running.only(&shop)["kind"], json!("service"));
        assert_eq!(running.answer().json()["problems"], json!([]), "a computer without Docker has no problem");

        let confused = Running::with("", |desk, open| {
            let socket = desk.tmp.path().join("docker.sock");
            let listener = UnixListener::bind(&socket).unwrap();
            std::thread::spawn(move || {
                for mut stream in listener.incoming().map(Result::unwrap) {
                    BufReader::new(&stream).lines().map_while(Result::ok).take_while(|line| !line.is_empty()).for_each(drop);
                    let _ = stream.write_all(b"HTTP/1.0 500 Error\r\n\r\n{\"message\": \"no space\"}");
                }
            });
            open.env(DOCKER_ENV, format!("unix://{}", socket.display()));
        });
        assert_eq!(confused.programs(&shop).len(), 1);
        let problems = confused.answer().json()["problems"].to_string();
        assert!(problems.contains("Docker") && problems.contains("no space"), "{problems}");
    }

    pub fn a_container_that_docker_cannot_describe_is_not_reported_as_ended() {
        let docker = Docker::default();
        let running = Running::with_docker("", &docker);
        let shop = running.project("shop");
        let db = Container::new("a1", "shop-db-1", Some(("db", &shop)), 0);
        docker.set(std::slice::from_ref(&db));
        let shown = running.only(&shop);
        docker.set(&[Container { is_broken: true, ..db }]);
        let problems = running.answer().json()["problems"].to_string();
        assert!(problems.contains("shop-db-1") && problems.contains("driver failed"), "{problems}");
        for force in [false, true] {
            let answer = running.stop(&shown, force);
            assert_eq!(answer.status, 500, "{}", answer.text());
        }
        docker.set(&[]);
        assert_eq!(running.stop(&shown, false).status, 404);
        assert_eq!(running.stop(&json!({"id": "container-a1/../b2-1"}), false).status, 404);
        std::fs::remove_file(running.desk.tmp.path().join("docker.sock")).unwrap();
        assert_eq!(running.stop(&shown, true).status, 500, "without Docker the end is not known");
    }

    pub fn containers_of_one_service_are_told_apart() {
        let docker = Docker::default();
        let running = Running::with_docker("", &docker);
        let shop = running.project("shop");
        let link = running.desk.tmp.path().join("link");
        std::os::unix::fs::symlink(&shop, &link).unwrap();
        docker.set(&[Container::new("a1", "one-db-1", Some(("db", &shop)), 2), Container::new("b2", "two-db-1", Some(("db", &link)), 2),
            Container::new("c3", "three-db-1", Some(("db", running.desk.tmp.path())), 2)]);
        let find = |name: &str| running.programs(&shop).into_iter().find(|program| program["container"] == json!(name)).unwrap();
        running.keep(&find("one-db-1"), true);
        assert_eq!((&find("one-db-1")["kept"], &find("two-db-1")["kept"]), (&json!(true), &json!(false)));
        assert_eq!(find("two-db-1")["check"], json!("left-on"));
        assert!(running.named("three-db-1").is_some(), "no project says which db it is");
    }

    struct Simulator {
        running: Running,
        process: Ended,
        name: String,
    }

    impl Simulator {
        fn boot(device: &str, shutdown: &str) -> Self {
            let device = format!("{device}-{}", std::process::id());
            let name = format!("Phone {device}");
            let running = Running::with("", |desk, open| {
                let bin = desk.tmp.path().join("bin");
                let list = json!({"devices": {"com.apple.CoreSimulator.SimRuntime.iOS-27-3": [{"udid": device, "name": name, "state": "Booted"}]}});
                let body = format!("#!/bin/sh\nPID=$(/bin/cat {})\ncase \"$*\" in\n  'simctl list devices booted -j') echo {} ;;\n  'simctl shutdown {device}') {shutdown} ;;\n  *) exit 9 ;;\nesac\n",
                    shell_quote(&desk.tmp.path().join("pid").to_string_lossy()), shell_quote(&list.to_string()));
                script(&bin.join("xcrun"), &body);
                open.env("PATH", format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()));
            });
            let folder = running.desk.tmp.path();
            let program = folder.join("launchd_sim");
            std::os::unix::fs::symlink("/bin/bash", &program).unwrap();
            let boot = folder.join(format!("Devices/{device}/data/boot.sh"));
            write(&boot, "sleep 60; :");
            let process = Ended(spawn(isolate(Command::new(program).arg(&boot).current_dir("/"))));
            write(&folder.join("pid"), &process.0.id().to_string());
            Self { running, process, name: format!("{name}, iOS 27.3") }
        }

        fn shown(&self) -> Value {
            wait_for(5.0, "the simulator", || self.running.named(&self.name))
        }
    }

    pub fn a_simulator_shuts_down_through_simctl() {
        let simulator = Simulator::boot("DEVICE", "/bin/kill -9 $PID");
        let shown = simulator.shown();
        assert_eq!((&shown["kind"], &shown["owner"], &shown["check"]), (&json!("simulator"), &Value::Null, &Value::Null));
        assert!(shown["memory"].as_u64().unwrap() > 0);
        simulator.running.keep(&shown, true);
        assert_eq!(simulator.shown()["kept"], json!(true));
        let Simulator { running, mut process, name } = simulator;
        let reaper = std::thread::spawn(move || process.0.wait());
        assert_eq!(running.stop(&shown, false).json(), json!({"ended": true}));
        reaper.join().unwrap().unwrap();
        assert!(running.named(&name).is_none());
    }

    pub fn a_simulator_that_simctl_cannot_shut_down_is_an_error() {
        let simulator = Simulator::boot("STUCK", "exit 72");
        let answer = simulator.running.stop(&simulator.shown(), false);
        assert_eq!(answer.status, 500, "{}", answer.text());
        assert!(answer.text().contains("simctl"), "{}", answer.text());
        simulator.shown();
    }
}
