use std::path::PathBuf;

use crate::support::*;
use crate::work::Desk;

pub const TESTS: &[(&str, fn())] = &[
    ("claude_says_when_it_works_asks_and_is_done", claude_says_when_it_works_asks_and_is_done),
    ("pi_says_when_it_works_asks_and_is_done", pi_says_when_it_works_asks_and_is_done),
    ("antigravity_says_when_it_works_asks_and_is_done", antigravity_says_when_it_works_asks_and_is_done),
    ("an_agent_shows_its_project_and_its_task", an_agent_shows_its_project_and_its_task),
    ("the_page_says_told_only_for_an_agent_that_got_the_text", the_page_says_told_only_for_an_agent_that_got_the_text),
    ("a_report_keeps_no_text_of_the_conversation", a_report_keeps_no_text_of_the_conversation),
    ("an_agent_that_ended_without_a_word_is_gone", an_agent_that_ended_without_a_word_is_gone),
    ("many_sessions_that_resume_together_are_all_shown", many_sessions_that_resume_together_are_all_shown),
    ("a_question_stays_until_each_subagent_has_its_answer", a_question_stays_until_each_subagent_has_its_answer),
    ("a_stuck_process_does_not_hold_up_an_agent", a_stuck_process_does_not_hold_up_an_agent),
    ("a_damaged_report_hides_no_other_agent", a_damaged_report_hides_no_other_agent),
    ("a_report_never_disturbs_the_agent", a_report_never_disturbs_the_agent),
];

const NO_SESSION: [&str; 5] = ["SENPAI_WORK", "SENPAI_TASK", "CLAUDE_PROJECT_DIR", "PI_SUBAGENT_CHILD", "CLAUDE_CODE_SESSION_ID"];

struct Agents {
    desk: Desk,
    page: String,
}

impl Agents {
    fn new() -> Self {
        let desk = Desk::new();
        desk.ok(&["task", "add", "Pay button"]);
        let page = desk.ok(&["open"])["url"].as_str().unwrap().to_string();
        Self { desk, page }
    }

    fn command(&self, agent: &str) -> std::process::Command {
        let mut command = self.desk.command(&["session", "report", agent]);
        for name in NO_SESSION {
            command.env_remove(name);
        }
        command
    }

    fn report(&self, agent: &str, event: &Value) -> Run {
        let done = run_with(&mut self.command(agent), Some(event.to_string().as_bytes()), 30);
        assert_eq!((done.code, done.stderr.as_str()), (EXIT_OK, ""), "{event}");
        assert_eq!(done.stdout.trim(), if agent == "claude" { "" } else { "{}" }, "the agent gets no text");
        done
    }

    fn listed(&self) -> Vec<Value> {
        get(&format!("{}api/works", self.page.trim_end_matches("work/"))).json()["agents"].as_array().expect("agents").clone()
    }

    fn files(&self) -> Vec<PathBuf> {
        let Ok(entries) = std::fs::read_dir(self.desk.home().join("agents")) else { return Vec::new() };
        entries.map(|entry| entry.unwrap().path()).filter(|path| !path.ends_with("lock")).collect()
    }

    fn start(&self, event: &Value, seconds: &str) -> std::process::Child {
        let input = self.desk.tmp.path().join(format!("{}.json", event["session_id"].as_str().unwrap()));
        write(&input, &event.to_string());
        let mut agent = std::process::Command::new("perl");
        isolate(&mut agent);
        for name in NO_SESSION {
            agent.env_remove(name);
        }
        let hook = r#""$0" session report claude < "$1"; exit"#;
        agent.args(["-e", "$time = shift; system(@ARGV); sleep $time", seconds, "/bin/sh", "-c", hook]);
        spawn(agent.arg(binary()).arg(&input).env(HOME_ENV, self.desk.home()))
    }

    fn states(&self) -> Vec<String> {
        self.listed().iter().map(|agent| agent["state"].as_str().unwrap().to_string()).collect()
    }

    fn follow(&self, agent: &str, steps: &[(Value, &[&str])]) {
        for (event, states) in steps {
            self.report(agent, event);
            assert_eq!(self.states(), *states, "{event}");
        }
    }
}

impl Drop for Agents {
    fn drop(&mut self) {
        run(&mut self.desk.command(&["serve", "--stop"]));
    }
}

