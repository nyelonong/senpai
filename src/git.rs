use std::ffi::OsString;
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
        run_with(&[], root, args, allowed)
    }
}

pub type Variables = Vec<(OsString, OsString)>;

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
pub fn settings(settings: &[(&str, OsString)]) -> Variables {
    let before = settings_count();
    let mut variables: Variables = vec![(CONFIG_COUNT.into(), (before + settings.len()).to_string().into())];
    for (index, (key, value)) in settings.iter().enumerate() {
        let number = before + index;
        variables.push((format!("GIT_CONFIG_KEY_{number}").into(), key.into()));
        variables.push((format!("GIT_CONFIG_VALUE_{number}").into(), value.clone()));
    }
    variables
}

fn settings_count() -> usize {
    std::env::var(CONFIG_COUNT).ok().and_then(|count| count.parse().ok()).unwrap_or(0)
}

/// Takes the one setting away again that `settings` gave to this process.
pub fn undo_last_setting(command: &mut Command) {
    let Some(last) = settings_count().checked_sub(1) else { return };
    command.env_remove(format!("GIT_CONFIG_KEY_{last}")).env_remove(format!("GIT_CONFIG_VALUE_{last}"));
    match last {
        0 => command.env_remove(CONFIG_COUNT),
        _ => command.env(CONFIG_COUNT, last.to_string()),
    };
}

pub fn args(items: &[&str]) -> Vec<OsString> {
    items.iter().map(OsString::from).collect()
}

pub fn run(git: &dyn Git, root: &[u8], items: &[&str]) -> Result<Vec<u8>> {
    git.run(root, &args(items), &[0])
}
