//! `senpai install [--check | --remove] [--agents]`: installs Git pre-commit hooks for
//! global and project `require_review: true` configs alongside the agent skill,
//! and with `--agents` the hooks in the settings of the agents.
//! Nothing senpai does not own is overwritten or deleted, and any unreadable
//! config fails closed without touching existing hooks.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::agent_hooks::{self, Place};
use crate::config::{Config, ReviewPolicy};
use crate::json::{Object, Value};
use crate::os;
use crate::pystr::PyStr;
use crate::skill;

const USAGE: &str = "usage: senpai install [--check | --remove] [--agents]\n";
const HELP: &str = "usage: senpai install [--check | --remove] [--agents]

Install, check or remove senpai's Git pre-commit hooks and coding-agent skill.

options:
  -h, --help  show this help message and exit
  --check     report whether hooks and skill are current without writing
  --remove    remove senpai-managed hooks and skill
  --agents    also the hooks of senpai in the settings of Claude Code,
              Antigravity and Pi: the guard, the task and the state of a
              session, and the lint of the instruction files
";
const MANAGED_HEADER: &str = "# Managed by senpai install. Do not edit by hand.\n";
const INCLUDE_FILE: &str = "senpai.inc";
const GATE_FILE: &str = "senpai-gate.inc";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Install,
    Check,
    Remove,
}

impl Action {
    fn as_str(self) -> &'static str {
        match self {
            Action::Install => "install",
            Action::Check => "check",
            Action::Remove => "remove",
        }
    }
}

#[derive(PartialEq, Eq)]
enum IncludeFile {
    Missing,
    Managed(String),
    Foreign,
}

#[derive(PartialEq, Eq)]
enum GateFile {
    Missing,
    Managed(String),
    Legacy,
    Foreign,
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

pub fn shell_word(binary: &Path) -> Result<String, String> {
    let path = binary
        .to_str()
        .ok_or_else(|| format!("the senpai binary path is not UTF-8: {}", binary.display()))?;
    if path.is_empty() {
        return Err("the senpai binary path is empty".into());
    }
    if path.contains(['\n', '\r']) {
        return Err(format!("the senpai binary path contains a newline: {path}"));
    }
    let safe = path
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'+' | b':'));
    Ok(if safe { path.to_string() } else { format!("'{}'", path.replace('\'', "'\\''")) })
}

fn format_hook_command(binary: &Path) -> Result<String, String> {
    let shell_command = format!("{} gate", shell_word(binary)?);
    if !shell_command.contains(['\\', '"', '#', ';']) && shell_command.trim() == shell_command {
        Ok(shell_command)
    } else {
        Ok(format!("\"{}\"", shell_command.replace('\\', "\\\\").replace('"', "\\\"")))
    }
}

fn format_gitdir_section(root: &Path) -> Result<String, String> {
    let text = root
        .to_str()
        .ok_or_else(|| format!("trusted_roots path is not UTF-8: {}", root.display()))?;
    if text.contains(['\n', '\r']) {
        return Err(format!("trusted_roots path contains a newline: {text}"));
    }
    let with_slash = if text.ends_with('/') { text.to_string() } else { format!("{text}/") };
    let mut wild = String::with_capacity(with_slash.len());
    for ch in with_slash.chars() {
        if matches!(ch, '\\' | '*' | '?' | '[') {
            wild.push('\\');
        }
        wild.push(ch);
    }
    let subsection = wild.replace('\\', "\\\\").replace('"', "\\\"");
    Ok(format!("[includeIf \"gitdir:{subsection}\"]"))
}

fn format_gate_inc(binary: &Path) -> Result<String, String> {
    let command = format_hook_command(binary)?;
    Ok(format!("{MANAGED_HEADER}[hook \"senpai\"]\n\tevent = pre-commit\n\tcommand = {command}\n\tenabled = true\n"))
}