fn claude(name: &str, more: Value) -> Value {
    let mut event = json!({"session_id": "one", "cwd": "/", "hook_event_name": name});
    for (key, value) in more.as_object().unwrap() {
        event[key.as_str()] = value.clone();
    }
    event
}

fn claude_says_when_it_works_asks_and_is_done() {
    Agents::new().follow(
        "claude",
        &[
            (claude("SessionStart", json!({"source": "startup"})), &["ready"]),
            (claude("UserPromptSubmit", json!({})), &["working"]),
            (claude("PreToolUse", json!({"tool_name": "Bash"})), &["working"]),
            (claude("PreToolUse", json!({"tool_name": "AskUserQuestion"})), &["asking"]),
            (claude("PostToolBatch", json!({})), &["working"]),
            (claude("PermissionRequest", json!({"tool_name": "Bash", "agent_id": "helper"})), &["asking"]),
            (claude("Notification", json!({"notification_type": "permission_prompt"})), &["asking"]),
            (claude("SessionStart", json!({"source": "compact"})), &["asking"]),
            (claude("PostToolBatch", json!({"agent_id": "another"})), &["asking"]),
            (claude("PostToolBatch", json!({})), &["asking"]),
            (claude("PostToolBatch", json!({"agent_id": "helper"})), &["working"]),
            (claude("Notification", json!({"notification_type": "elicitation_dialog"})), &["asking"]),
            (claude("Notification", json!({"notification_type": "auth_success"})), &["asking"]),
            (claude("PostToolBatch", json!({"agent_id": "helper"})), &["asking"]),
            (claude("PostToolBatch", json!({})), &["working"]),
            (claude("PermissionRequest", json!({"tool_name": "Bash", "agent_id": "helper"})), &["asking"]),
            (claude("Stop", json!({})), &["asking"]),
            (claude("UserPromptSubmit", json!({})), &["asking"]),
            (claude("SubagentStop", json!({"agent_id": "helper"})), &["working"]),
            (claude("Notification", json!({"notification_type": "permission_prompt", "agent_id": "helper"})), &["asking"]),
            (claude("PostToolBatch", json!({"agent_id": "helper"})), &["working"]),
            (claude("Stop", json!({})), &["done"]),
            (claude("UserPromptSubmit", json!({})), &["working"]),
            (claude("PermissionRequest", json!({"tool_name": "Bash", "agent_id": "helper"})), &["asking"]),
            (claude("Interrupt", json!({"reason": "stop"})), &["done"]),
            (claude("SubagentStop", json!({"agent_id": "helper"})), &["done"]),
            (claude("SessionStart", json!({"source": "clear"})), &["ready"]),
            (claude("SessionStart", json!({"source": "resume"})), &["done"]),
            (claude("SessionEnd", json!({"reason": "other"})), &[]),
        ],
    );
}

fn pi_says_when_it_works_asks_and_is_done() {
    let event = |name: &str, more: Option<&str>| json!({"session": "one", "cwd": "/", "event": name, "reason": more});
    let agents = Agents::new();
    agents.follow(
        "pi",
        &[
            (event("session_start", Some("startup")), &["ready"]),
            (event("agent_start", None), &["working"]),
            (event("ui_prompt_start", None), &["asking"]),
            (event("ui_prompt_end", None), &["working"]),
            (event("agent_settled", None), &["done"]),
            (event("ui_prompt_start", None), &["asking"]),
            (json!({"session": "one", "cwd": "/", "event": "ui_prompt_end", "idle": true}), &["done"]),
            (event("session_shutdown", Some("reload")), &["done"]),
            (event("session_start", Some("reload")), &["done"]),
            (event("session_shutdown", Some("quit")), &[]),
        ],
    );
    let mut child = agents.command("pi");
    child.env("PI_SUBAGENT_CHILD", "1");
    run_with(&mut child, Some(event("agent_start", None).to_string().as_bytes()), 30);
    assert_eq!(agents.states(), [""; 0], "a subagent is a part of its parent");
}

