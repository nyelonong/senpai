//! Every `.workbench.yaml` or `senpai.yaml` above a repository applies, so a
//! nearer one can add checks or require review but never drop one. `senpai
//! commit` and `senpai gate` always require the review, while `require_review`
//! controls which trusted workspaces `senpai install` protects with the Git
//! hook.

use std::collections::HashSet;
use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::error::{os_error, Error, Result};
use crate::json::{Object, Value};
use crate::os;
use crate::reviewer::{self, shlex_split, Ended};
use crate::yaml;

pub const CONFIG_ENV: &str = "SENPAI_CONFIG";
const PROJECT_NAME: &str = "senpai.yaml";
const WORKBENCH_NAME: &str = ".workbench.yaml";
const MAX_AGENT_CHECK: usize = 40;
const MAX_CONFIG_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ConfigKind {
    Global,
    Project,
    Workbench,
}

#[derive(Clone, Debug)]
pub struct Check {
    command: String,
    program: PathBuf,
    args: Vec<String>,
    directory: PathBuf,
}

#[derive(Clone, Debug, Default)]
pub struct WorkRules {
    pub max_active: Option<usize>,
    pub close_questions: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RunningRules {
    pub old_session_days: u64,
    pub left_on_days: u64,
}

impl Default for RunningRules {
    fn default() -> Self {
        Self { old_session_days: 3, left_on_days: 1 }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DocumentFolder {
    pub base: PathBuf,
    pub below: PathBuf,
}

impl DocumentFolder {
    pub fn is_whole(&self) -> bool {
        self.below.as_os_str().is_empty()
    }

    pub fn to_text(&self) -> String {
        let path = if self.is_whole() { self.base.clone() } else { self.base.join("**").join(&self.below) };
        path.to_string_lossy().into_owned()
    }
}

#[derive(Debug, Default)]
struct Settings {
    trusted_roots: Vec<PathBuf>,
    checks: Vec<Check>,
    require_review: Option<bool>,
    work: WorkRules,
    running: RunningRules,
    doc_tools: Vec<String>,
    go_config: Option<PathBuf>,
    agent_checks: Vec<String>,
    folders: Vec<DocumentFolder>,
    ask_before: Vec<String>,
    has_senpai: bool,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ReviewPolicy {
    pub global: bool,
    pub roots: Vec<PathBuf>,
    pub missing_roots: Vec<PathBuf>,
}

pub struct Config {
    global: Settings,
    home: Option<PathBuf>,
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

fn default_path() -> Option<PathBuf> {
    let base = env_path("XDG_CONFIG_HOME").filter(|p| p.is_absolute());
    base.or_else(|| env_path("HOME").map(|h| h.join(".config"))).map(|base| base.join("senpai/config.yaml"))
}

fn real(path: &Path) -> PathBuf {
    os::os_path(&os::realpath(&os::path_bytes(path))).to_path_buf()
}

impl Config {
    pub fn load() -> Result<Self> {
        let home = env_path("HOME");
        let global = match env_path(CONFIG_ENV) {
            Some(path) => read(&path, ConfigKind::Global)?,
            None => {
                let Some(path) = default_path() else {
                    return Err(Error::Usage(format!("unable to find the global config: set HOME or {CONFIG_ENV}")));
                };
                if exists(&path)? { read(&path, ConfigKind::Global)? } else { Settings::default() }
            }
        };
        Ok(Config { global, home: home.map(|h| real(&h)) })
    }

    pub fn work_rules() -> Result<WorkRules> {
        Ok(Self::global_settings()?.work)
    }

    pub fn running_rules() -> Result<RunningRules> {
        Ok(Self::global_settings()?.running)
    }

    pub fn doc_tools() -> Result<Vec<String>> {
        Ok(Self::global_settings()?.doc_tools)
    }

    pub fn folders() -> Result<Vec<DocumentFolder>> {
        Ok(Self::global_settings()?.folders)
    }

    pub fn global_path() -> PathBuf {
        env_path(CONFIG_ENV).or_else(default_path).unwrap_or_default()
    }

    pub fn go_config_for(repository: &Path) -> Result<Option<PathBuf>> {
        Ok(Self::load()?.ancestor_settings(repository)?.into_iter().find_map(|settings| settings.go_config))
    }

    fn global_settings() -> Result<Settings> {
        if env_path(CONFIG_ENV).or_else(default_path).is_none() {
            return Ok(Settings::default());
        }
        Ok(Self::load()?.global)
    }

    fn is_trusted(&self, directory: &Path) -> bool {
        self.global.trusted_roots.iter().any(|root| directory.starts_with(root))
    }

    fn ancestor_settings(&self, repository: &Path) -> Result<Vec<Settings>> {
        let repository = real(repository);
        let mut layers = Vec::new();
        for directory in up_to(&repository, self.home.as_deref()) {
            if let Some((path, kind)) = project_config_in(directory)? {
                match kind {
                    ConfigKind::Project => {
                        if !self.is_trusted(directory) {
                            return Err(Error::Usage(format!(
                                "{} is not under a trusted_roots entry of the global config, so its checks do not run; add its folder there if you trust it",
                                path.display()
                            )));
                        }
                        layers.push(read(&path, kind)?);
                    }
                    ConfigKind::Workbench => {
                        let settings = read(&path, kind)?;
                        if settings.has_senpai {
                            if !self.is_trusted(directory) {
                                return Err(Error::Usage(format!(
                                    "{} is not under a trusted_roots entry of the global config, so its checks do not run; add its folder there if you trust it",
                                    path.display()
                                )));
                            }
                            layers.push(settings);
                        }
                    }
                    ConfigKind::Global => unreachable!(),
                }
            }
        }
        Ok(layers)
    }

    pub fn checks_for(&self, repository: &Path) -> Result<Vec<Check>> {
        let mut layers: Vec<Vec<Check>> = self.ancestor_settings(repository)?.into_iter().map(|s| s.checks).collect();
        layers.push(self.global.checks.clone());
        Ok(layers.into_iter().rev().flatten().collect())
    }

    pub fn agent_checks_for(&self, repository: &Path) -> Result<Vec<String>> {
        let mut names = self.global.agent_checks.clone();
        for name in self.ancestor_settings(repository)?.into_iter().rev().flat_map(|settings| settings.agent_checks) {
            if !names.contains(&name) {
                names.push(name);
            }
        }
        Ok(names)
    }

    #[cfg(test)]
    pub fn require_review_for(&self, repository: &Path) -> Result<bool> {
        let layers = self.ancestor_settings(repository)?;
        Ok(self.global.require_review == Some(true) || layers.iter().any(|s| s.require_review == Some(true)))
    }

    pub fn review_policy(&self) -> Result<ReviewPolicy> {
        let mut raw_roots = Vec::new();
        let mut missing_roots = Vec::new();
        for root in &self.global.trusted_roots {
            match std::fs::symlink_metadata(root) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    missing_roots.push(root.clone());
                    continue;
                }
                Err(e) => {
                    return Err(Error::Usage(format!(
                        "unable to check trusted_roots entry {}: {}",
                        root.display(),
                        os_error(&e, Some(&os::path_bytes(root)))
                    )));
                }
                Ok(meta) => {
                    let is_dir = if meta.file_type().is_symlink() {
                        std::fs::metadata(root).map(|m| m.is_dir()).map_err(|e| {
                            Error::Usage(format!(
                                "unable to check trusted_roots entry {}: {}",
                                root.display(),
                                os_error(&e, Some(&os::path_bytes(root)))
                            ))
                        })?
                    } else {
                        meta.is_dir()
                    };
                    if !is_dir {
                        return Err(Error::Usage(format!("trusted_roots entry is not a directory: {}", root.display())));
                    }
                }
            }
            if let Some((path, kind)) = project_config_in(root)? {
                let settings = read(&path, kind)?;
                if settings.require_review == Some(true) {
                    raw_roots.push(root.clone());
                }
            }
        }
        raw_roots.sort();
        let mut roots: Vec<PathBuf> = Vec::new();
        for root in raw_roots {
            if !roots.iter().any(|kept| root.starts_with(kept)) {
                roots.push(root);
            }
        }
        Ok(ReviewPolicy { global: self.global.require_review == Some(true), roots, missing_roots })
    }
}

/// The commands to ask the person about, from every folder that was read. A list
/// can only make an agent ask more, so its folder needs no `trusted_roots` entry.
pub struct AskBefore {
    home: Option<PathBuf>,
    real_home: Option<PathBuf>,
    seen: HashSet<PathBuf>,
    pub lists: Vec<(PathBuf, Vec<String>)>,
}

impl Default for AskBefore {
    fn default() -> Self {
        let home = env_path("HOME");
        Self { real_home: home.as_deref().map(real), home, seen: HashSet::new(), lists: Vec::new() }
    }
}

impl AskBefore {
    /// Reads the folder and those above it. A file, a path that does not exist and
    /// a folder that nobody here can enter count as the folder above.
    pub fn read(&mut self, path: &Path) -> std::result::Result<(), String> {
        let written = os::os_path(&os::abspath(&os::path_bytes(path))).to_path_buf();
        let (home, real_home) = (self.home.clone(), self.real_home.clone());
        self.read_up(&written, home.as_deref())?;
        self.read_up(&real(path), real_home.as_deref())
    }

    fn read_up(&mut self, path: &Path, last: Option<&Path>) -> std::result::Result<(), String> {
        let Some(folder) = path.ancestors().find(|folder| folder.join(".").metadata().is_ok()) else { return Ok(()) };
        for directory in up_to(folder, last) {
            if !self.seen.insert(directory.to_path_buf()) {
                break;
            }
            let Some((path, kind)) = project_config_in(directory).map_err(|e| e.message())? else { continue };
            let commands = read(&path, kind).map_err(|e| e.message())?.ask_before;
            if !commands.is_empty() {
                self.lists.push((path, commands));
            }
        }
        Ok(())
    }
}

fn up_to<'a>(folder: &'a Path, last: Option<&'a Path>) -> impl Iterator<Item = &'a Path> {
    let mut is_past = false;
    folder.ancestors().take_while(move |directory| !std::mem::replace(&mut is_past, last == Some(*directory)))
}

fn project_config_in(directory: &Path) -> Result<Option<(PathBuf, ConfigKind)>> {
    let workbench = directory.join(WORKBENCH_NAME);
    let legacy = directory.join(PROJECT_NAME);
    let has_workbench = exists(&workbench)?;
    let has_legacy = exists(&legacy)?;
    if has_workbench && has_legacy {
        return Err(Error::Usage(format!(
            "{} has both {} and {}; keep one",
            directory.display(),
            WORKBENCH_NAME,
            PROJECT_NAME
        )));
    }
    if has_workbench {
        Ok(Some((workbench, ConfigKind::Workbench)))
    } else if has_legacy {
        Ok(Some((legacy, ConfigKind::Project)))
    } else {
        Ok(None)
    }
}

/// A dangling link counts as present, so that it fails instead of being skipped.
fn exists(path: &Path) -> Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(Error::Usage(format!("unable to read the config: {}", os_error(&e, Some(&os::path_bytes(path)))))),
    }
}

fn read(path: &Path, kind: ConfigKind) -> Result<Settings> {
    let path = os::os_path(&os::abspath(&os::path_bytes(path))).to_path_buf();
    let mut bytes = Vec::new();
    std::fs::File::open(&path)
        .and_then(|file| file.take(MAX_CONFIG_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|e| Error::Usage(format!("unable to read the config: {}", os_error(&e, Some(&os::path_bytes(&path))))))?;
    if bytes.len() as u64 > MAX_CONFIG_BYTES {
        return Err(Error::Usage(format!("{}: the config is larger than {MAX_CONFIG_BYTES} bytes", path.display())));
    }
    let text = String::from_utf8(bytes).map_err(|_| Error::Usage(format!("{}: the config is not UTF-8", path.display())))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let directory = path.parent().unwrap_or(Path::new("/"));
    parse(text, directory, kind).map_err(|message| Error::Usage(format!("{}: {message}", path.display())))
}

fn section<'a>(value: &'a Value, name: &str, known: &[&str]) -> std::result::Result<&'a Object, String> {
    let object = value.as_object().ok_or_else(|| format!("{name} must be a mapping"))?;
    match object.keys().find(|key| !known.iter().any(|k| *key == k)) {
        Some(key) => Err(format!("unsupported key in {name}: {}", key.display())),
        None => Ok(object),
    }
}

