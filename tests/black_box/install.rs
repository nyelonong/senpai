use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::support::*;

pub const TESTS: &[(&str, fn())] = &[
    ("install_sets_up_git_hooks_and_skills_from_workbench_and_senpai_yaml", install_sets_up_git_hooks_and_skills_from_workbench_and_senpai_yaml),
    ("editing_require_review_keeps_hook_until_reinstall_and_corrupt_config_refuses", editing_require_review_keeps_hook_until_reinstall_and_corrupt_config_refuses),
    ("install_supports_global_require_review_and_custom_git_config_global", install_supports_global_require_review_and_custom_git_config_global),
    ("install_preserves_foreign_git_inc_and_adopts_legacy_gate_inc", install_preserves_foreign_git_inc_and_adopts_legacy_gate_inc),
    ("install_remove_cleans_hooks_and_skills_even_with_corrupt_project_config", install_remove_cleans_hooks_and_skills_even_with_corrupt_project_config),
    ("install_help_and_usage_errors", install_help_and_usage_errors),
    ("install_built_in_skill_missing_and_invalid_roots_and_symlinks", install_built_in_skill_missing_and_invalid_roots_and_symlinks),
    ("the_hooks_of_the_agents_are_installed_only_when_asked", the_hooks_of_the_agents_are_installed_only_when_asked),
    ("installed_hooks_replace_older_ones_of_senpai_and_leave_the_rest", installed_hooks_replace_older_ones_of_senpai_and_leave_the_rest),
    ("a_changed_hook_is_stale_and_removal_leaves_only_the_others", a_changed_hook_is_stale_and_removal_leaves_only_the_others),
    ("a_command_that_does_more_than_the_guard_is_not_ours", a_command_that_does_more_than_the_guard_is_not_ours),
    ("a_settings_file_that_cannot_be_edited_changes_nothing", a_settings_file_that_cannot_be_edited_changes_nothing),
    ("linked_settings_and_agents_that_are_not_there", linked_settings_and_agents_that_are_not_there),
    ("the_pi_extension_is_that_of_the_binary", the_pi_extension_is_that_of_the_binary),
    ("the_guard_hook_asks_when_senpai_does_not_answer", the_guard_hook_asks_when_senpai_does_not_answer),
    ("options_of_the_agent_hooks_are_checked", options_of_the_agent_hooks_are_checked),
];

fn s(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn run_install(args: &[&str], home: &Path, config: &Path, git_config_global: Option<&Path>) -> Run {
    let mut command = senpai(["install"]);
    command.args(args).env("HOME", home).env_remove("XDG_CONFIG_HOME").env(CONFIG_ENV, config);
    match git_config_global {
        Some(path) => {
            command.env("GIT_CONFIG_GLOBAL", path);
        }
        None => {
            command.env_remove("GIT_CONFIG_GLOBAL");
        }
    }
    run(&mut command)
}

fn git_cmd(repo: &Path, home: &Path, git_config_global: Option<&Path>, args: &[&str]) -> Run {
    let mut command = Command::new("git");
    command.arg("-C").arg(repo).args(args);
    for (name, value) in GIT_ENV {
        command.env(name, value);
    }
    command.env("HOME", home).env_remove("XDG_CONFIG_HOME").env("GIT_EDITOR", "true");
    match git_config_global {
        Some(path) => {
            command.env("GIT_CONFIG_GLOBAL", path);
        }
        None => {
            command.env_remove("GIT_CONFIG_GLOBAL");
        }
    }
    run(&mut command)
}

fn git_supports_config_hooks() -> bool {
    let output = Command::new("git").arg("--version").output().expect("git --version");
    let text = String::from_utf8_lossy(&output.stdout);
    let version = text.split_whitespace().nth(2).unwrap_or("");
    let mut parts = version.split('.').filter_map(|p| p.parse::<u32>().ok());
    match (parts.next(), parts.next()) {
        (Some(major), Some(minor)) => major > 2 || (major == 2 && minor >= 54),
        _ => false,
    }
}

fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("skills/senpai")
}

