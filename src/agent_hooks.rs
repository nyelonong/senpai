//! The hooks of senpai in the settings of Claude Code, Antigravity and Pi, for
//! `senpai install --agents`. Everything is read and planned before the first
//! write, and each hook of someone else keeps its place and its text.

use std::collections::HashSet;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::install::{shell_word, Action};
use crate::json::{self, Object, Value};
use crate::json_edit::{insert, items, members, remove_and_prune, replace, root};
use crate::reviewer::shlex_split;
use crate::{inbox, os};

/// It goes through `echo` of any shell, so it holds no quote, backslash or other special letter.
const NOT_CHECKED: &str = "senpai could not check this command, so look at it yourself. To repair senpai, run: senpai install --agents";
const REPORTS_OF_CLAUDE: [(&str, Option<&str>); 11] = [
    ("SessionStart", None),
    ("UserPromptSubmit", None),
    ("PreToolUse", Some("AskUserQuestion|ExitPlanMode")),
    ("PermissionRequest", None),
    ("PostToolBatch", None),
    ("Notification", Some("permission_prompt|elicitation_dialog|elicitation_url_dialog")),
    ("SubagentStop", None),
    ("Stop", None),
    ("StopFailure", None),
    ("Interrupt", None),
    ("SessionEnd", None),
];
const PI_EXTENSION: &str = include_str!("../integrations/pi/index.ts");

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Guard,
    SessionHook,
    SessionReport,
    LintDocs,
}

struct Hook {
    kind: Kind,
    group: &'static str,
    event: &'static str,
    entry: Value,
}

fn handler(command: String, timeout: Option<i64>) -> Object {
    let handler = Object::new().with("type", "command").with("command", command);
    match timeout {
        Some(seconds) => handler.with("timeout", seconds),
        None => handler,
    }
}

fn matched(matcher: Option<&str>, handler: Object) -> Value {
    let entry = matcher.map_or(Object::new(), |matcher| Object::new().with("matcher", matcher));
    Value::Object(entry.with("hooks", vec![Value::Object(handler)]))
}

/// These agents run the command when a hook fails, so a program that is missing
/// or broken must still ask. An empty file is a script that succeeds.
fn guard_line(program: &str, agent: &str, question: Object) -> String {
    format!("[ -s {program} ] && {program} guard {agent} || echo '{}'", json::dumps(&Value::Object(question), json::DEFAULT))
}

fn claude_hooks(program: &str) -> Vec<Hook> {
    let question = Object::new().with("hookEventName", "PreToolUse").with("permissionDecision", "ask").with("permissionDecisionReason", NOT_CHECKED);
    let guard = guard_line(program, "claude", Object::new().with("hookSpecificOutput", Value::Object(question)));
    let hook = |kind, event, matcher, handler| Hook { kind, group: "hooks", event, entry: matched(matcher, handler) };
    let task = || handler(format!("{program} session hook claude"), Some(5));
    let mut hooks = vec![
        hook(Kind::Guard, "PreToolUse", Some("Bash"), handler(guard, None)),
        hook(Kind::LintDocs, "SessionStart", None, handler(format!("{program} lint docs --hook"), None)),
        hook(Kind::SessionHook, "SessionStart", None, task()),
        hook(Kind::SessionHook, "PostToolUse", None, task()),
    ];
    hooks.extend(REPORTS_OF_CLAUDE.map(|(event, matcher)| hook(Kind::SessionReport, event, matcher, handler(format!("{program} session report claude"), Some(5)))));
    hooks
}