fn format_senpai_inc(global: bool, roots: &[PathBuf]) -> Result<String, String> {
    let mut out = String::from(MANAGED_HEADER);
    if global {
        out.push_str("[include]\n\tpath = ");
        out.push_str(GATE_FILE);
        out.push('\n');
    } else {
        for root in roots {
            out.push_str(&format_gitdir_section(root)?);
            out.push_str("\n\tpath = ");
            out.push_str(GATE_FILE);
            out.push('\n');
        }
    }
    Ok(out)
}

fn is_legacy_gate_file(text: &str) -> bool {
    let mut in_section = false;
    let mut has_key = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') {
            if line == "[hook \"senpai\"]" && !in_section {
                in_section = true;
                continue;
            }
            return false;
        }
        if !in_section {
            return false;
        }
        let Some((key, _)) = line.split_once('=') else {
            return false;
        };
        if !matches!(key.trim().to_ascii_lowercase().as_str(), "event" | "command" | "enabled") {
            return false;
        }
        has_key = true;
    }
    in_section && has_key
}

enum DiskFile {
    Missing,
    NonRegular,
    Bytes(Vec<u8>),
}

fn read_disk_file(path: &Path) -> Result<DiskFile, String> {
    let meta = match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(DiskFile::Missing),
        Err(e) => return Err(format!("unable to inspect {}: {e}", path.display())),
        Ok(meta) => meta,
    };
    if !meta.is_file() {
        return Ok(DiskFile::NonRegular);
    }
    std::fs::read(path)
        .map(DiskFile::Bytes)
        .map_err(|e| format!("unable to read {}: {e}", path.display()))
}

fn inspect_include(path: &Path) -> Result<IncludeFile, String> {
    match read_disk_file(path)? {
        DiskFile::Missing => Ok(IncludeFile::Missing),
        DiskFile::NonRegular => Ok(IncludeFile::Foreign),
        DiskFile::Bytes(bytes) => match std::str::from_utf8(&bytes) {
            Ok(text) if text.starts_with(MANAGED_HEADER) => Ok(IncludeFile::Managed(text.to_string())),
            _ => Ok(IncludeFile::Foreign),
        },
    }
}

fn inspect_gate(path: &Path) -> Result<GateFile, String> {
    match read_disk_file(path)? {
        DiskFile::Missing => Ok(GateFile::Missing),
        DiskFile::NonRegular => Ok(GateFile::Foreign),
        DiskFile::Bytes(bytes) => match std::str::from_utf8(&bytes) {
            Ok(text) if text.starts_with(MANAGED_HEADER) => Ok(GateFile::Managed(text.to_string())),
            Ok(text) if is_legacy_gate_file(text) => Ok(GateFile::Legacy),
            _ => Ok(GateFile::Foreign),
        },
    }
}

fn resolve_git_config(home: &Path, needs_hooks: bool) -> Result<Option<PathBuf>, String> {
    if let Some(path) = env_path("GIT_CONFIG_GLOBAL") {
        match std::fs::symlink_metadata(&path) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Some(path)),
            Err(e) => return Err(format!("unable to inspect GIT_CONFIG_GLOBAL {}: {e}", path.display())),
            Ok(meta) => {
                let is_file = if meta.file_type().is_symlink() {
                    std::fs::metadata(&path)
                        .map(|m| m.is_file())
                        .map_err(|e| format!("GIT_CONFIG_GLOBAL {} cannot be read: {e}", path.display()))?
                } else {
                    meta.is_file()
                };
                return if is_file {
                    Ok(Some(path))
                } else if needs_hooks {
                    Err(format!("GIT_CONFIG_GLOBAL points to {}, which cannot hold Git hooks", path.display()))
                } else {
                    Ok(None)
                };
            }
        }
    }
    let base = env_path("XDG_CONFIG_HOME")
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".config"));
    Ok(Some(base.join("git/config")))
}

fn git_config_has_include(cfg: &Path) -> Result<bool, String> {
    match std::fs::symlink_metadata(cfg) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(format!("unable to inspect {}: {e}", cfg.display())),
        Ok(_) => {}
    }
    let output = Command::new("git")
        .args(["config", "--file"])
        .arg(cfg)
        .args(["--get-all", "include.path"])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("unable to run git config: {e}"))?;
    match output.status.code() {
        Some(0) => Ok(String::from_utf8_lossy(&output.stdout).lines().any(|line| line == INCLUDE_FILE)),
        Some(1) => Ok(false),
        _ => {
            let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
            Err(format!("git config failed on {}: {err}", cfg.display()))
        }
    }
}