fn install_sets_up_git_hooks_and_skills_from_workbench_and_senpai_yaml() {
    let tmp = TempDir::new();
    let home = tmp.path().join("home");
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::create_dir_all(home.join(".gemini/config")).unwrap();
    let dot_gitconfig = home.join(".gitconfig");
    write(&dot_gitconfig, "[user]\n\tname = Nix User\n");
    std::fs::set_permissions(&dot_gitconfig, std::fs::Permissions::from_mode(0o444)).unwrap();

    let ws_wb = tmp.path().join("ws_wb");
    let ws_legacy = tmp.path().join("ws_legacy");
    let ws_off = tmp.path().join("ws_off");
    let outside = tmp.path().join("outside");

    let repo_wb = make_repo(&ws_wb, "repo");
    let wt_wb = ws_wb.join("worktrees/feat");
    git(&repo_wb, &["worktree", "add", "-q", "-b", "feat", &s(&wt_wb)]);
    let repo_legacy = make_repo(&ws_legacy, "repo");
    let repo_off = make_repo(&ws_off, "repo");
    let repo_out = make_repo(&outside, "repo");

    write(&ws_wb.join(".workbench.yaml"), "senpai:\n  require_review: true\nlinter:\n  strict: true\n");
    write(&ws_legacy.join("senpai.yaml"), "guard:\n  require_review: true\n");
    write(&ws_off.join(".workbench.yaml"), "senpai:\n  require_review: false\n");

    let global = tmp.path().join("global.yaml");
    write(&global, &format!("trusted_roots:\n  - {}\n  - {}\n  - {}\n", s(&ws_wb), s(&ws_legacy), s(&ws_off)));

    let before = run_install(&["--check"], &home, &global, None);
    assert_eq!(before.code, EXIT_NOT_APPROVED, "{before:?}");
    let before_json = before.json();
    assert_eq!(before_json["hooks"]["state"], json!("missing"));
    assert!(!home.join(".config/git").exists(), "--check must write nothing");

    let installed = run_install(&[], &home, &global, None);
    assert_eq!(installed.code, EXIT_OK, "{installed:?}");
    let json = installed.json();
    assert_eq!(json["hooks"]["state"], json!("installed"));
    assert_eq!(json["hooks"]["global"], json!(false));
    let roots = json["hooks"]["roots"].as_array().expect("roots");
    assert_eq!(roots, &vec![json!(s(&ws_legacy)), json!(s(&ws_wb))]);
    assert_eq!(std::fs::read_link(home.join(".claude/skills/senpai")).unwrap(), source());
    assert_eq!(read(&home.join(".gemini/config/skills/senpai/SKILL.md")), read(&source().join("SKILL.md")));

    let xdg_git = home.join(".config/git");
    assert!(xdg_git.join("senpai-gate.inc").is_file());
    assert!(xdg_git.join("senpai.inc").is_file());
    assert!(xdg_git.join("config").is_file());

    assert_eq!(git_cmd(&repo_wb, &home, None, &["config", "--get", "user.name"]).stdout.trim(), "Nix User");
    assert_eq!(read(&dot_gitconfig), "[user]\n\tname = Nix User\n");

    let cmd_wb = git_cmd(&repo_wb, &home, None, &["config", "--get", "hook.senpai.command"]);
    assert_eq!(cmd_wb.code, 0, "{}", cmd_wb.stderr);
    let hook_cmd = cmd_wb.stdout.trim().to_string();
    assert!(!hook_cmd.is_empty());
    assert_eq!(git_cmd(&wt_wb, &home, None, &["config", "--get", "hook.senpai.command"]).stdout.trim(), hook_cmd);
    assert_eq!(git_cmd(&repo_legacy, &home, None, &["config", "--get", "hook.senpai.command"]).stdout.trim(), hook_cmd);
    assert_ne!(git_cmd(&repo_off, &home, None, &["config", "--get", "hook.senpai.command"]).code, 0);
    assert_ne!(git_cmd(&repo_out, &home, None, &["config", "--get", "hook.senpai.command"]).code, 0);

    write(&repo_wb.join("a.py"), "print('two')\n");
    git(&repo_wb, &["add", "a.py"]);
    let direct_hook = run(Command::new("/bin/sh").arg("-c").arg(&hook_cmd).current_dir(&repo_wb));
    assert_eq!(direct_hook.code, 1, "{}", direct_hook.stderr);
    assert!(direct_hook.stderr.contains("senpai commit"), "{}", direct_hook.stderr);

    if git_supports_config_hooks() {
        let plain = git_cmd(&repo_wb, &home, None, &["commit", "-m", "unapproved"]);
        assert_ne!(plain.code, 0);
        assert!(plain.stderr.contains("senpai commit"), "{}", plain.stderr);
    }

    let fake_reviewer = crate::fakes::install(tmp.path(), "fake-reviewer", "reviewer", &[]);
    let mut rev = senpai(["review", "--criterion", "ship it", "--repo", &s(&repo_wb)]);
    rev.env(CONFIG_ENV, &global).env(REVIEWER_ENV, &fake_reviewer).env(TIMEOUT_ENV, "60").env("STUB_RESULT", r#"{"version":"1","review_id":"__REVIEW_ID__","decision":"approve","annotations":[]}"#);
    assert_eq!(run(&mut rev).code, EXIT_OK);

    let mut commit = senpai(["commit", "--repo", &s(&repo_wb), "--message", "feat: gated"]);
    commit.env("HOME", &home).env_remove("XDG_CONFIG_HOME").env_remove("GIT_CONFIG_GLOBAL").env(CONFIG_ENV, &global);
    let committed = run(&mut commit);
    assert_eq!(committed.code, EXIT_OK, "{}", committed.stderr);
    assert_eq!(committed.json()["state"], json!("consumed"));

    let again = run_install(&[], &home, &global, None);
    assert_eq!(again.code, EXIT_OK, "{again:?}");
    let includes = git_cmd(&repo_wb, &home, None, &["config", "--file", &s(&xdg_git.join("config")), "--get-all", "include.path"]);
    assert_eq!(includes.stdout.lines().collect::<Vec<_>>(), vec!["senpai.inc"]);
    let check_ok = run_install(&["--check"], &home, &global, None);
    assert_eq!(check_ok.code, EXIT_OK, "{check_ok:?}");
}

fn editing_require_review_keeps_hook_until_reinstall_and_corrupt_config_refuses() {
    let tmp = TempDir::new();
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let ws = tmp.path().join("ws");
    let repo = make_repo(&ws, "repo");
    write(&ws.join(".workbench.yaml"), "senpai:\n  require_review: true\n");
    let global = tmp.path().join("global.yaml");
    write(&global, &format!("trusted_roots:\n  - {}\n", s(&ws)));

    assert_eq!(run_install(&[], &home, &global, None).code, EXIT_OK);
    assert_eq!(git_cmd(&repo, &home, None, &["config", "--get", "hook.senpai.command"]).code, 0);

    write(&ws.join(".workbench.yaml"), "senpai:\n  require_review: false\n");
    assert_eq!(git_cmd(&repo, &home, None, &["config", "--get", "hook.senpai.command"]).code, 0);
    let stale = run_install(&["--check"], &home, &global, None);
    assert_eq!(stale.code, EXIT_NOT_APPROVED, "{stale:?}");
    assert_eq!(stale.json()["hooks"]["state"], json!("stale"));

    write(&ws.join(".workbench.yaml"), "senpai:\nrequire_review: false\n");
    let corrupt = run_install(&[], &home, &global, None);
    assert_eq!(corrupt.code, EXIT_ERROR, "{corrupt:?}");
    assert_eq!(git_cmd(&repo, &home, None, &["config", "--get", "hook.senpai.command"]).code, 0);

    write(&ws.join(".workbench.yaml"), "senpai:\n  require_review: false\n");
    let removed = run_install(&[], &home, &global, None);
    assert_eq!(removed.code, EXIT_OK, "{removed:?}");
    assert_eq!(removed.json()["hooks"]["state"], json!("removed"));
    assert!(!home.join(".config/git/senpai.inc").exists());
    assert!(!home.join(".config/git/senpai-gate.inc").exists());
    assert_ne!(git_cmd(&repo, &home, None, &["config", "--get", "hook.senpai.command"]).code, 0);
    assert_eq!(run_install(&["--check"], &home, &global, None).code, EXIT_OK);
}

fn install_supports_global_require_review_and_custom_git_config_global() {
    let tmp = TempDir::new();
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let repo = make_repo(tmp.path(), "anywhere");
    let global = tmp.path().join("global.yaml");
    write(&global, "guard:\n  require_review: true\n");

    let dev_null = run_install(&[], &home, &global, Some(Path::new("/dev/null")));
    assert_eq!(dev_null.code, EXIT_ERROR, "{dev_null:?}");

    let custom_cfg = tmp.path().join("git/my.gitconfig");
    let res = run_install(&[], &home, &global, Some(&custom_cfg));
    assert_eq!(res.code, EXIT_OK, "{res:?}");
    let json = res.json();
    assert_eq!(json["git_config"], json!(s(&custom_cfg)));
    assert_eq!(json["hooks"]["global"], json!(true));
    assert_eq!(json["hooks"]["state"], json!("installed"));
    assert_eq!(git_cmd(&repo, &home, Some(&custom_cfg), &["config", "--get", "hook.senpai.command"]).code, 0);
}

fn install_preserves_foreign_git_inc_and_adopts_legacy_gate_inc() {
    let tmp = TempDir::new();
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let ws = tmp.path().join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    write(&ws.join(".workbench.yaml"), "senpai:\n  require_review: true\n");
    let global = tmp.path().join("global.yaml");
    write(&global, &format!("trusted_roots:\n  - {}\n", s(&ws)));

    let xdg_git = home.join(".config/git");
    let inc = xdg_git.join("senpai.inc");
    let gate = xdg_git.join("senpai-gate.inc");

    write(&inc, "# user written include\n[include]\n\tpath = other.inc\n");
    let foreign_inc = run_install(&[], &home, &global, None);
    assert_eq!(foreign_inc.code, EXIT_NOT_APPROVED, "{foreign_inc:?}");
    assert_eq!(foreign_inc.json()["hooks"]["state"], json!("foreign"));
    assert_eq!(read(&inc), "# user written include\n[include]\n\tpath = other.inc\n");
    std::fs::remove_file(&inc).unwrap();

    write(&gate, "[user]\n\tname = Keep Me\n");
    let foreign_gate = run_install(&[], &home, &global, None);
    assert_eq!(foreign_gate.code, EXIT_NOT_APPROVED, "{foreign_gate:?}");
    assert_eq!(foreign_gate.json()["hooks"]["state"], json!("foreign"));
    assert_eq!(read(&gate), "[user]\n\tname = Keep Me\n");

    let legacy = "[hook \"senpai\"]\n\tevent = pre-commit\n\tcommand = /usr/local/bin/senpai gate\n\tenabled = true\n";
    write(&gate, legacy);
    let remove_unmarked = run_install(&["--remove"], &home, &global, None);
    assert_eq!(remove_unmarked.code, EXIT_OK, "{remove_unmarked:?}");
    assert_eq!(read(&gate), legacy);

    let adopted = run_install(&[], &home, &global, None);
    assert_eq!(adopted.code, EXIT_OK, "{adopted:?}");
    assert_eq!(adopted.json()["hooks"]["state"], json!("installed"));
    assert!(read(&gate).starts_with("# Managed by senpai install."));
}

fn install_remove_cleans_hooks_and_skills_even_with_corrupt_project_config() {
    let tmp = TempDir::new();
    let home = tmp.path().join("home");
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    let ws = tmp.path().join("ws");
    let repo = make_repo(&ws, "repo");
    write(&ws.join(".workbench.yaml"), "senpai:\n  require_review: true\n");
    let global = tmp.path().join("global.yaml");
    write(&global, &format!("trusted_roots:\n  - {}\n", s(&ws)));

    let git_cfg = home.join(".config/git/config");
    write(&git_cfg, "[user]\n\tname = Keep\n[include]\n\tpath = other.inc\n");
    assert_eq!(run_install(&[], &home, &global, None).code, EXIT_OK);
    assert!(home.join(".claude/skills/senpai").exists());

    write(&ws.join(".workbench.yaml"), ":\n\tbroken\n");
    let removed = run_install(&["--remove"], &home, &global, None);
    assert_eq!(removed.code, EXIT_OK, "{removed:?}");
    let json = removed.json();
    assert_eq!(json["hooks"]["state"], json!("removed"));
    assert!(!home.join(".config/git/senpai.inc").exists());
    assert!(!home.join(".config/git/senpai-gate.inc").exists());
    assert!(!home.join(".claude/skills/senpai").exists());
    assert!(read(&git_cfg).contains("other.inc"));
    assert!(!read(&git_cfg).contains("senpai.inc"));
    assert_ne!(git_cmd(&repo, &home, None, &["config", "--get", "hook.senpai.command"]).code, 0);
}

fn install_help_and_usage_errors() {
    let tmp = TempDir::new();
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let global = tmp.path().join("global.yaml");
    write(&global, "");

    let help = run_install(&["--help"], &home, &global, None);
    assert_eq!(help.code, EXIT_OK, "{help:?}");
    assert!(help.stdout.contains("--check") && help.stdout.contains("--remove"), "{}", help.stdout);

    for args in [vec!["bogus"], vec!["--check", "--remove"], vec!["--check", "extra"]] {
        let bad = run_install(&args, &home, &global, None);
        assert_eq!(bad.code, EXIT_ERROR, "{args:?}: {bad:?}");
        assert!(bad.stderr.contains("usage: senpai install"), "{args:?}: {}", bad.stderr);
    }
    assert!(!home.join(".config").exists(), "usage errors touch nothing");
}

fn install_built_in_skill_missing_and_invalid_roots_and_symlinks() {
    let tmp = TempDir::new();
    let home = tmp.path().join("home");
    let senpai_home = tmp.path().join("senpai-home");
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::create_dir_all(home.join(".gemini/config")).unwrap();

    let missing = tmp.path().join("missing-root");
    let missing_global = tmp.path().join("missing-global.yaml");
    write(&missing_global, &format!("trusted_roots:\n  - {}\n", s(&missing)));

    let mut check_cmd = senpai(["install", "--check"]);
    check_cmd
        .env("HOME", &home)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("GIT_CONFIG_GLOBAL")
        .env(CONFIG_ENV, &missing_global)
        .env("SENPAI_SKILL_DIR", "built-in")
        .env(HOME_ENV, &senpai_home);
    let before = run(&mut check_cmd);
    assert_eq!(before.code, EXIT_NOT_APPROVED, "{before:?}");
    assert!(!senpai_home.exists());

    let mut inst_cmd = senpai(["install"]);
    inst_cmd
        .env("HOME", &home)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("GIT_CONFIG_GLOBAL")
        .env(CONFIG_ENV, &missing_global)
        .env("SENPAI_SKILL_DIR", "built-in")
        .env(HOME_ENV, &senpai_home);
    let installed = run(&mut inst_cmd);
    assert_eq!(installed.code, EXIT_OK, "{installed:?}");
    assert!(installed.stderr.contains("missing-root"), "{}", installed.stderr);
    assert_eq!(installed.json()["hooks"]["state"], json!("skipped"));
    let stored = senpai_home.join("skills/senpai");
    assert_eq!(read(&stored.join("SKILL.md")), read(&source().join("SKILL.md")));
    assert_eq!(
        std::fs::read_link(home.join(".claude/skills/senpai")).unwrap(),
        std::fs::canonicalize(&stored).unwrap()
    );
    assert_eq!(
        read(&home.join(".gemini/config/skills/senpai/SKILL.md")),
        read(&source().join("SKILL.md"))
    );

    let file_root = tmp.path().join("not-a-dir");
    write(&file_root, "x\n");
    let bad_global = tmp.path().join("bad-global.yaml");
    write(&bad_global, &format!("trusted_roots:\n  - {}\n", s(&file_root)));
    let bad = run_install(&[], &home, &bad_global, None);
    assert_eq!(bad.code, EXIT_ERROR, "{bad:?}");
    assert!(bad.stderr.contains("not a directory"), "{}", bad.stderr);

    let ws = tmp.path().join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    write(&ws.join(".workbench.yaml"), "senpai:\n  require_review: true\n");
    let ws_global = tmp.path().join("ws-global.yaml");
    write(&ws_global, &format!("trusted_roots:\n  - {}\n", s(&ws)));

    let xdg_git = home.join(".config/git");
    std::fs::create_dir_all(&xdg_git).unwrap();
    let target_inc = tmp.path().join("target.inc");
    write(&target_inc, "keep me\n");
    std::os::unix::fs::symlink(&target_inc, xdg_git.join("senpai.inc")).unwrap();
    let sym_inc = run_install(&[], &home, &ws_global, None);
    assert_eq!(sym_inc.code, EXIT_NOT_APPROVED, "{sym_inc:?}");
    assert_eq!(sym_inc.json()["hooks"]["state"], json!("foreign"));
    assert!(std::fs::symlink_metadata(xdg_git.join("senpai.inc")).unwrap().file_type().is_symlink());
    assert_eq!(read(&target_inc), "keep me\n");

    std::fs::remove_file(xdg_git.join("senpai.inc")).unwrap();
    let target_gate = tmp.path().join("target-gate.inc");
    write(&target_gate, "# Managed by senpai install. Do not edit by hand.\n");
    std::os::unix::fs::symlink(&target_gate, xdg_git.join("senpai-gate.inc")).unwrap();
    let sym_gate = run_install(&[], &home, &ws_global, None);
    assert_eq!(sym_gate.code, EXIT_NOT_APPROVED, "{sym_gate:?}");
    assert_eq!(sym_gate.json()["hooks"]["state"], json!("foreign"));
    assert!(std::fs::symlink_metadata(xdg_git.join("senpai-gate.inc")).unwrap().file_type().is_symlink());
    assert_eq!(read(&target_gate), "# Managed by senpai install. Do not edit by hand.\n");
}

const REPORT: &str = "session report claude";

struct AgentHome {
    dir: TempDir,
    config: PathBuf,
}

impl AgentHome {
    fn new() -> Self {
        let dir = TempDir::new();
        let config = dir.path().join("global.yaml");
        write(&config, "trusted_roots: []\n");
        let home = Self { dir, config };
        write(&home.claude(), &format!(r#"{{
  "model": "x",
  "ratio": 1.50,
  "hooks": {{
    "PreToolUse": [
      {{"matcher": "Bash", "hooks": [{{"type": "command", "command": "proxy hook claude"}}]}},
      {{
        "matcher": "AskUserQuestion|ExitPlanMode",
        "hooks": [
          {{
            "type": "command",
            "command": "{program} {REPORT}",
            "timeout": 5
          }}
        ]
      }},
      {{
        "matcher": "Bash",
        "hooks": [
          {{
            "type": "command",
            "command": "/opt/bin/othertool guard"
          }}
        ]
      }},
      {{"matcher": "Bash", "hooks": [{{"type": "command", "command": "~/old/senpai guard claude"}}]}}
    ],
    "SessionStart": [
      {{"hooks": [{{"type": "command", "command": "/bin/sh -c 'mine é 2>/dev/null || true'"}}, {{"type": "command", "command": "senpai session hook claude"}}]}},
      {{"hooks": [{{"type": "command", "command": "senpai lint docs --hook"}}]}}
    ]
  }},
  "theme": "dark"
}}
"#, program = binary().display()));
        write(&home.home().join(".claude-work/settings.json"), "{\"model\":\"y\"}");
        std::fs::create_dir_all(home.home().join(".claude-empty")).unwrap();
        write(&home.agy(), r#"{
  "othertool": {
    "enabled": true,
    "PreToolUse": [{"matcher": "run_command", "hooks": [{"type": "command", "command": "/opt/bin/othertool hook agy", "timeout": 15}]}],
    "PreInvocation": [{"type": "command", "command": "/opt/bin/othertool hook agy", "timeout": 15}]
  },
  "mine": {"Stop": [{"type": "command", "command": "say done"}]}
}
"#);
        let extensions = home.home().join(".pi/agent/extensions");
        std::fs::create_dir_all(extensions.join("other")).unwrap();
        std::os::unix::fs::symlink("/opt/othertool/pi", extensions.join("othertool")).unwrap();
        home
    }

    fn home(&self) -> PathBuf {
        self.dir.path().join("home")
    }

    fn claude(&self) -> PathBuf {
        self.home().join(".claude/settings.json")
    }

    fn agy(&self) -> PathBuf {
        self.home().join(".gemini/config/hooks.json")
    }

    fn install(&self, args: &[&str]) -> Run {
        run_install(args, &self.home(), &self.config, None)
    }

    fn states(run: &Run) -> Vec<String> {
        run.json()["agents"].as_array().unwrap_or_else(|| panic!("{run:?}")).iter().map(|place| format!("{} {}", place["agent"].as_str().unwrap(), place["state"].as_str().unwrap())).collect()
    }
}

fn commands(path: &Path) -> Vec<String> {
    fn collect(event: &str, value: &Value, found: &mut Vec<String>) {
        match value {
            Value::Array(items) => items.iter().for_each(|item| collect(event, item, found)),
            Value::Object(object) => {
                found.extend(object.get("command").and_then(Value::as_str).map(|command| format!("{event}: {command}")));
                object.iter().for_each(|(key, value)| collect(if key == "hooks" { event } else { key }, value, found));
            }
            _ => {}
        }
    }
    let mut found = Vec::new();
    collect("", &serde_json::from_str(&read(path)).unwrap(), &mut found);
    found
}

fn the_hooks_of_the_agents_are_installed_only_when_asked() {
    let home = AgentHome::new();
    let files = [home.claude(), home.home().join(".claude-work/settings.json"), home.agy()];
    let before = files.each_ref().map(|path| read(path));
    for args in [&[][..], &["--check"], &["--remove"]] {
        let run = home.install(args);
        assert!(run.json().get("agents").is_none(), "{run:?}");
    }
    let check = home.install(&["--check", "--agents"]);
    assert_eq!((check.code, AgentHome::states(&check)), (EXIT_NOT_APPROVED, vec!["claude stale".into(), "claude missing".into(), "agy missing".into(), "pi missing".into()]));
    assert_eq!(files.each_ref().map(|path| read(path)), before);
    assert!(!home.home().join(".pi/agent/extensions/senpai").exists());
}

fn installed_hooks_replace_older_ones_of_senpai_and_leave_the_rest() {
    let home = AgentHome::new();
    let program = binary().display().to_string();
    std::fs::set_permissions(home.claude(), std::fs::Permissions::from_mode(0o600)).unwrap();
    let before: Value = serde_json::from_str(&read(&home.agy())).unwrap();
    let run = home.install(&["--agents"]);
    assert_eq!((run.code, AgentHome::states(&run)), (EXIT_OK, vec!["claude installed".into(), "claude installed".into(), "agy installed".into(), "pi installed".into()]));

    let text = read(&home.claude());
    assert_eq!(std::fs::metadata(home.claude()).unwrap().permissions().mode() & 0o777, 0o600);
    assert!(text.starts_with("{\n  \"model\": \"x\",\n  \"ratio\": 1.50,\n  \"hooks\": {\n    \"PreToolUse\": [\n      {\"matcher\": \"Bash\", \"hooks\": [{\"type\": \"command\", \"command\": \"proxy hook claude\"}]},\n"), "{text}");
    assert!(text.contains("\n      {\"hooks\": [{\"type\": \"command\", \"command\": \"/bin/sh -c 'mine é 2>/dev/null || true'\"}]},\n"), "{text}");
    assert!(text.ends_with("\n  },\n  \"theme\": \"dark\"\n}\n"), "{text}");

    let found = commands(&home.claude());
    let of = |event: &str| found.iter().filter_map(|line| line.strip_prefix(&format!("{event}: "))).collect::<Vec<_>>();
    let report = format!("{program} {REPORT}");
    let guard = of("PreToolUse")[3];
    assert_eq!(of("PreToolUse"), ["proxy hook claude", &report, "/opt/bin/othertool guard", guard]);
    assert!(guard.starts_with(&format!("[ -s {program} ] && {program} guard claude || echo '{{")), "{guard}");
    assert_eq!(of("SessionStart"), ["/bin/sh -c 'mine é 2>/dev/null || true'", &format!("{program} lint docs --hook"), &format!("{program} session hook claude"), &report]);
    assert_eq!(of("PostToolUse"), [format!("{program} session hook claude")]);
    let mut reported: Vec<&str> = found.iter().filter_map(|line| line.strip_suffix(&format!(": {report}"))).collect();
    reported.sort_unstable();
    assert_eq!(reported, ["Interrupt", "Notification", "PermissionRequest", "PostToolBatch", "PreToolUse", "SessionEnd", "SessionStart", "Stop", "StopFailure", "SubagentStop", "UserPromptSubmit"]);

    let sorted = |path: &Path| {
        let mut found = commands(path);
        found.retain(|line| !line.contains("proxy") && !line.contains("mine") && !line.contains("othertool"));
        found.sort();
        found
    };
    let work = home.home().join(".claude-work/settings.json");
    assert_eq!(sorted(&work), sorted(&home.claude()));
    assert!(read(&work).starts_with("{\"model\":\"y\", \"hooks\": {") && !read(&work).contains('\n'));

    let hooks: Value = serde_json::from_str(&read(&home.agy())).unwrap();
    assert_eq!(hooks["othertool"], before["othertool"]);
    assert_eq!(hooks["mine"], json!({"Stop": [{"type": "command", "command": "say done"}]}));
    assert_eq!(hooks["senpai-guard"]["PreToolUse"][0]["matcher"], json!("run_command"));
    assert_eq!(hooks["senpai-hook"]["PreInvocation"][0]["command"], json!(format!("{program} session hook agy")));
    assert_eq!(hooks["senpai"].as_object().unwrap().keys().collect::<Vec<_>>(), ["PostToolUse", "PreInvocation", "PreToolUse", "Stop"]);

    let extensions = home.home().join(".pi/agent/extensions");
    assert_eq!(read(&extensions.join("senpai/index.ts")), read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("integrations/pi/index.ts")));
    assert!(extensions.join("other").is_dir() && extensions.join("othertool").is_symlink());

    let after = [&home.claude(), &work, &home.agy()].map(|path| read(path));
    assert_eq!(home.install(&["--agents"]).code, EXIT_OK);
    assert_eq!([&home.claude(), &work, &home.agy()].map(|path| read(path)), after, "a second install changes nothing");
    let check = home.install(&["--check"]);
    assert_eq!((check.code, AgentHome::states(&check).len()), (EXIT_OK, 4), "a plain check tells about installed hooks");
}

