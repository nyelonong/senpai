use std::io::{Read, Write};
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use crate::support::*;

pub const TESTS: &[(&str, fn())] = &[
    ("each_agent_gets_the_question_in_its_own_shape", each_agent_gets_the_question_in_its_own_shape),
    ("without_a_list_nothing_is_asked", without_a_list_nothing_is_asked),
    ("lists_of_all_folders_above_add_up", lists_of_all_folders_above_add_up),
    ("each_folder_that_a_command_names_counts", each_folder_that_a_command_names_counts),
    ("a_settings_file_that_cannot_be_read_asks", a_settings_file_that_cannot_be_read_asks),
    ("an_event_that_cannot_be_read_asks", an_event_that_cannot_be_read_asks),
    ("an_answer_that_takes_too_long_is_a_question", an_answer_that_takes_too_long_is_a_question),
    ("a_huge_command_gets_a_quick_answer", a_huge_command_gets_a_quick_answer),
    ("another_agent_is_a_usage_error", another_agent_is_a_usage_error),
];

struct Places {
    _dir: TempDir,
    home: PathBuf,
    shop: PathBuf,
    api: PathBuf,
    other: PathBuf,
}

impl Places {
    fn new() -> Self {
        let dir = TempDir::new();
        let home = dir.path().join("home");
        let shop = home.join("work/shop");
        let places = Self { api: shop.join("api"), other: home.join("work/blog"), shop, home, _dir: dir };
        std::fs::create_dir_all(&places.api).unwrap();
        std::fs::create_dir_all(&places.other).unwrap();
        places.set("senpai:\n  ask_before:\n    - git push\n    - ./release.sh\n    - kubectl apply\n");
        places
    }

    fn set(&self, settings: &str) {
        write(&self.shop.join(".workbench.yaml"), settings);
    }

    fn event(&self, agent: &str, event: &[u8]) -> Run {
        run_with(senpai(["guard", agent]).env("HOME", &self.home).current_dir(&self.home), Some(event), 20)
    }

    fn question(&self, command: &str, folder: &Path) -> Option<String> {
        let events = [
            ("claude", json!({"hook_event_name": "PreToolUse", "tool_name": "Bash", "cwd": folder, "tool_input": {"command": command}})),
            ("pi", json!({"event": "tool_call", "session": "p1", "cwd": folder, "tool": "bash", "input": {"command": command}})),
            ("agy", json!({"hookEventName": "PreToolUse", "cwd": "/", "toolCall": {"name": "run_command", "args": {"CommandLine": command, "Cwd": folder}}})),
        ];
        let questions = events.map(|(agent, event)| {
            let run = self.event(agent, event.to_string().as_bytes());
            assert_eq!((run.code, run.stderr.as_str()), (0, ""), "{agent}: {command}");
            question_of(agent, &run.stdout)
        });
        assert!(questions.iter().all(|question| *question == questions[0]), "{command}: {questions:?}");
        questions[0].clone()
    }

    fn assert_asks(&self, command: &str, folder: &Path, part: &str) {
        let question = self.question(command, folder);
        assert!(question.as_ref().is_some_and(|question| question.contains(part)), "{command} in {}: {question:?}", folder.display());
    }

    fn assert_silent(&self, command: &str, folder: &Path) {
        assert_eq!(self.question(command, folder), None, "{command} in {}", folder.display());
    }
}

fn question_of(agent: &str, stdout: &str) -> Option<String> {
    let (answer, reason) = match agent {
        "claude" if stdout.is_empty() => return None,
        "claude" => {
            let answer = serde_json::from_str::<Value>(stdout).unwrap()["hookSpecificOutput"].clone();
            assert_eq!((&answer["hookEventName"], &answer["permissionDecision"]), (&json!("PreToolUse"), &json!("ask")));
            (answer, "permissionDecisionReason")
        }
        _ => (serde_json::from_str(stdout).unwrap(), if agent == "pi" { "ask" } else { "reason" }),
    };
    if answer == json!({}) {
        return None;
    }
    assert!(agent != "agy" || answer["decision"] == json!("force_ask"));
    Some(answer[reason].as_str().unwrap().to_string())
}

fn each_agent_gets_the_question_in_its_own_shape() {
    let places = Places::new();
    let file = places.shop.join(".workbench.yaml").display().to_string();
    for command in ["git push", "if true; then git push; fi", "sleep 1 & git push", "bash -c \"git push\"", "env X=1 git push", "/usr/bin/git push", "$(git push)",
                    "git -C dir push", "git -c a=b push", "kubectl -n shop apply", "bash /opt/x/release.sh"] {
        places.assert_asks(command, &places.api, &file);
    }
    assert_eq!(places.question("git push", &places.api).unwrap(), format!("`git push` needs your approval: it is in ask_before of {file}"));
    for command in ["git status", "git stash push", "git log | grep push", "kubectl get pods", ""] {
        places.assert_silent(command, &places.api);
    }
    let read = json!({"tool_name": "Read", "cwd": places.api, "tool_input": {"file_path": "git push"}});
    assert_eq!(places.event("claude", read.to_string().as_bytes()).stdout, "");
    let start = json!({"hookEventName": "PreInvocation", "conversationId": "a1"});
    assert_eq!(places.event("agy", start.to_string().as_bytes()).stdout, "{}\n");
}