fn git_config_add_include(cfg: &Path) -> Result<(), String> {
    if let Some(parent) = cfg.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("unable to create {}: {e}", parent.display()))?;
    }
    let output = Command::new("git")
        .args(["config", "--file"])
        .arg(cfg)
        .args(["--add", "include.path", INCLUDE_FILE])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("unable to run git config: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(format!("git config failed on {}: {err}", cfg.display()))
    }
}

fn git_config_unset_include(cfg: &Path) -> Result<(), String> {
    let output = Command::new("git")
        .args(["config", "--file"])
        .arg(cfg)
        .args(["--unset-all", "include.path", r"^senpai\.inc$"])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("unable to run git config: {e}"))?;
    match output.status.code() {
        Some(0 | 5) => Ok(()),
        _ => {
            let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
            Err(format!("git config failed on {}: {err}", cfg.display()))
        }
    }
}

fn remove_file(path: &Path) -> Result<(), String> {
    std::fs::remove_file(path).map_err(|e| format!("unable to remove {}: {e}", path.display()))
}

fn desired_files(policy: &ReviewPolicy) -> Result<(String, String), String> {
    let binary = std::env::current_exe().map_err(|e| format!("unable to locate the senpai binary: {e}"))?;
    Ok((format_gate_inc(&binary)?, format_senpai_inc(policy.global, &policy.roots)?))
}

fn remove_managed_hooks(cfg: &Path, inc_path: &Path, gate_path: &Path, inc: &IncludeFile, gate: &GateFile, has_inc: bool) -> Result<bool, String> {
    let mut removed = false;
    if has_inc && !matches!(inc, IncludeFile::Foreign) {
        git_config_unset_include(cfg)?;
        removed = true;
    }
    if matches!(inc, IncludeFile::Managed(_)) {
        remove_file(inc_path)?;
        removed = true;
    }
    if matches!(gate, GateFile::Managed(_)) {
        remove_file(gate_path)?;
        removed = true;
    }
    Ok(removed)
}

fn apply_hooks(action: Action, policy: Option<&ReviewPolicy>, git_config: Option<&Path>) -> Result<&'static str, String> {
    let Some(cfg) = git_config else {
        return Ok("skipped");
    };
    let dir = cfg
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let inc_path = dir.join(INCLUDE_FILE);
    let gate_path = dir.join(GATE_FILE);
    let inc = inspect_include(&inc_path)?;
    let gate = inspect_gate(&gate_path)?;
    let has_inc = git_config_has_include(cfg)?;

    if action == Action::Remove {
        let foreign = matches!(inc, IncludeFile::Foreign) || matches!(gate, GateFile::Foreign | GateFile::Legacy);
        let removed = remove_managed_hooks(cfg, &inc_path, &gate_path, &inc, &gate, has_inc)?;
        return Ok(if foreign {
            "foreign"
        } else if removed {
            "removed"
        } else {
            "missing"
        });
    }

    let policy = policy.expect("policy loaded for install/check");
    let needs_hooks = policy.global || !policy.roots.is_empty();
    if matches!(inc, IncludeFile::Foreign) || matches!(gate, GateFile::Foreign) {
        return Ok("foreign");
    }

    if !needs_hooks {
        if matches!(gate, GateFile::Legacy) {
            return Ok("foreign");
        }
        if action == Action::Check {
            let clean = matches!(inc, IncludeFile::Missing) && matches!(gate, GateFile::Missing) && !has_inc;
            return Ok(if clean { "skipped" } else { "stale" });
        }
        let removed = remove_managed_hooks(cfg, &inc_path, &gate_path, &inc, &gate, has_inc)?;
        return Ok(if removed { "removed" } else { "skipped" });
    }

    let (desired_gate, desired_inc) = desired_files(policy)?;
    let gate_ok = matches!(&gate, GateFile::Managed(s) if s == &desired_gate);
    let inc_ok = matches!(&inc, IncludeFile::Managed(s) if s == &desired_inc);
    if action == Action::Check {
        return Ok(if gate_ok && inc_ok && has_inc {
            "installed"
        } else if matches!(inc, IncludeFile::Missing) && matches!(gate, GateFile::Missing) && !has_inc {
            "missing"
        } else {
            "stale"
        });
    }

    if !gate_ok {
        os::write_atomic(&gate_path, desired_gate.as_bytes())?;
    }
    if !inc_ok {
        os::write_atomic(&inc_path, desired_inc.as_bytes())?;
    }
    if !has_inc {
        git_config_add_include(cfg)?;
    }
    Ok("installed")
}