fn a_changed_hook_is_stale_and_removal_leaves_only_the_others() {
    let home = AgentHome::new();
    let others = |path: &Path| commands(path).into_iter().filter(|line| !line.contains("senpai ")).collect::<Vec<_>>();
    let before = [others(&home.claude()), others(&home.agy())];
    assert_eq!(home.install(&["--agents"]).code, EXIT_OK);
    write(&home.claude(), &read(&home.claude()).replace("\"matcher\": \"Bash\",", "\"matcher\": \"Basher\","));
    std::fs::remove_file(home.home().join(".pi/agent/extensions/senpai")).unwrap();
    let check = home.install(&["--check"]);
    assert_eq!((check.code, AgentHome::states(&check)), (EXIT_NOT_APPROVED, vec!["claude stale".into(), "claude installed".into(), "agy installed".into(), "pi missing".into()]));
    assert_eq!(home.install(&["--agents"]).code, EXIT_OK);

    let removed = home.install(&["--remove", "--agents"]);
    assert_eq!((removed.code, AgentHome::states(&removed)), (EXIT_OK, vec!["claude removed".into(), "claude removed".into(), "agy removed".into(), "pi removed".into()]));
    assert_eq!([others(&home.claude()), others(&home.agy())], before);
    assert!([home.claude(), home.agy(), home.home().join(".claude-work/settings.json")].iter().all(|path| !read(path).contains("senpai")));
    assert_eq!(read(&home.home().join(".claude-work/settings.json")), "{\"model\":\"y\"}");
    assert_eq!(home.install(&["--remove", "--agents"]).code, EXIT_OK);
}