fn texts(value: &Value, name: &str) -> std::result::Result<Vec<String>, String> {
    let items = value.as_array().ok_or_else(|| format!("{name} must be a list"))?;
    let text = |item: &Value| item.as_pystr().filter(|s| !s.is_blank()).map(|s| s.display());
    items.iter().map(|item| text(item).ok_or_else(|| format!("{name} must hold non-empty texts"))).collect()
}

fn parse_checks(checks: &Value, directory: &Path, label: &str) -> std::result::Result<Vec<Check>, String> {
    let mut out = Vec::new();
    for command in texts(checks, label)? {
        if command.contains(['&', '|', ';', '<', '>', '$', '`']) {
            return Err(format!("{label} runs without a shell; put this in a script: {command}"));
        }
        let mut words = shlex_split(&command).map_err(|e| format!("{label}: {e}: {command}"))?;
        if words.first().is_none_or(String::is_empty) {
            return Err(format!("{label} names no program: {command}"));
        }
        let program = directory.join(os::os_path(&os::expanduser(words.remove(0).as_bytes())));
        out.push(Check { command, program, args: words, directory: directory.to_path_buf() });
    }
    Ok(out)
}

fn parse_work(work: &Object) -> std::result::Result<WorkRules, String> {
    let limit = |value: &Value| value.as_int().and_then(|n| usize::try_from(n).ok()).filter(|n| *n > 0);
    Ok(WorkRules {
        max_active: work.get("max_active").map(|value| limit(value).ok_or("work.max_active must be a number from 1")).transpose()?,
        close_questions: work.get("close_questions").map_or(Ok(Vec::new()), |value| texts(value, "work.close_questions"))?,
    })
}

