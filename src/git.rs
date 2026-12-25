use std::ffi::{OsStr, OsString};
use std::process::{Command, Stdio};

use crate::error::{Error, Result};
use crate::pystr::PyStr;

/// Runs git in `root` and returns raw stdout. Output is captured so git
/// chatter never reaches this client's stdout.
pub trait Git {
    fn run(&self, root: &[u8], args: &[OsString], allowed: &[i32]) -> Result<Vec<u8>>;
}

pub struct SystemGit;

impl Git for SystemGit {
    fn run(&self, root: &[u8], args: &[OsString], allowed: &[i32]) -> Result<Vec<u8>> {
        run_with(&[as_stored()], root, args, allowed)
    }
}

pub type Variables = Vec<(OsString, OsString)>;

/// `git replace` shows other content than the object that a commit holds.
pub fn as_stored() -> (OsString, OsString) {
    ("GIT_NO_REPLACE_OBJECTS".into(), "1".into())
}

/// Git with more variables in its environment.
pub struct GitWith(pub Variables);

impl Git for GitWith {
    fn run(&self, root: &[u8], args: &[OsString], allowed: &[i32]) -> Result<Vec<u8>> {
        run_with(&self.0, root, args, allowed)
    }
}

fn run_with(variables: &[(OsString, OsString)], root: &[u8], args: &[OsString], allowed: &[i32]) -> Result<Vec<u8>> {
    let root_display = PyStr::decode_surrogateescape(root).display();
    let output = Command::new("git")
        .arg("-C")
        .arg(crate::os::os_path(root))
        .args(args)
        .envs(variables.iter().map(|(name, value)| (name, value)))
        .stdin(Stdio::null())
        .output()
        .map_err(|e| Error::Git(format!("unable to run git in {root_display}: {}", crate::error::os_error(&e, Some(b"git")))))?;
    let code = output.status.code().unwrap_or(-1);
    if !allowed.contains(&code) {
        let detail = String::from_utf8_lossy(&output.stderr).trim_matches(crate::pystr::py_isspace_char).to_string();
        let first = args.first().map(|a| a.to_string_lossy().into_owned()).unwrap_or_default();
        let detail = if detail.is_empty() { format!("exit code {code}") } else { detail };
        return Err(Error::Git(format!("git {first} failed in {root_display}: {detail}")));
    }
    Ok(output.stdout)
}

const CONFIG_COUNT: &str = "GIT_CONFIG_COUNT";

/// Settings for one command, after those that the caller of senpai already gave this way.
pub fn settings<K: AsRef<OsStr>>(settings: &[(K, OsString)]) -> Variables {
    let before = settings_count();
    let mut variables: Variables = vec![(CONFIG_COUNT.into(), (before + settings.len()).to_string().into())];
    for (index, (key, value)) in settings.iter().enumerate() {
        let number = before + index;
        variables.push((format!("GIT_CONFIG_KEY_{number}").into(), key.as_ref().into()));
        variables.push((format!("GIT_CONFIG_VALUE_{number}").into(), value.clone()));
    }
    variables
}

pub fn settings_count() -> usize {
    std::env::var(CONFIG_COUNT).ok().and_then(|count| count.parse().ok()).unwrap_or(0)
}

/// Leaves the first `count` settings, those from before `settings` added its own.
pub fn keep_settings(command: &mut Command, count: usize) {
    for number in count..settings_count() {
        command.env_remove(format!("GIT_CONFIG_KEY_{number}")).env_remove(format!("GIT_CONFIG_VALUE_{number}"));
    }
    match count {
        0 => command.env_remove(CONFIG_COUNT),
        _ => command.env(CONFIG_COUNT, count.to_string()),
    };
}

/// The same for a command that Git gives to the shell.
pub fn keeping_settings(command: &[u8], count: usize) -> Vec<u8> {
    let first = match count {
        0 => format!("unset {CONFIG_COUNT}; "),
        _ => format!("export {CONFIG_COUNT}={count}; "),
    };
    [first.as_bytes(), command].concat()
}

pub fn args(items: &[&str]) -> Vec<OsString> {
    items.iter().map(OsString::from).collect()
}

pub fn run(git: &dyn Git, root: &[u8], items: &[&str]) -> Result<Vec<u8>> {
    git.run(root, &args(items), &[0])
}

/// Where Git keeps one of its own files.
pub fn path(git: &dyn Git, root: &[u8], name: &str) -> Result<Vec<u8>> {
    let mut output = run(git, root, &["rev-parse", "--path-format=absolute", "--git-path", name])?;
    if output.ends_with(b"\n") {
        output.pop();
    }
    Ok(output)
}