fn antigravity_says_when_it_works_asks_and_is_done() {
    let event = |name: &str, more: Value| {
        let mut event = json!({"conversationId": "one", "cwd": "/", "hookEventName": name});
        for (key, value) in more.as_object().unwrap() {
            event[key.as_str()] = value.clone();
        }
        event
    };
    Agents::new().follow(
        "agy",
        &[
            (event("PreInvocation", json!({"invocationNum": 0})), &["working"]),
            (event("PreToolUse", json!({"toolCall": {"name": "ask_question"}})), &["asking"]),
            (event("PostToolUse", json!({"toolCall": {"name": "ask_question"}})), &["working"]),
            (event("Stop", json!({"fullyIdle": false})), &["working"]),
            (event("Stop", json!({"fullyIdle": true})), &["done"]),
            (event("PreInvocation", json!({"conversationId": "child", "rootConversationId": "one"})), &["done"]),
            (event("PreInvocation", json!({"conversationId": "two"})), &["working"]),
        ],
    );
}

fn an_agent_shows_its_project_and_its_task() {
    let agents = Agents::new();
    let shop = make_repo(agents.desk.tmp.path(), "shop");
    let deep = shop.join("web");
    std::fs::create_dir(&deep).unwrap();
    let start = |id: &str| json!({"session_id": id, "cwd": deep, "hook_event_name": "SessionStart", "source": "startup"});
    agents.report("claude", &start("one"));
    let shown = &agents.listed()[0];
    assert_eq!((&shown["agent"], &shown["project"], &shown["work"], &shown["minutes"]), (&json!("Claude Code"), &json!("shop"), &Value::Null, &json!(0)));

    agents.desk.ok(&["session", "set", "build-with-ai", "--task", "1", "--session", "one"]);
    let shown = agents.listed()[0].clone();
    assert_eq!(shown["work"], json!({"id": "build-with-ai", "title": "Build with AI"}));
    assert_eq!(shown["task"], json!({"id": 1, "name": "Pay button"}));

    let mut other = agents.command("claude");
    other.env("SENPAI_WORK", "build-with-ai").env("SENPAI_TASK", "1").env("CLAUDE_PROJECT_DIR", &shop);
    let mut event = start("two");
    event["cwd"] = json!("/");
    run_with(&mut other, Some(event.to_string().as_bytes()), 30);
    let all = agents.listed();
    assert_eq!(all.len(), 1, "one process has one open conversation");
    assert_eq!((&all[0]["project"], &all[0]["task"]["id"]), (&json!("shop"), &json!(1)));
}

fn the_page_says_told_only_for_an_agent_that_got_the_text() {
    let agents = Agents::new();
    agents.desk.ok(&["session", "set", "build-with-ai", "--task", "1", "--session", "one"]);
    let state = || (agents.listed()[0]["told"].clone(), agents.listed()[0]["can_be_told"].clone());
    let tool = || {
        let event = json!({"session_id": "one", "hook_event_name": "PostToolUse"}).to_string();
        run_with(&mut agents.desk.command(&["session", "hook", "claude"]), Some(event.as_bytes()), 30).stdout
    };
    agents.report("claude", &claude("UserPromptSubmit", json!({})));
    assert_eq!(state(), (Value::Null, json!(false)), "a report alone gives the agent no text");
    agents.desk.ok(&["work", "park", "build-with-ai", "--note", "Holiday"]);
    assert_eq!(state(), (json!(false), json!(false)));
    assert!(tool().contains("is parked now"));
    assert_eq!(state(), (json!(true), json!(true)));
    agents.desk.ok(&["work", "park", "build-with-ai", "--note", "Other work first"]);
    assert_eq!(state().0, json!(false), "it does not know the new reason");
    agents.desk.ok(&["work", "resume", "build-with-ai"]);
    assert_eq!(state(), (Value::Null, json!(true)));
    write(&agents.desk.home().join("sessions/one/heard"), "1000");
    assert_eq!(state(), (Value::Null, json!(false)), "the settings can lose the hook");
}

fn a_report_keeps_no_text_of_the_conversation() {
    let agents = Agents::new();
    agents.report("claude", &claude("UserPromptSubmit", json!({"prompt": "secret plan", "transcript_path": "/secret plan"})));
    agents.report("claude", &claude("PermissionRequest", json!({"tool_name": "Bash", "tool_input": {"command": "echo secret plan"}})));
    let file = agents.files().remove(0);
    assert!(!read(&file).contains("secret"), "{}", read(&file));
    use std::os::unix::fs::PermissionsExt;
    let folder = std::fs::metadata(agents.desk.home()).unwrap().permissions().mode();
    assert_eq!(folder & 0o077, 0, "only the owner can read it");
}