fn without_a_list_nothing_is_asked() {
    let places = Places::new();
    let sibling = places.home.join("work/shop-old");
    std::fs::create_dir_all(&sibling).unwrap();
    places.assert_silent("git push", &places.other);
    places.assert_silent("git push", &sibling);
    for settings in ["", "linter:\n  ask_before: [git push]\n", "senpai:\n  require_review: true\n", "senpai:\n  ask_before: []\n"] {
        places.set(settings);
        places.assert_silent("git push", &places.api);
    }
    let long = "x".repeat(300);
    for command in [format!("echo {long} /{long}/a"), "cat a.txt/b https://example.com/a '' ~ ~nobody/x - $HOME ../../../../..".into(), "cd nowhere/at/all && ls".into()] {
        write(&places.other.join("a.txt"), "text");
        places.assert_silent(&command, &places.other);
    }
}

fn lists_of_all_folders_above_add_up() {
    let places = Places::new();
    write(&places.api.join(".workbench.yaml"), "senpai:\n  ask_before: [npm publish]\n");
    std::fs::create_dir_all(places.api.join("src")).unwrap();
    places.assert_asks("npm publish", &places.api.join("src"), "shop/api/.workbench.yaml");
    places.assert_asks("git push", &places.api.join("src"), "work/shop/.workbench.yaml");
    places.assert_silent("npm publish", &places.shop);
    places.set("\u{feff}senpai:\n  ask_before: [git push]\n");
    places.assert_asks("git push", &places.shop, "work/shop/.workbench.yaml");
}

fn each_folder_that_a_command_names_counts() {
    let places = Places::new();
    let api = places.api.display().to_string();
    symlink("/tmp", places.shop.join("away")).unwrap();
    for name in ["my,shop=1", "with space", "api#1", "it's"] {
        std::fs::create_dir_all(places.shop.join(name)).unwrap();
    }
    let spaced = places.home.join("work/a shop");
    std::fs::create_dir_all(spaced.join("api")).unwrap();
    write(&spaced.join(".workbench.yaml"), "senpai:\n  ask_before: [git push]\n");
    symlink(&places.api, places.other.join("link")).unwrap();
    let shop = places.shop.display();
    for command in [
        format!("cd {api} && git push"), format!("(cd {api} && git push)"), format!("{{ cd {api}; git push; }}"), format!("cd -P -- {api}; git push"),
        format!("pushd {api}; git push"), format!("git -C {api} push"), format!("git -C '{shop}/api#1' push"), "git -C ../shop/api push".into(),
        format!("git --git-dir={api}/.git push"), format!("git --work-tree {api} push"), format!("GIT_DIR={api}/.git git push"), format!("GIT_WORK_TREE={api} git push"),
        "git -C .. --git-dir=shop/api/.git push".into(), "git -C .. -C shop push".into(), "cd ..; cd shop; git push".into(), "cd .. && git -C shop push".into(),
        "(cd /tmp); git -C ../shop push".into(), format!("{shop}/release.sh"), format!("bash {shop}/release.sh"), format!("bash -c \"cd {api} && git push\""),
        format!("bash -c \"cd '{shop}/with space' && git push\""), format!("cd \"{shop}/with space\" && git push"), "cd ~/work/shop && git push".into(),
        "cd \"$HOME/work/shop\" && git push".into(), "cd ${HOME}/work/shop && git push".into(), "python3 -c 'run([\"git\", \"-C\", \"..\", \"-C\", \"shop\", \"push\"])'".into(), "cd link && git push".into(), "cd ../shop/away && git push".into(), "git -C ../shop/away/.. push".into(), "make -C../shop push; git push".into(), "cd ../shop/my,shop=1 && git push".into(), "git -C link push".into(),
        "cd '../a shop/api' && git push".into(), "cd ../a\\ shop && git push".into(), "cd ../\"a shop\"/api && git push".into(), "bash -c \"cd '../a shop' && git push\"".into(),
        "git \"--git-dir=../a shop/api\" push".into(), format!("cat <<EOF\nit's\nEOF\ncd '{api}' && git push"), format!("cd {api}/not/there/yet && git push"),
    ] {
        places.assert_asks(&command, &places.other, "ask_before of ");
    }
    places.assert_silent(&format!("cd {api} && git status"), &places.other);
    places.assert_silent("cd /tmp && git push", &places.other);
}