fn parse_go_config(lint: &Object, directory: &Path) -> std::result::Result<Option<PathBuf>, String> {
    let Some(value) = lint.get("go_config") else { return Ok(None) };
    let path = value.as_pystr().filter(|text| !text.is_blank()).ok_or("senpai.lint.go_config must be a path")?;
    Ok(Some(directory.join(os::os_path(&os::expanduser(path.display().as_bytes())))))
}

fn parse_agent_checks(names: &Value, label: &str) -> std::result::Result<Vec<String>, String> {
    let mut found: Vec<String> = Vec::new();
    for name in texts(names, label)? {
        if name.chars().count() > MAX_AGENT_CHECK {
            return Err(format!("{label} must hold names of at most {MAX_AGENT_CHECK} characters: {name}"));
        }
        if !found.contains(&name) {
            found.push(name);
        }
    }
    Ok(found)
}

fn parse_ask_before(commands: &Value) -> std::result::Result<Vec<String>, String> {
    let commands = texts(commands, "senpai.ask_before")?;
    match commands.iter().find(|command| !command.contains(char::is_alphanumeric)) {
        Some(command) => Err(format!("senpai.ask_before names no command: {command}")),
        None => Ok(commands),
    }
}

pub fn parse_folder(text: &str) -> std::result::Result<DocumentFolder, String> {
    let path = os::expanduser(text.as_bytes());
    if !os::isabs(&path) {
        return Err(format!("folders must hold full paths: {text}"));
    }
    let path = os::os_path(&path);
    let (base, below): (PathBuf, PathBuf) = match path.iter().position(|name| name == "**") {
        Some(at) => (path.iter().take(at).collect(), path.iter().skip(at + 1).collect()),
        None => (path.iter().collect(), PathBuf::new()),
    };
    let is_plain = |path: &Path| !path.iter().any(|name| name == ".." || os::path_bytes(Path::new(name)).contains(&b'*'));
    if !is_plain(&base) || !is_plain(&below) || (base != path && below.as_os_str().is_empty()) {
        return Err(format!("folders can hold one `**`, with a folder name after it, and no other pattern: {text}"));
    }
    Ok(DocumentFolder { base, below })
}