fn a_command_that_does_more_than_the_guard_is_not_ours() {
    let home = AgentHome::new();
    let mixed = ["/opt/bin/othertool guard && /opt/bin/audit log", "senpai guard claude; /opt/bin/check", "senpai guard claude || /opt/bin/check"];
    let entries: Vec<Value> = mixed.iter().map(|command| json!({"matcher": "Bash", "hooks": [{"type": "command", "command": command}]})).collect();
    write(&home.claude(), &json!({"hooks": {"PreToolUse": entries}}).to_string());
    for args in [&["--agents"][..], &["--remove", "--agents"]] {
        assert_eq!(home.install(args).code, EXIT_OK);
        let found = commands(&home.claude());
        assert!(mixed.iter().all(|command| found.contains(&format!("PreToolUse: {command}"))), "{found:?}");
    }
}

fn a_settings_file_that_cannot_be_edited_changes_nothing() {
    for (broken, part) in [("{\"hooks\": ", "not valid JSON"), ("[]", "not a JSON object"), ("{\"senpai-guard\": 7}", "senpai-guard is not"), ("{\"a\": {}, \"a\": 1}", "it holds a twice"), ("{\"mine\": {\"Stop\": [], \"Stop\": []}}", "it holds Stop twice"), ("{\"senpai-guard\": {\"PreToolUse\": {}}}", "senpai-guard.PreToolUse is not")] {
        let home = AgentHome::new();
        let before = read(&home.claude());
        write(&home.agy(), broken);
        let run = home.install(&["--agents"]);
        assert_eq!((run.code, run.stdout.as_str()), (EXIT_ERROR, ""));
        assert!(run.stderr.contains("hooks.json") && run.stderr.contains(part), "{}", run.stderr);
        assert_eq!((read(&home.claude()), read(&home.agy())), (before, broken.to_string()));
        assert!(!home.home().join(".claude/skills").exists());
    }
}