fn agy_hooks(program: &str) -> Vec<Hook> {
    let guard = guard_line(program, "agy", Object::new().with("decision", "force_ask").with("reason", NOT_CHECKED));
    let report = || handler(format!("{program} session report agy"), Some(5));
    let hook = |kind, group, event, entry| Hook { kind, group, event, entry };
    vec![
        hook(Kind::Guard, "senpai-guard", "PreToolUse", matched(Some("run_command"), handler(guard, Some(15)))),
        hook(Kind::SessionReport, "senpai", "PreInvocation", Value::Object(report())),
        hook(Kind::SessionReport, "senpai", "PreToolUse", matched(Some("ask_question"), report())),
        hook(Kind::SessionReport, "senpai", "PostToolUse", matched(Some("ask_question"), report())),
        hook(Kind::SessionReport, "senpai", "Stop", Value::Object(report())),
        hook(Kind::SessionHook, "senpai-hook", "PreInvocation", Value::Object(handler(format!("{program} session hook agy"), Some(5)))),
    ]
}

fn kind_of(command: &str) -> Option<Kind> {
    let words = shlex_split(command).ok()?;
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let words = match words.as_slice() {
        ["[", "-s", _, "]", "&&", line @ .., "||", "echo", _] => line,
        line => line,
    };
    let (program, args) = words.split_first()?;
    let name = program.rsplit('/').next()?;
    if name != "senpai" {
        return None;
    }
    match args {
        ["guard", "claude" | "agy"] => Some(Kind::Guard),
        ["lint", "docs", "--hook"] => Some(Kind::LintDocs),
        ["session", "hook", _] => Some(Kind::SessionHook),
        ["session", "report", _] => Some(Kind::SessionReport),
        _ => None,
    }
}

fn next_edit(text: &str, hooks: &[Hook]) -> Result<Option<String>, String> {
    let top = root(text);
    let mut missing: Vec<&Hook> = hooks.iter().collect();
    for (group_at, group) in members(text, &top).iter().enumerate() {
        for (event_at, event) in members(text, &group.value).iter().enumerate() {
            let event_name = event.key.as_deref().unwrap_or_default();
            let is_here = |hook: &&Hook| Some(hook.group) == group.key.as_deref() && hook.event == event_name;
            for (entry_at, entry) in items(text, &event.value).iter().enumerate() {
                let value = json::loads_str(&text[entry.value.clone()]).map_err(|e| e.to_string())?;
                let list = value.get("hooks").and_then(Value::as_array);
                let handlers = list.map_or(std::slice::from_ref(&value), Vec::as_slice);
                let command = |handler: &Value| Some(handler.get("command")?.as_pystr()?.display());
                let kinds: Vec<Option<Kind>> = handlers.iter().map(|handler| kind_of(&command(handler)?)).collect();
                let Some(ours) = kinds.iter().position(Option::is_some) else { continue };
                if let Some(at) = missing.iter().position(|hook| is_here(hook) && hook.entry == value) {
                    missing.remove(at);
                    continue;
                }
                let path = [group_at, event_at, entry_at];
                if kinds.contains(&None) {
                    let list_at = members(text, &entry.value).iter().position(|member| member.key.as_deref() == Some("hooks"));
                    return Ok(Some(remove_and_prune(text, &[&path[..], &[list_at.unwrap_or_default(), ours]].concat())));
                }
                return Ok(Some(match missing.iter().find(|hook| is_here(hook) && Some(hook.kind) == kinds[ours]) {
                    Some(hook) => replace(text, &entry.value, &hook.entry),
                    None => remove_and_prune(text, &path),
                }));
            }
        }
    }
    let Some(Hook { group, event, entry, .. }) = missing.first() else { return Ok(None) };
    let find = |parent, key: &str| members(text, parent).into_iter().rfind(|member| member.key.as_deref() == Some(key));
    let not = |kind: &str, name: String| Err(format!("{name} is not a JSON {kind}; fix it by hand"));
    let entries = Value::Array(vec![entry.clone()]);
    let Some(held) = find(&top, group) else {
        return Ok(Some(insert(text, &top, Some(group), &Value::Object(Object::new().with(event, entries)))));
    };
    if !text[held.value.clone()].starts_with('{') {
        return not("object", group.to_string());
    }
    let Some(list) = find(&held.value, event) else { return Ok(Some(insert(text, &held.value, Some(event), &entries))) };
    if !text[list.value.clone()].starts_with('[') {
        return not("list", format!("{group}.{event}"));
    }
    Ok(Some(insert(text, &list.value, None, entry)))
}