fn parse(text: &str, directory: &Path, kind: ConfigKind) -> std::result::Result<Settings, String> {
    let mut settings = Settings::default();
    let value = yaml::parse(text)?;
    if value == Value::Null {
        settings.has_senpai = kind != ConfigKind::Workbench;
        return Ok(settings);
    }
    if kind == ConfigKind::Workbench {
        let root = value.as_object().ok_or_else(|| "the config must be a mapping".to_string())?;
        if root.contains_key("trusted_roots") {
            return Err("trusted_roots is allowed only in the global config".into());
        }
        for misplaced in ["guard", "commit", "require_review", "checks", "ask_before"] {
            if root.contains_key(misplaced) {
                return Err(format!("put senpai settings under `senpai:` in {WORKBENCH_NAME} (found `{misplaced}` at top level)"));
            }
        }
        if let Some(senpai_value) = root.get("senpai") {
            settings.has_senpai = true;
            if senpai_value.as_object().is_some_and(|o| o.contains_key("trusted_roots")) {
                return Err("trusted_roots is allowed only in the global config".into());
            }
            let senpai = section(senpai_value, "senpai", &["require_review", "checks", "lint", "agent_checks", "ask_before"])?;
            match senpai.get("require_review") {
                None => {}
                Some(Value::Bool(v)) => settings.require_review = Some(*v),
                Some(_) => return Err("senpai.require_review must be true or false".into()),
            }
            if let Some(checks) = senpai.get("checks") {
                settings.checks = parse_checks(checks, directory, "senpai.checks")?;
            }
            if let Some(names) = senpai.get("agent_checks") {
                settings.agent_checks = parse_agent_checks(names, "senpai.agent_checks")?;
            }
            if let Some(commands) = senpai.get("ask_before") {
                settings.ask_before = parse_ask_before(commands)?;
            }
            if let Some(lint) = senpai.get("lint") {
                settings.go_config = parse_go_config(section(lint, "senpai.lint", &["go_config"])?, directory)?;
            }
        }
        return Ok(settings);
    }
    settings.has_senpai = true;
    let config = section(&value, "the config", &["trusted_roots", "guard", "commit", "work", "running", "lint", "agent_checks", "folders"])?;
    if let Some(roots) = config.get("trusted_roots") {
        if kind != ConfigKind::Global {
            return Err("trusted_roots is allowed only in the global config".into());
        }
        for root in texts(roots, "trusted_roots")? {
            let root = os::expanduser(root.as_bytes());
            if !os::isabs(&root) {
                return Err(format!("trusted_roots must hold absolute paths: {}", String::from_utf8_lossy(&root)));
            }
            settings.trusted_roots.push(real(os::os_path(&root)));
        }
    }
    if let Some(work) = config.get("work") {
        if kind != ConfigKind::Global {
            return Err("work is allowed only in the global config".into());
        }
        settings.work = parse_work(section(work, "work", &["max_active", "close_questions"])?)?;
    }
    if let Some(running) = config.get("running") {
        if kind != ConfigKind::Global {
            return Err("running is allowed only in the global config".into());
        }
        let running = section(running, "running", &["old_session_days", "left_on_days"])?;
        let days = |name: &str, standard| match running.get(name) {
            None => Ok(standard),
            Some(value) => value.as_int().and_then(|n| u64::try_from(n).ok()).filter(|n| *n > 0).ok_or(format!("running.{name} must be a number from 1")),
        };
        settings.running = RunningRules {
            old_session_days: days("old_session_days", settings.running.old_session_days)?,
            left_on_days: days("left_on_days", settings.running.left_on_days)?,
        };
    }
    if let Some(lint) = config.get("lint") {
        if kind != ConfigKind::Global {
            return Err("lint is allowed only in the global config".into());
        }
        if let Some(tools) = section(lint, "lint", &["doc_tools"])?.get("doc_tools") {
            settings.doc_tools = texts(tools, "lint.doc_tools")?;
        }
    }
    if let Some(names) = config.get("agent_checks") {
        if kind != ConfigKind::Global {
            return Err("agent_checks is allowed only in the global config and in .workbench.yaml".into());
        }
        settings.agent_checks = parse_agent_checks(names, "agent_checks")?;
    }
    if let Some(folders) = config.get("folders") {
        if kind != ConfigKind::Global {
            return Err("folders is allowed only in the global config".into());
        }
        settings.folders = texts(folders, "folders")?.iter().map(|folder| parse_folder(folder)).collect::<std::result::Result<_, _>>()?;
    }
    if let Some(guard) = config.get("guard") {
        match section(guard, "guard", &["require_review"])?.get("require_review") {
            None => {}
            Some(Value::Bool(v)) => settings.require_review = Some(*v),
            Some(_) => return Err("guard.require_review must be true or false".into()),
        }
    }
    if let Some(commit) = config.get("commit") {
        if let Some(checks) = section(commit, "commit", &["checks"])?.get("checks") {
            settings.checks = parse_checks(checks, directory, "commit.checks")?;
        }
    }
    Ok(settings)
}