fn linked_settings_and_agents_that_are_not_there() {
    let home = AgentHome::new();
    let dotfiles = home.home().join("dotfiles/claude.json");
    write(&dotfiles, &read(&home.claude()));
    std::fs::remove_file(home.claude()).unwrap();
    std::os::unix::fs::symlink("../dotfiles/claude.json", home.claude()).unwrap();
    std::fs::create_dir_all(home.home().join(".claude-same")).unwrap();
    std::os::unix::fs::symlink("../.claude/settings.json", home.home().join(".claude-same/settings.json")).unwrap();
    std::fs::remove_dir_all(home.home().join(".gemini")).unwrap();
    std::fs::remove_dir_all(home.home().join(".pi")).unwrap();
    let run = home.install(&["--agents"]);
    assert_eq!((run.code, AgentHome::states(&run)), (EXIT_OK, vec!["claude installed".into(), "claude installed".into(), "agy skipped".into(), "pi skipped".into()]));
    assert!(home.claude().is_symlink() && read(&dotfiles).contains("guard claude"));
    assert!(!home.home().join(".gemini").exists() && !home.home().join(".pi").exists());

    let foreign = AgentHome::new();
    write(&foreign.home().join(".pi/agent/extensions/senpai/index.ts"), "mine");
    let run = foreign.install(&["--agents"]);
    assert_eq!((run.code, AgentHome::states(&run).pop()), (EXIT_NOT_APPROVED, Some("pi foreign".into())));
}