/// Which of two members with one name counts is up to the program that reads the file.
fn no_name_twice(text: &str) -> Result<(), String> {
    let top = members(text, &root(text));
    let groups = top.iter().map(|group| members(text, &group.value));
    for group in groups.chain([members(text, &root(text))]) {
        let mut seen = HashSet::new();
        if let Some(twice) = group.into_iter().find_map(|member| member.key.filter(|key| !seen.insert(key.clone()))) {
            return Err(format!("it holds {twice} twice; fix it by hand"));
        }
    }
    Ok(())
}

fn with_hooks(text: &str, hooks: &[Hook]) -> Result<String, String> {
    if json::loads_str(text).map_err(|e| format!("not valid JSON ({e}); fix it by hand"))?.as_object().is_none() {
        return Err("the top level is not a JSON object; fix it by hand".into());
    }
    no_name_twice(text)?;
    let mut text = text.to_string();
    while let Some(next) = next_edit(&text, hooks)? {
        json::loads_str(&next).map_err(|e| format!("an edit would break this file ({e}); nothing changed"))?;
        text = next;
    }
    Ok(text)
}

enum Change {
    None,
    File { before: Option<String>, after: String },
    Link { source: PathBuf },
    Unlink,
}

pub struct Place {
    agent: &'static str,
    path: PathBuf,
    state: &'static str,
    change: Change,
}

impl Place {
    fn new(agent: &'static str, path: PathBuf, state: &'static str) -> Self {
        Self { agent, path, state, change: Change::None }
    }

    pub fn is_complete(&self, action: Action) -> bool {
        match action {
            Action::Remove => !matches!(self.state, "installed" | "stale" | "error"),
            _ => matches!(self.state, "installed" | "skipped" | "removed"),
        }
    }

    pub fn has_failed(&self) -> bool {
        self.state == "error"
    }

    pub fn to_value(&self) -> Value {
        let path = self.path.to_string_lossy().into_owned();
        Value::Object(Object::new().with("agent", self.agent).with("path", path).with("state", self.state))
    }

    fn write(&self) -> Result<(), String> {
        let failed = |e: std::io::Error| format!("{}: {e}", self.path.display());
        match &self.change {
            Change::None => Ok(()),
            Change::File { before, after } => {
                let path = real_file(&self.path)?;
                if read_text(&path)? != *before {
                    return Err(format!("{}: it changed in the meantime; run this again", self.path.display()));
                }
                os::write_atomic(&path, after.as_bytes())
            }
            Change::Link { source } => {
                os::write_atomic(&source.join("index.ts"), PI_EXTENSION.as_bytes())?;
                let new = self.path.with_file_name(format!("{}{}", os::STAGING_PREFIX, os::uuid4_hex()));
                fs::create_dir_all(self.path.parent().unwrap_or(&self.path)).map_err(failed)?;
                std::os::unix::fs::symlink(source, &new).and_then(|()| fs::rename(&new, &self.path)).map_err(failed)
            }
            Change::Unlink => fs::remove_file(&self.path).map_err(failed),
        }
    }

    pub fn apply(&mut self) {
        if let Err(message) = self.write() {
            eprintln!("senpai install: {message}");
            self.state = "error";
        }
    }
}

/// A settings file can be a link into a folder of dotfiles, and must stay one.
fn real_file(path: &Path) -> Result<PathBuf, String> {
    let is_link = path.symlink_metadata().is_ok_and(|found| found.is_symlink());
    let real = if is_link { fs::canonicalize(path).map_err(|e| format!("{}: {e}", path.display()))? } else { path.to_path_buf() };
    if real.exists() && !real.is_file() {
        return Err(format!("{}: it is not a file", path.display()));
    }
    Ok(real)
}

fn read_text(path: &Path) -> Result<Option<String>, String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