fn an_agent_that_ended_without_a_word_is_gone() {
    let agents = Agents::new();
    let start = |id: &str| claude("SessionStart", json!({"session_id": id, "source": "startup"}));
    let running = agents.start(&start("one"), "1");
    wait_for(5.0, "the agent", || (agents.states() == ["ready"]).then_some(()));
    assert_eq!(finish(running, 10).code, EXIT_OK);
    assert_eq!(agents.states(), [""; 0]);
    let before = agents.files();
    assert_eq!(before.len(), 1, "the page only reads");
    agents.report("claude", &start("two"));
    assert_eq!((before[0].exists(), agents.files().len()), (false, 1), "the next start cleans up");
}

fn many_sessions_that_resume_together_are_all_shown() {
    let agents = Agents::new();
    let folder = agents.desk.home().join("agents");
    let own = std::process::id();
    for number in 0..40 {
        write(&folder.join(format!("{own}-{number}")), "{}");
    }
    let mut running: Vec<_> = (0..12)
        .map(|number| agents.start(&claude("SessionStart", json!({"session_id": format!("s{number}"), "source": "resume"})), "20"))
        .collect();
    wait_for(10.0, "all sessions", || (agents.states().len() == 12).then_some(()));
    assert_eq!(agents.files().len(), 12, "the old reports are gone");
    for child in &mut running {
        let _ = child.kill();
        let _ = child.wait();
    }
}

fn a_question_stays_until_each_subagent_has_its_answer() {
    let agents = Agents::new();
    let together = |name: &str, ids: std::ops::Range<usize>| {
        std::thread::scope(|scope| {
            for id in ids {
                let agents = &agents;
                scope.spawn(move || agents.report("claude", &claude(name, json!({"tool_name": "Bash", "agent_id": format!("a{id}")}))));
            }
        });
    };
    together("PermissionRequest", 0..12);
    together("PostToolBatch", 1..12);
    assert_eq!(agents.states(), ["asking"]);
    together("PostToolBatch", 0..1);
    assert_eq!(agents.states(), ["working"]);
}

fn a_stuck_process_does_not_hold_up_an_agent() {
    let agents = Agents::new();
    agents.report("claude", &claude("UserPromptSubmit", json!({})));
    let lock = std::fs::File::open(agents.desk.home().join("agents/lock")).unwrap();
    // SAFETY: flock on a descriptor that `lock` owns.
    assert_eq!(unsafe { libc::flock(std::os::fd::AsRawFd::as_raw_fd(&lock), libc::LOCK_EX) }, 0);
    let start = std::time::Instant::now();
    agents.report("claude", &claude("Stop", json!({})));
    assert!(start.elapsed().as_secs() < 3, "{:?}", start.elapsed());
    assert_eq!(agents.states(), ["working"]);
}

fn a_damaged_report_hides_no_other_agent() {
    let agents = Agents::new();
    agents.report("claude", &claude("UserPromptSubmit", json!({})));
    let folder = agents.desk.home().join("agents");
    for (name, text) in [("bad", "{"), ("1-2-3", ""), ("-", "[]")] {
        write(&folder.join(name), text);
    }
    assert_eq!(agents.states(), ["working"]);
    write(&agents.desk.home().join("sessions/one/task"), "missing-work#9");
    let live = agents.files().into_iter().find(|path| read(path).contains("working")).unwrap();
    assert_eq!(agents.states(), ["working"], "a task that cannot be read is not shown, but the agent is");
    write(&live, "{\"agent\": \"claude\"}");
    assert_eq!(agents.states(), [""; 0]);
    agents.report("claude", &claude("Stop", json!({})));
    assert_eq!(agents.states(), ["done"], "the next report repairs it");
}

fn a_report_never_disturbs_the_agent() {
    let agents = Agents::new();
    for (agent, input) in [("claude", ""), ("claude", "nonsense"), ("pi", "[]"), ("agy", "{}")] {
        let done = run_with(&mut agents.command(agent), Some(input.as_bytes()), 30);
        assert_eq!((done.code, done.stderr.as_str()), (EXIT_OK, ""), "{agent} {input}");
    }
    let blocked = agents.desk.home().join("agents");
    let _ = std::fs::remove_dir_all(&blocked);
    write(&blocked, "a file where the folder should be");
    let event = claude("UserPromptSubmit", json!({}));
    let failed = run_with(&mut agents.command("claude"), Some(event.to_string().as_bytes()), 30);
    assert_eq!(failed.code, 1, "2 would stop the prompt");
    assert_eq!(agents.states(), [""; 0]);
}
