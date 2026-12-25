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

pub struct GitWith(pub Variables);

impl Git for GitWith {
    fn run(&self, root: &[u8], args: &[OsString], allowed: &[i32]) -> Result<Vec<u8>> {
        run_with(&self.0, root, args, allowed)
    }
}

/// On macOS, Git composes the letters of its arguments (`e` and an accent become one letter), so
/// it would miss a tracked file whose name is stored the other way. Only `status` keeps the
/// setting of the person, because it lists new files as `git add` would name them, and `commit`,
/// because its hooks see the setting.
fn names_as_given(variables: &[(OsString, OsString)], args: &[OsString]) -> Variables {
    if args.first().is_some_and(|command| command == "status" || command == "commit") {
        return Vec::new();
    }
    let given = variables.iter().find(|(name, _)| name == CONFIG_COUNT).and_then(|(_, count)| count.to_str()?.parse().ok());
    settings_after(given.unwrap_or_else(settings_count), &[("core.precomposeunicode", "false".into())])
}

/// `git rev-parse` prints its arguments as Git reads them, so on macOS with composed letters.
pub fn composed(git: &dyn Git, root: &[u8], names: &[Vec<u8>]) -> Result<Vec<Vec<u8>>> {
    let mut found = Vec::new();
    for names in names.chunks(PATHS_PER_CALL) {
        let mut arguments = args(&["-c", "core.precomposeunicode=true", "rev-parse", "--"]);
        arguments.extend(names.iter().map(|name| crate::os::os_string(name.clone())));
        let output = git.run(root, &arguments, &[0])?;
        found.extend(output.split(|&byte| byte == b'\n').skip(1).take(names.len()).map(<[u8]>::to_vec));
    }
    Ok(found)
}

fn run_with(variables: &[(OsString, OsString)], root: &[u8], args: &[OsString], allowed: &[i32]) -> Result<Vec<u8>> {
    let root_display = PyStr::decode_surrogateescape(root).display();
    let output = Command::new("git")
        .arg("-C")
        .arg(crate::os::os_path(root))
        .args(args)
        .envs(variables.iter().map(|(name, value)| (name, value)))
        .envs(names_as_given(variables, args))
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
pub const PATHS_PER_CALL: usize = 500;

pub fn settings<K: AsRef<OsStr>>(settings: &[(K, OsString)]) -> Variables {
    settings_after(settings_count(), settings)
}

fn settings_after<K: AsRef<OsStr>>(before: usize, settings: &[(K, OsString)]) -> Variables {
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

pub fn drop_new_settings(command: &mut Command, count: usize) {
    for number in count..settings_count() {
        command.env_remove(format!("GIT_CONFIG_KEY_{number}")).env_remove(format!("GIT_CONFIG_VALUE_{number}"));
    }
    match count {
        0 => command.env_remove(CONFIG_COUNT),
        _ => command.env(CONFIG_COUNT, count.to_string()),
    };
}

pub fn shell_without_new_settings(command: &[u8], count: usize) -> Vec<u8> {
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

pub fn path(git: &dyn Git, root: &[u8], name: &str) -> Result<Vec<u8>> {
    let mut output = run(git, root, &["rev-parse", "--path-format=absolute", "--git-path", name])?;
    if output.ends_with(b"\n") {
        output.pop();
    }
    Ok(output)
}