struct Options {
    action: Action,
    agents: bool,
}

fn parse_options(argv: &[PyStr]) -> Result<Option<Options>, String> {
    let items: Vec<String> = argv.iter().map(PyStr::display).collect();
    let unexpected = || format!("{USAGE}senpai install: error: unexpected arguments: {}", items.join(" "));
    let mut options = Options { action: Action::Install, agents: false };
    for item in &items {
        match item.as_str() {
            "-h" | "--help" if items.len() == 1 => return Ok(None),
            "--check" if options.action == Action::Install => options.action = Action::Check,
            "--remove" if options.action == Action::Install => options.action = Action::Remove,
            "--agents" => options.agents = true,
            _ => return Err(unexpected()),
        }
    }
    Ok(Some(options))
}

/// `senpai install [--check | --remove] [--agents]`. Exit 0 when hooks and skill match the
/// configuration (or are removed), 1 when something is missing, stale or
/// foreign, 2 on error.
pub fn main(argv: &[PyStr]) -> i32 {
    let Options { action, agents } = match parse_options(argv) {
        Ok(Some(options)) => options,
        Ok(None) => {
            print!("{HELP}");
            return crate::EXIT_OK;
        }
        Err(message) => {
            eprintln!("{message}");
            return crate::EXIT_ERROR;
        }
    };
    let Some(home) = env_path("HOME") else {
        eprintln!("senpai install: HOME is not set");
        return crate::EXIT_ERROR;
    };
    let policy = if action == Action::Remove {
        None
    } else {
        match Config::load().and_then(|cfg| cfg.review_policy()) {
            Ok(policy) => {
                for root in &policy.missing_roots {
                    eprintln!("senpai install: skipping missing trusted_roots folder: {}", root.display());
                }
                Some(policy)
            }
            Err(error) => {
                eprintln!("senpai install: {}", error.message());
                return crate::EXIT_ERROR;
            }
        }
    };
    let needs_hooks = policy.as_ref().is_some_and(|p| p.global || !p.roots.is_empty());
    let git_config = match resolve_git_config(&home, needs_hooks) {
        Ok(path) => path,
        Err(message) => {
            eprintln!("senpai install: {message}");
            return crate::EXIT_ERROR;
        }
    };
    if needs_hooks {
        if let Some(policy) = policy.as_ref() {
            if let Err(message) = desired_files(policy) {
                eprintln!("senpai install: {message}");
                return crate::EXIT_ERROR;
            }
        }
    }
    if let Err(message) = skill::check_source(action.as_str(), &home) {
        eprintln!("senpai install: {message}");
        return crate::EXIT_ERROR;
    }

    let agents = agents || (action == Action::Check && agent_hooks::are_installed(&home));
    let mut agent_places = match agents.then(|| agent_hooks::plan(&home, action)).transpose() {
        Ok(places) => places.unwrap_or_default(),
        Err(message) => {
            eprintln!("senpai install: {message}");
            return crate::EXIT_ERROR;
        }
    };

    let hook_state = match apply_hooks(action, policy.as_ref(), git_config.as_deref()) {
        Ok(state) => state,
        Err(message) => {
            eprintln!("senpai install: {message}");
            return crate::EXIT_ERROR;
        }
    };
    let skill_outcome = match skill::run(action.as_str(), &home) {
        Ok(outcome) => outcome,
        Err(message) => {
            eprintln!("senpai install: {message}");
            return crate::EXIT_ERROR;
        }
    };

    agent_places.iter_mut().for_each(Place::apply);

    let git_config_label = git_config
        .as_ref()
        .map_or_else(|| "none".to_string(), |p| p.to_string_lossy().into_owned());
    let roots: Vec<Value> = policy
        .as_ref()
        .map(|p| p.roots.iter().map(|r| Value::Str(PyStr::from(r.to_string_lossy().into_owned()))).collect())
        .unwrap_or_default();
    let hooks = Object::new()
        .with("state", hook_state)
        .with("global", policy.as_ref().is_some_and(|p| p.global))
        .with("roots", Value::Array(roots));
    let mut out = Object::new()
        .with("git_config", PyStr::from(git_config_label))
        .with("hooks", Value::Object(hooks))
        .with("skill", PyStr::from(skill_outcome.skill))
        .with("places", skill_outcome.places);
    if agents {
        out.insert("agents", Value::Array(agent_places.iter().map(Place::to_value).collect()));
    }
    println!("{}", crate::json::dumps(&Value::Object(out), crate::json::DEFAULT));

    let hooks_ok = match action {
        Action::Remove => !matches!(hook_state, "installed" | "stale" | "error"),
        Action::Install | Action::Check => {
            if needs_hooks {
                hook_state == "installed"
            } else {
                matches!(hook_state, "skipped" | "removed")
            }
        }
    };
    if skill_outcome.failed || agent_places.iter().any(Place::has_failed) {
        crate::EXIT_ERROR
    } else if hooks_ok && skill_outcome.complete && agent_places.iter().all(|place| place.is_complete(action)) {
        crate::EXIT_OK
    } else {
        crate::EXIT_NOT_APPROVED
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_hook_command_and_rejects_newlines() {
        assert_eq!(
            format_hook_command(Path::new("/home/alex/.cargo/bin/senpai")).unwrap(),
            "/home/alex/.cargo/bin/senpai gate"
        );
        assert_eq!(
            format_hook_command(Path::new("/tmp/my dir/senpai")).unwrap(),
            "'/tmp/my dir/senpai' gate"
        );
        assert_eq!(
            format_hook_command(Path::new("/tmp/a'b/senpai")).unwrap(),
            "\"'/tmp/a'\\\\''b/senpai' gate\""
        );
        assert!(format_hook_command(Path::new("/tmp/bad\npath/senpai")).is_err());
    }

    #[test]
    fn formats_gitdir_with_trailing_slash_and_escaped_metacharacters() {
        assert_eq!(
            format_gitdir_section(Path::new("/home/alex/work/shop")).unwrap(),
            "[includeIf \"gitdir:/home/alex/work/shop/\"]"
        );
        assert_eq!(format_gitdir_section(Path::new("/")).unwrap(), "[includeIf \"gitdir:/\"]");
        assert_eq!(
            format_gitdir_section(Path::new("/tmp/a*?[1]\\\"b")).unwrap(),
            "[includeIf \"gitdir:/tmp/a\\\\*\\\\?\\\\[1]\\\\\\\\\\\"b/\"]"
        );
    }

    #[test]
    fn recognizes_only_legacy_senpai_hook_files() {
        let legacy = "# comment\n; semi\n[hook \"senpai\"]\n\tevent = pre-commit\n\tcommand = /usr/bin/senpai gate\n\tenabled = true\n";
        assert!(is_legacy_gate_file(legacy));
        assert!(!is_legacy_gate_file(""));
        assert!(!is_legacy_gate_file("# only comments\n"));
        assert!(!is_legacy_gate_file("[user]\n\tname = Alex\n"));
        assert!(!is_legacy_gate_file("[hook \"other\"]\n\tevent = pre-commit\n"));
        assert!(!is_legacy_gate_file("[hook \"senpai\"]\n\tevent = pre-commit\n\textra = 1\n"));
    }
}