pub fn interruption(outcome: &str) -> Error {
    Error::Launcher(format!("the checks were interrupted\n{outcome}"))
}

impl Check {
    pub fn run(&self, repository: &Path, paths: &[OsString], timeout: u64, outcome: &str) -> Result<()> {
        let fail = |reason: String| {
            Error::Result(format!(
                "the check `{}` failed in {}: {reason}\n{outcome}",
                self.command,
                repository.display()
            ))
        };
        let mut command = Command::new(&self.program);
        command
            .args(&self.args)
            .args(paths)
            .current_dir(repository)
            .env("SENPAI_ROOT", &self.directory)
            .env("SENPAI_REPO", repository);
        let child = reviewer::start(&mut command).map_err(|e| fail(os_error(&e, Some(&os::path_bytes(&self.program)))))?;
        let finished = reviewer::watch(child, Some(timeout), |_| Ok(())).map_err(|ended| match ended {
            Ended::Interrupted => interruption(outcome),
            Ended::TimedOut => fail(format!("no result after {timeout} seconds")),
            Ended::Failed(error) => fail(error.message()),
        })?;
        // senpai's stdout carries only the JSON result.
        crate::diag::write(&String::from_utf8_lossy(&finished.output));
        if finished.status.success() {
            Ok(())
        } else {
            Err(fail(finished.status.to_string()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(text: &str, kind: ConfigKind) -> std::result::Result<Settings, String> {
        parse(text, Path::new("/ws"), kind)
    }

    #[test]
    fn work_rules_belong_to_the_global_config() {
        let text = "work:\n  max_active: 3\n  close_questions:\n    - What still runs?\n";
        let rules = parsed(text, ConfigKind::Global).unwrap().work;
        assert_eq!((rules.max_active, rules.close_questions), (Some(3), vec!["What still runs?".to_string()]));
        assert_eq!(parsed("trusted_roots: []\n", ConfigKind::Global).unwrap().work.max_active, None);
        assert!(parsed(text, ConfigKind::Project).unwrap_err().contains("only in the global config"));
        for bad in ["work: 3\n", "work:\n  max_active: 0\n", "work:\n  max_active: three\n", "work:\n  close_questions: Why?\n", "work:\n  limit: 3\n"] {
            assert!(parsed(bad, ConfigKind::Global).unwrap_err().contains("work"), "{bad}");
        }
    }

    #[test]
    fn the_days_of_the_running_programs_belong_to_the_global_config() {
        let text = "running:\n  old_session_days: 5\n";
        assert_eq!(parsed(text, ConfigKind::Global).unwrap().running, RunningRules { old_session_days: 5, left_on_days: 1 });
        assert_eq!(parsed("running:\n  left_on_days: 2\n", ConfigKind::Global).unwrap().running, RunningRules { old_session_days: 3, left_on_days: 2 });
        assert!(parsed(text, ConfigKind::Project).unwrap_err().contains("only in the global config"));
        for bad in ["running: 5\n", "running:\n  old_session_days: 0\n", "running:\n  left_on_days: soon\n", "running:\n  days: 5\n"] {
            assert!(parsed(bad, ConfigKind::Global).unwrap_err().contains("running"), "{bad}");
        }
    }

    #[test]
    fn the_folders_of_documents_are_full_paths_in_the_global_config() {
        let folders = parsed("folders: [/notes/, \"/code/**/docs\", \"/code/**/docs/plans\"]\n", ConfigKind::Global).unwrap().folders;
        let shapes: Vec<_> = folders.iter().map(|folder| (folder.base.to_str().unwrap(), folder.below.to_str().unwrap())).collect();
        assert_eq!(shapes, [("/notes", ""), ("/code", "docs"), ("/code", "docs/plans")]);
        assert!(parsed("trusted_roots: []\n", ConfigKind::Global).unwrap().folders.is_empty());
        assert!(parsed("folders: [/notes]\n", ConfigKind::Project).unwrap_err().contains("only in the global config"));
        assert!(parsed("senpai:\n  folders: [/notes]\n", ConfigKind::Workbench).unwrap_err().contains("folders"));
        for bad in ["/notes", "[1]", "['']", "[notes]", "[\"/code/*/docs\"]", "[\"/code/**\"]", "[\"/code/**/a/**/b\"]", "[\"/code/**/../b\"]", "[\"/code/doc*\"]"] {
            assert!(parsed(&format!("folders: {bad}\n"), ConfigKind::Global).unwrap_err().contains("folders"), "{bad}");
        }
    }

    #[test]
    fn agent_checks_are_names_in_the_global_config_or_a_workspace() {
        assert_eq!(parsed("agent_checks: [comments, bugs, comments]\n", ConfigKind::Global).unwrap().agent_checks, ["comments", "bugs"]);
        assert_eq!(parsed("senpai:\n  agent_checks: [copy]\n", ConfigKind::Workbench).unwrap().agent_checks, ["copy"]);
        assert!(parsed("agent_checks: [copy]\n", ConfigKind::Project).unwrap_err().contains("only in the global config"));
        for bad in ["agent_checks: comments\n".to_string(), "agent_checks: [1]\n".into(), format!("agent_checks: [{}]\n", "x".repeat(41))] {
            assert!(parsed(&bad, ConfigKind::Global).unwrap_err().contains("agent_checks"), "{bad}");
        }
    }

    #[test]
    fn the_tools_of_a_lint_are_global_and_its_go_config_belongs_to_a_workspace() {
        assert_eq!(parsed("lint:\n  doc_tools: [shop]\n", ConfigKind::Global).unwrap().doc_tools, ["shop"]);
        assert!(parsed("lint: {}\n", ConfigKind::Global).unwrap().doc_tools.is_empty());
        assert!(parsed("lint:\n  doc_tools: [shop]\n", ConfigKind::Project).unwrap_err().contains("only in the global config"));
        for bad in ["lint: x\n", "lint:\n  doc_tools: shop\n", "lint:\n  go_config: go.yml\n"] {
            assert!(parsed(bad, ConfigKind::Global).unwrap_err().contains("lint"), "{bad}");
        }
        let workspace = parsed("senpai:\n  lint:\n    go_config: bin/go.yml\n", ConfigKind::Workbench).unwrap();
        assert_eq!(workspace.go_config, Some(PathBuf::from("/ws/bin/go.yml")));
        for bad in ["lint: x\n", "lint:\n    go_config: ''\n", "lint:\n    go_config: [x]\n", "lint:\n    doc_tools: [shop]\n"] {
            assert!(parsed(&format!("senpai:\n  {bad}"), ConfigKind::Workbench).unwrap_err().contains("lint"), "{bad}");
        }
    }

    #[test]
    fn the_commands_to_ask_about_belong_to_the_senpai_section_of_a_workspace() {
        assert_eq!(parsed("senpai:\n  ask_before:\n    - git push\n    - ./release.sh\n", ConfigKind::Workbench).unwrap().ask_before, ["git push", "./release.sh"]);
        for bad in ["ask_before: [git push]\n", "senpai:\n  ask_before: git push\n", "senpai:\n  ask_before: true\n", "senpai:\n  ask_before: ['&&']\n", "senpai:\n  ask-before: [git push]\n", "senpai:\n  lint:\n    ask_before: [git push]\n"] {
            assert!(parsed(bad, ConfigKind::Workbench).is_err(), "{bad}");
        }
        for kind in [ConfigKind::Global, ConfigKind::Project] {
            assert!(parsed("ask_before: [git push]\n", kind).unwrap_err().contains("ask_before"));
        }
    }

    #[test]
    fn check_programs_resolve_from_the_config_folder() {
        let settings = parsed("commit:\n  checks:\n    - bin/one --flag 'a b'\n    - /abs/two\n    - three\n", ConfigKind::Project).unwrap();
        let programs: Vec<&Path> = settings.checks.iter().map(|c| c.program.as_path()).collect();
        assert_eq!(programs, [Path::new("/ws/bin/one"), Path::new("/abs/two"), Path::new("/ws/three")]);
        assert_eq!(settings.checks[0].args, ["--flag", "a b"]);
    }

    #[test]
    fn workbench_yaml_reads_senpai_section_and_ignores_other_tools() {
        let sketch_example = "\
# ~/work/shop/.workbench.yaml
senpai:
  require_review: true
  checks: [bin/check-comments, bin/check-tests, bin/check-copy]
linter:
  strict: true
  rules:
    shop-web:
      paths: [\"public/*.json\", \"src/**/*.tsx\"]   # comment
      ignore: [\"src/*.gen.ts\", \"src/*.snap\"]
      max_lines: 8
runner:
  services:
    web: {repo: shop-web, port: 0, alias: [w, site]}
    api: {repo: shop-api, port: 1, alias: [a, rest]}
empty_tool:
";
        let settings = parsed(sketch_example, ConfigKind::Workbench).unwrap();
        assert!(settings.has_senpai);
        assert_eq!(settings.require_review, Some(true));
        let programs: Vec<&Path> = settings.checks.iter().map(|c| c.program.as_path()).collect();
        assert_eq!(
            programs,
            [
                Path::new("/ws/bin/check-comments"),
                Path::new("/ws/bin/check-tests"),
                Path::new("/ws/bin/check-copy"),
            ]
        );

        let no_senpai = parsed("linter:\n  strict: true\nrunner:\n", ConfigKind::Workbench).unwrap();
        assert!(!no_senpai.has_senpai);
        assert_eq!(no_senpai.require_review, None);
        assert!(no_senpai.checks.is_empty());
    }

    #[test]
    fn a_config_that_cannot_be_fully_understood_is_refused() {
        for bad in [
            "chekcs: []\n",
            "commit:\n  check:\n    - x\n",
            "commit:\n  checks:\n",
            "commit:\n  checks: x\n",
            "commit:\n  checks: [1]\n",
            "commit:\n  checks: ['']\n",
            "commit:\n  checks: [\"'open\"]\n",
            "commit:\n",
            "guard:\n  require_review: 'no'\n",
            "commit:\n  checks: ['ok && ./fail']\n",
            "commit:\n  checks: ['ok; fail']\n",
            "commit:\n  checks: ['ok $HOME']\n",
            "trusted_roots: [relative]\n",
            "- x\n",
        ] {
            assert!(parsed(bad, ConfigKind::Global).is_err(), "{bad:?}");
        }
        assert!(parsed("trusted_roots: []\n", ConfigKind::Project).unwrap_err().contains("trusted_roots"));

        for bad_wb in [
            "senpai:\n",
            "senpai: true\n",
            "senpai: [1]\n",
            "senpai:\nrequire_review: true\n",
            "senpai:\n  check: [x]\n",
            "senpai:\n  trusted_roots: [/]\n",
            "senpai:\n  require_review: 'no'\n",
            "senpai:\n  checks: x\n",
            "senpai:\n  checks: ['ok && ./fail']\n",
            "senpai:\n  checks: ['']\n",
            "guard:\n  require_review: true\n",
            "commit:\n  checks: [x]\n",
            "require_review: true\n",
            "checks: [x]\n",
            "trusted_roots: [/]\n",
            "- x\n",
            "linter:\n\tbad: 1\n",
        ] {
            assert!(parsed(bad_wb, ConfigKind::Workbench).is_err(), "{bad_wb:?}");
        }
    }

    #[test]
    fn require_review_tightens_only_and_deduplicates_nested_roots() {
        let base = std::env::temp_dir().join(format!("senpai-cfg-{}", os::uuid4_hex()));
        let ws = base.join("ws");
        let sub = ws.join("sub");
        let repo = sub.join("repo");
        let other = base.join("other");
        let missing = base.join("missing");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let ws_real = real(&ws);
        let sub_real = real(&sub);
        let other_real = real(&other);
        let missing_real = real(&missing);

        std::fs::write(ws.join(".workbench.yaml"), "senpai:\n  require_review: true\n").unwrap();
        std::fs::write(sub.join(".workbench.yaml"), "senpai:\n  require_review: false\n").unwrap();
        std::fs::write(other.join(".workbench.yaml"), "senpai:\n  require_review: true\n").unwrap();

        let cfg = Config {
            global: Settings {
                trusted_roots: vec![sub_real.clone(), ws_real.clone(), other_real.clone(), missing_real.clone()],
                checks: Vec::new(),
                require_review: None,
                work: WorkRules::default(),
                running: RunningRules::default(),
                doc_tools: Vec::new(),
                go_config: None,
                agent_checks: Vec::new(),
                folders: Vec::new(),
                ask_before: Vec::new(),
                has_senpai: true,
            },
            home: Some(real(&base)),
        };
        assert!(cfg.require_review_for(&repo).unwrap());

        std::fs::write(sub.join(".workbench.yaml"), "senpai:\n  require_review: true\n").unwrap();
        let policy = cfg.review_policy().unwrap();
        let mut expected_roots = vec![other_real.clone(), ws_real.clone()];
        expected_roots.sort();
        assert_eq!(policy, ReviewPolicy { global: false, roots: expected_roots, missing_roots: vec![missing_real] });

        std::fs::write(ws.join("senpai.yaml"), "guard:\n  require_review: true\n").unwrap();
        assert!(cfg.require_review_for(&repo).unwrap_err().message().contains("keep one"));
        assert!(cfg.review_policy().unwrap_err().message().contains("keep one"));
        let _ = std::fs::remove_dir_all(&base);
    }
}