fn the_pi_extension_is_that_of_the_binary() {
    let home = AgentHome::new();
    let state = home.dir.path().join("state");
    let install = |args: &[&str]| {
        let mut command = senpai(["install", "--agents"]);
        run(command.args(args).env("HOME", home.home()).env(CONFIG_ENV, &home.config).env(HOME_ENV, &state))
    };
    assert_eq!(install(&[]).code, EXIT_OK);
    let extension = state.join("integrations/pi");
    assert_eq!(std::fs::read_link(home.home().join(".pi/agent/extensions/senpai")).unwrap(), extension);
    assert_eq!(read(&extension.join("index.ts")), read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("integrations/pi/index.ts")));
    write(&extension.join("index.ts"), "older");
    assert_eq!(AgentHome::states(&install(&["--check"])).pop(), Some("pi stale".into()));
    assert_eq!(install(&[]).code, EXIT_OK);
    assert_eq!(install(&["--check"]).code, EXIT_OK);
}

/// Claude Code and Antigravity run the command when a hook fails, so a program that does not answer must still ask.
fn the_guard_hook_asks_when_senpai_does_not_answer() {
    let dir = TempDir::new();
    let home = dir.path().join("a home's");
    let program = home.join("bin/senpai");
    std::fs::create_dir_all(program.parent().unwrap()).unwrap();
    std::fs::copy(binary(), &program).unwrap();
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::create_dir_all(home.join(".gemini/config")).unwrap();
    let mut command = Command::new(&program);
    isolate(&mut command).args(["install", "--agents"]).env("HOME", &home).env_remove("GIT_CONFIG_GLOBAL").env_remove("XDG_CONFIG_HOME");
    assert_eq!(run(&mut command).code, EXIT_OK);
    write(&home.join("shop/.workbench.yaml"), "senpai:\n  ask_before: [git push]\n");

    let hook = |path: &str| commands(&home.join(path)).into_iter().find_map(|line| Some(line.strip_prefix("PreToolUse: ")?.to_string()).filter(|line| line.contains("guard"))).unwrap();
    let hooks = [("claude", hook(".claude/settings.json")), ("agy", hook(".gemini/config/hooks.json"))];
    let answer = |agent: &str, line: &str, words: &str| {
        let shop = home.join("shop");
        let event = match agent {
            "claude" => json!({"tool_name": "Bash", "cwd": shop, "tool_input": {"command": words}}),
            _ => json!({"hookEventName": "PreToolUse", "cwd": shop, "toolCall": {"name": "run_command", "args": {"CommandLine": words}}}),
        };
        let run = run_with(Command::new("/bin/sh").args(["-c", line]).env("HOME", &home), Some(event.to_string().as_bytes()), 20);
        assert_eq!(run.code, 0, "{run:?}");
        run
    };
    for (agent, line) in &hooks {
        assert!(answer(agent, line, "git push").stdout.contains("needs your approval"));
        assert!(!answer(agent, line, "ls").stdout.contains("ask"));
    }
    for (name, script) in [("missing", None), ("for another system", Some("\x7fELF")), ("exit 1", Some("#!/bin/sh\nexit 1\n")), ("exit 2", Some("#!/bin/sh\nexit 2\n")),
                           ("killed", Some("#!/bin/sh\nkill -9 $$\n")), ("empty", Some("")), ("not executable", Some("#!/bin/sh\nexit 0\n"))] {
        std::fs::remove_file(&program).unwrap();
        if let Some(body) = script {
            crate::support::script(&program, body);
        }
        if name == "not executable" {
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o644)).unwrap();
        }
        for (agent, line) in &hooks {
            let stdout = answer(agent, line, "ls").stdout;
            let question: Value = serde_json::from_str(&stdout).unwrap_or_else(|e| panic!("{name}: {e}: {stdout}"));
            let decision = if *agent == "claude" { &question["hookSpecificOutput"]["permissionDecision"] } else { &question["decision"] };
            assert!(["ask", "force_ask"].contains(&decision.as_str().unwrap()), "{name}: {stdout}");
            assert!(stdout.contains("senpai install --agents"));
        }
        write(&program, "");
    }
}

fn options_of_the_agent_hooks_are_checked() {
    let home = AgentHome::new();
    for args in [&["--check", "--remove"][..], &["--agents", "now"]] {
        let run = home.install(args);
        assert_eq!((run.code, run.stdout.as_str()), (EXIT_ERROR, ""), "{args:?}");
        assert!(run.stderr.contains("usage: senpai install"));
    }
}