fn a_settings_file_that_cannot_be_read_asks() {
    let places = Places::new();
    let file = places.shop.join(".workbench.yaml");
    let deep = format!("senpai:\n  ask_before: {}{}\n", "[".repeat(100_000), "]".repeat(100_000));
    let large = "# a line\n".repeat(200_000);
    for settings in ["senpai:\n\tbad: 1\n", "- x\n", "ask_before: [git push]\n", "senpai:\n", "senpai:\n  ask_before: git push\n", "senpai:\n  ask-before: [git push]\n",
                     "senpai:\n  ask_before: [git push\n", "<<<<<<< HEAD\na: 1\n", &deep, &large] {
        places.set(settings);
        places.assert_asks("ls", &places.api, ".workbench.yaml");
        places.assert_asks(&format!("git -C {} push", places.api.display()), &places.other, ".workbench.yaml");
        places.assert_silent("git push", &places.other);
    }
    std::fs::write(&file, b"a: \xff\n").unwrap();
    places.assert_asks("ls", &places.api, ".workbench.yaml");
    places.set("senpai:\n  ask_before: [git push]\n");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000)).unwrap();
    places.assert_asks("ls", &places.api, ".workbench.yaml");
    std::fs::remove_file(&file).unwrap();
    symlink("missing.yaml", &file).unwrap();
    places.assert_asks("ls", &places.api, ".workbench.yaml");
    std::fs::remove_file(&file).unwrap();
    places.assert_silent("git push", &places.api);
    places.set("a: 1\n");
    write(&places.shop.join("senpai.yaml"), "guard:\n  require_review: true\n");
    places.assert_asks("ls", &places.api, "keep one");
}

fn an_event_that_cannot_be_read_asks() {
    let places = Places::new();
    let long_folder = json!({"tool_name": "Bash", "cwd": "/a".repeat(200_000), "tool_input": {"command": "ls"}}).to_string();
    let too_long = json!({"tool_name": "Bash", "tool_input": {"command": "x".repeat(5_000_000)}}).to_string();
    for event in ["", "{broken", "[]", "{}", r#"{"tool_name": 7}"#, r#"{"tool_name": null}"#, r#"{"tool_name": "Bash"}"#, r#"{"tool_name": "Bash", "tool_input": {"command": 7}}"#,
                  r#"{"tool_name": "Bash", "tool_input": {"command": "git \ud800"}}"#, r#"{"tool_name": "Bash", "tool_input": {"command": "ls"}, "cwd": 7}"#, &long_folder, &too_long] {
        let run = places.event("claude", event.as_bytes());
        let question = question_of("claude", &run.stdout);
        assert!(run.code == 0 && question.is_some_and(|question| question.contains("could not check")), "{}", &event[..event.len().min(80)]);
    }
    assert!(places.event("claude", b"{\"tool_name\": \"\xff\"}").stdout.contains("UTF-8"));
    for agent in ["pi", "agy"] {
        assert!(question_of(agent, &places.event(agent, b"{broken").stdout).is_some());
    }
}

fn an_answer_that_takes_too_long_is_a_question() {
    let places = Places::new();
    let mut child = senpai(["guard", "claude"]).env("HOME", &places.home).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(br#"{"tool_name": "Bash", "tool_input": {"command": "ls"}}"#).unwrap();
    let start = Instant::now();
    let mut answer = String::new();
    child.stdout.take().unwrap().read_to_string(&mut answer).unwrap();
    assert!(child.wait().unwrap().success());
    assert!((5..9).contains(&start.elapsed().as_secs()), "{:?}", start.elapsed());
    assert!(question_of("claude", &answer).unwrap().contains("no answer after 5 seconds"));
}

fn a_huge_command_gets_a_quick_answer() {
    let places = Places::new();
    for command in ["a/".repeat(200_000), "cd a; ".repeat(100_000), "\"'".repeat(200_000), "\\".repeat(400_000), "git -c ".repeat(100_000), "$HOME".repeat(50_000), "(".repeat(400_000)] {
        let start = Instant::now();
        let event = json!({"tool_name": "Bash", "cwd": places.api, "tool_input": {"command": format!("{command}\ngit push")}}).to_string();
        let question = question_of("claude", &places.event("claude", event.as_bytes()).stdout);
        assert!(question.is_some(), "{}", &command[..20]);
        assert!(start.elapsed() < Duration::from_secs(8), "{}: {:?}", &command[..20], start.elapsed());
    }
}

fn another_agent_is_a_usage_error() {
    let places = Places::new();
    for args in [&["guard"][..], &["guard", "codex"], &["guard", "pi", "agy"]] {
        let run = run(senpai(args).env("HOME", &places.home));
        assert_eq!((run.code, run.stdout.as_str()), (EXIT_ERROR, ""));
        assert!(run.stderr.contains("usage: senpai guard"));
    }
    assert!(run(&mut senpai(["guard", "--help"])).stdout.contains("ask_before"));
}
