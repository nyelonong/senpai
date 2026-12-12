//! Every `senpai.yaml` above a repository applies, so a nearer one can add
//! checks but never drop one. None can drop the review: `commit` and `gate`
//! always require it, whatever `guard.require_review` says.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::error::{os_error, Error, Result};
use crate::json::{Object, Value};
use crate::os;
use crate::reviewer::shlex_split;
use crate::yaml;

pub const CONFIG_ENV: &str = "SENPAI_CONFIG";
const PROJECT_NAME: &str = "senpai.yaml";

#[derive(Clone, Debug)]
pub struct Check {
    command: String,
    program: PathBuf,
    args: Vec<String>,
    directory: PathBuf,
}

#[derive(Debug, Default)]
struct Settings {
    trusted_roots: Vec<PathBuf>,
    checks: Vec<Check>,
}

pub struct Config {
    global: Settings,
    home: Option<PathBuf>,
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

fn real(path: &Path) -> PathBuf {
    os::os_path(&os::realpath(&os::path_bytes(path))).to_path_buf()
}

impl Config {
    pub fn load() -> Result<Self> {
        let home = env_path("HOME");
        let global = match env_path(CONFIG_ENV) {
            Some(path) => read(&path, true)?,
            None => {
                let base = env_path("XDG_CONFIG_HOME").filter(|p| p.is_absolute());
                let Some(base) = base.or_else(|| home.as_ref().map(|h| h.join(".config"))) else {
                    return Err(Error::Usage(format!("unable to find the global config: set HOME or {CONFIG_ENV}")));
                };
                let path = base.join("senpai/config.yaml");
                if exists(&path)? { read(&path, true)? } else { Settings::default() }
            }
        };
        Ok(Config { global, home: home.map(|h| real(&h)) })
    }

    pub fn checks_for(&self, repository: &Path) -> Result<Vec<Check>> {
        let mut layers = Vec::new();
        for directory in repository.ancestors() {
            let path = directory.join(PROJECT_NAME);
            if exists(&path)? {
                if !self.global.trusted_roots.iter().any(|root| directory.starts_with(root)) {
                    return Err(Error::Usage(format!(
                        "{} is not under a trusted_roots entry of the global config, so its checks do not run; add its folder there if you trust it",
                        path.display()
                    )));
                }
                layers.push(read(&path, false)?.checks);
            }
            if self.home.as_deref() == Some(directory) {
                break;
            }
        }
        layers.push(self.global.checks.clone());
        Ok(layers.into_iter().rev().flatten().collect())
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

fn read(path: &Path, global: bool) -> Result<Settings> {
    let path = os::os_path(&os::abspath(&os::path_bytes(path))).to_path_buf();
    let text = std::fs::read_to_string(&path)
        .map_err(|e| Error::Usage(format!("unable to read the config: {}", os_error(&e, Some(&os::path_bytes(&path))))))?;
    let directory = path.parent().unwrap_or(Path::new("/"));
    parse(&text, directory, global).map_err(|message| Error::Usage(format!("{}: {message}", path.display())))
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

fn parse(text: &str, directory: &Path, global: bool) -> std::result::Result<Settings, String> {
    let mut settings = Settings::default();
    let value = yaml::parse(text)?;
    if value == Value::Null {
        return Ok(settings);
    }
    let config = section(&value, "the config", &["trusted_roots", "guard", "commit"])?;
    if let Some(roots) = config.get("trusted_roots") {
        if !global {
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
    if let Some(guard) = config.get("guard") {
        if !matches!(section(guard, "guard", &["require_review"])?.get("require_review"), None | Some(Value::Bool(_))) {
            return Err("guard.require_review must be true or false".into());
        }
    }
    if let Some(commit) = config.get("commit") {
        if let Some(checks) = section(commit, "commit", &["checks"])?.get("checks") {
            for command in texts(checks, "commit.checks")? {
                if command.contains(['&', '|', ';', '<', '>', '$', '`']) {
                    return Err(format!("commit.checks runs without a shell; put this in a script: {command}"));
                }
                let mut words = shlex_split(&command).map_err(|e| format!("commit.checks: {e}: {command}"))?;
                if words.first().is_none_or(String::is_empty) {
                    return Err(format!("commit.checks names no program: {command}"));
                }
                let program = directory.join(os::os_path(&os::expanduser(words.remove(0).as_bytes())));
                settings.checks.push(Check { command, program, args: words, directory: directory.to_path_buf() });
            }
        }
    }
    Ok(settings)
}

impl Check {
    pub fn run(&self, repository: &Path, paths: &[OsString]) -> Result<()> {
        let fail = |reason: String| {
            Error::Result(format!(
                "the check `{}` failed in {}: {reason}\nnothing was committed; the approval still stands",
                self.command,
                repository.display()
            ))
        };
        let output = Command::new(&self.program)
            .args(&self.args)
            .args(paths)
            .current_dir(repository)
            .env("SENPAI_ROOT", &self.directory)
            .env("SENPAI_REPO", repository)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| fail(os_error(&e, Some(&os::path_bytes(&self.program)))))?;
        // senpai's stdout carries only the JSON result.
        for stream in [&output.stdout, &output.stderr] {
            crate::diag::write(&String::from_utf8_lossy(stream));
        }
        if output.status.success() {
            Ok(())
        } else {
            Err(fail(output.status.to_string()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(text: &str, global: bool) -> std::result::Result<Settings, String> {
        parse(text, Path::new("/ws"), global)
    }

    #[test]
    fn check_programs_resolve_from_the_config_folder() {
        let settings = parsed("commit:\n  checks:\n    - bin/one --flag 'a b'\n    - /abs/two\n    - three\n", false).unwrap();
        let programs: Vec<&Path> = settings.checks.iter().map(|c| c.program.as_path()).collect();
        assert_eq!(programs, [Path::new("/ws/bin/one"), Path::new("/abs/two"), Path::new("/ws/three")]);
        assert_eq!(settings.checks[0].args, ["--flag", "a b"]);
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
            assert!(parsed(bad, true).is_err(), "{bad:?}");
        }
        assert!(parsed("trusted_roots: []\n", false).unwrap_err().contains("trusted_roots"));
    }
}