fn settings_place(agent: &'static str, path: PathBuf, hooks: &[Hook], action: Action) -> Result<Place, String> {
    let before = read_text(&real_file(&path)?)?;
    let text = before.clone().unwrap_or("{}\n".into());
    let edited = |hooks: &[Hook]| with_hooks(&text, hooks).map_err(|e| format!("{}: {e}", path.display()));
    let after = edited(if action == Action::Remove { &[] } else { hooks })?;
    let state = match (action, after == text) {
        (Action::Remove, true) => "missing",
        (Action::Remove, false) => "removed",
        (Action::Install, _) | (_, true) => "installed",
        (Action::Check, false) if edited(&[])? == text => "missing",
        (Action::Check, false) => "stale",
    };
    let change = if action == Action::Check || after == text { Change::None } else { Change::File { before, after } };
    Ok(Place { change, ..Place::new(agent, path, state) })
}

fn claude_files(home: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = fs::read_dir(home).into_iter().flatten().flatten().map(|entry| entry.path()).collect();
    found.retain(|folder| folder.file_name().is_some_and(|name| name.to_string_lossy().starts_with(".claude-")));
    found.sort();
    let others = found.into_iter().map(|folder| folder.join("settings.json")).filter(|path| path.symlink_metadata().is_ok());
    let mut seen = HashSet::new();
    let is_new = |path: &PathBuf| seen.insert(fs::canonicalize(path).unwrap_or_else(|_| path.clone()));
    std::iter::once(home.join(".claude/settings.json")).chain(others).filter(is_new).collect()
}

fn agy_file(home: &Path) -> PathBuf {
    home.join(".gemini/config/hooks.json")
}

fn pi_place(home: &Path, action: Action) -> Result<Place, String> {
    let path = home.join(".pi/agent/extensions/senpai");
    if !home.join(".pi/agent").is_dir() {
        return Ok(Place::new("pi", path, "skipped"));
    }
    let source = inbox::home().map_err(|e| e.message())?.join("integrations/pi");
    let link = fs::read_link(&path).ok();
    let is_ours = link.as_ref().is_some_and(|link| link.ends_with("integrations/pi"));
    let is_current = link.as_ref() == Some(&source) && fs::read_to_string(source.join("index.ts")).is_ok_and(|text| text == PI_EXTENSION);
    let (state, change) = match action {
        _ if !is_ours && path.symlink_metadata().is_ok() => ("foreign", Change::None),
        Action::Remove if is_ours => ("removed", Change::Unlink),
        Action::Check | Action::Remove if !is_ours => ("missing", Change::None),
        _ if is_current => ("installed", Change::None),
        Action::Install => ("installed", Change::Link { source }),
        _ => ("stale", Change::None),
    };
    Ok(Place { change, ..Place::new("pi", path, state) })
}

pub fn plan(home: &Path, action: Action) -> Result<Vec<Place>, String> {
    let binary = std::env::current_exe().map_err(|e| format!("unable to locate the senpai binary: {e}"))?;
    let program = shell_word(&binary)?;
    let mut places = Vec::new();
    for path in claude_files(home) {
        places.push(match path.parent().is_some_and(Path::is_dir) {
            true => settings_place("claude", path, &claude_hooks(&program), action)?,
            false => Place::new("claude", path, "skipped"),
        });
    }
    let path = agy_file(home);
    places.push(match path.parent().is_some_and(Path::is_dir) {
        true => settings_place("agy", path, &agy_hooks(&program), action)?,
        false => Place::new("agy", path, "skipped"),
    });
    places.push(pi_place(home, action)?);
    Ok(places)
}

/// Whether `senpai install --agents` ran here. Hooks written by hand hold no guard.
pub fn are_installed(home: &Path) -> bool {
    let has_guard = |path: PathBuf| fs::read_to_string(path).is_ok_and(|text| text.contains(" guard claude ||") || text.contains(" guard agy ||"));
    claude_files(home).into_iter().chain([agy_file(home)]).any(has_guard)
}
