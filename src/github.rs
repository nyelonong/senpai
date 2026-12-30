//! Reads a pull request through the GitHub CLI. senpai only reads here: it
//! never fetches, comments on or approves anything on GitHub.

use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;

use crate::error::{os_error, Error, Result};
use crate::json::{self, Object, Value};
use crate::inbox::HelperFailure;
use crate::pystr::PyStr;
use crate::{inbox, os, yaml};

const FIELDS: &str = "number,url,title,body,baseRefName,baseRefOid,headRefName,headRefOid,commits";

#[derive(Clone, Debug, PartialEq)]
pub struct Commit {
    pub oid: String,
    pub headline: PyStr,
    pub author: PyStr,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PullRequest {
    pub number: i128,
    pub url: PyStr,
    pub title: PyStr,
    pub body: PyStr,
    pub base_ref: PyStr,
    pub base_oid: String,
    pub head_ref: PyStr,
    pub head_oid: String,
    pub commits: Vec<Commit>,
}

impl PullRequest {
    pub fn payload(&self) -> Value {
        let commits = self
            .commits
            .iter()
            .map(|c| {
                Value::Object(
                    Object::new().with("oid", c.oid.as_str()).with("headline", &c.headline).with("author", &c.author),
                )
            })
            .collect::<Vec<_>>();
        Value::Object(
            Object::new()
                .with("number", Value::Int(self.number))
                .with("url", &self.url)
                .with("title", &self.title)
                .with("body", &self.body)
                .with("base_ref", &self.base_ref)
                .with("head_ref", &self.head_ref)
                .with("commits", commits),
        )
    }
}

/// Runs `gh pr view` in `root`. Any failure, including a missing or
/// logged-out `gh`, is an error, so no review can be approved without it.
pub fn view(root: &[u8], pr: &str) -> Result<PullRequest> {
    let output = Command::new("gh")
        .args(["pr", "view", pr, "--json", FIELDS])
        .current_dir(os::os_path(root))
        .env_remove("GH_REPO")
        .env("GH_PROMPT_DISABLED", "1")
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| Error::Other(format!("unable to run gh: {}", os_error(&e, Some(b"gh")))))?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let code = output.status.code().unwrap_or(-1);
        let detail = if detail.is_empty() { format!("exit code {code}") } else { detail };
        return Err(Error::Other(format!("gh pr view {pr} failed: {detail}")));
    }
    let pull_request = parse(&output.stdout)?;
    if pr.bytes().all(|b| b.is_ascii_digit()) && pull_request.number.to_string() != pr {
        return Err(Error::Other(format!("gh returned pull request #{} for #{pr}", pull_request.number)));
    }
    Ok(pull_request)
}

fn is_object_id(text: &str) -> bool {
    (40..=64).contains(&text.len()) && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn parse(data: &[u8]) -> Result<PullRequest> {
    let invalid = |what: &str| Error::Other(format!("gh returned an invalid pull request: {what}"));
    let text = std::str::from_utf8(data).map_err(|_| invalid("not UTF-8"))?;
    let value = json::loads_str(text).map_err(|_| invalid("not JSON"))?;
    let object = value.as_object().ok_or_else(|| invalid("not an object"))?;
    let text = |key: &str| -> Result<PyStr> {
        object.get(key).and_then(Value::as_pystr).cloned().ok_or_else(|| invalid(key))
    };
    let oid = |key: &str| -> Result<String> {
        let value = text(key)?.display();
        if is_object_id(&value) { Ok(value) } else { Err(invalid(key)) }
    };
    let number = object.get("number").filter(|v| v.is_positive_integer()).and_then(Value::as_int).ok_or_else(|| invalid("number"))?;
    let mut commits = Vec::new();
    for item in object.get("commits").and_then(Value::as_array).ok_or_else(|| invalid("commits"))? {
        let commit = item.as_object().ok_or_else(|| invalid("commit"))?;
        let oid = commit.get("oid").and_then(Value::as_pystr).map(PyStr::display).filter(|o| is_object_id(o));
        let author = commit
            .get("authors")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(|a| a.get("login").filter(|l| !matches!(l, Value::Str(s) if s.is_empty())).or_else(|| a.get("name")))
            .and_then(Value::as_pystr)
            .cloned()
            .unwrap_or_default();
        commits.push(Commit {
            oid: oid.ok_or_else(|| invalid("commit oid"))?,
            headline: commit.get("messageHeadline").and_then(Value::as_pystr).cloned().unwrap_or_default(),
            author,
        });
    }
    let url = text("url")?;
    if !url.starts_with("https://") {
        return Err(invalid("url"));
    }
    Ok(PullRequest {
        number,
        url,
        title: text("title")?,
        body: text("body")?,
        base_ref: text("baseRefName")?,
        base_oid: oid("baseRefOid")?,
        head_ref: text("headRefName")?,
        head_oid: oid("headRefOid")?,
        commits,
    })
}

pub(crate) const GH_ENV: &str = "SENPAI_GH";
/// A service of launchd has a PATH without these.
const GH_FOLDERS: [&str; 8] = ["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin", "/home/linuxbrew/.linuxbrew/bin", "/run/current-system/sw/bin", "/nix/var/nix/profiles/default/bin", "/usr/bin", "/snap/bin"];
const GH_FOLDERS_OF_USER: [&str; 4] = [".nix-profile/bin", ".local/state/nix/profile/bin", ".local/bin", "bin"];
pub(crate) const API_LIMIT: Duration = Duration::from_secs(20);
const MOST_CALLS: usize = 4;
const WAIT_FOR_ROOM: Duration = Duration::from_secs(5);

fn setting(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from)
}

fn program() -> Option<PathBuf> {
    if let Some(path) = setting(GH_ENV) {
        return Some(path).filter(|path| os::is_program(path));
    }
    let of_user = setting("HOME").into_iter().flat_map(|home| GH_FOLDERS_OF_USER.map(|folder| home.join(folder)));
    let folders = GH_FOLDERS.iter().map(PathBuf::from).chain(of_user);
    os::programs("gh").chain(folders.map(|folder| folder.join("gh"))).find(|path| os::is_program(path))
}

fn has_login() -> bool {
    if setting("GH_TOKEN").or_else(|| setting("GITHUB_TOKEN")).is_some() {
        return true;
    }
    let folder = setting("GH_CONFIG_DIR")
        .or_else(|| Some(setting("XDG_CONFIG_HOME")?.join("gh")))
        .or_else(|| Some(setting("HOME")?.join(".config/gh")));
    folder.and_then(|folder| std::fs::read_to_string(folder.join("hosts.yml")).ok()).is_some_and(|hosts| has_user(&hosts))
}

fn has_user(hosts: &str) -> bool {
    let user = |hosts: Value| hosts.get("github.com")?.get("user")?.as_pystr().map(|user| !user.is_empty());
    yaml::parse(hosts).ok().and_then(user).unwrap_or(false)
}

pub(crate) fn is_ready() -> bool {
    program().is_some() && has_login()
}

#[derive(Debug, PartialEq)]
pub(crate) enum Failure {
    NoProgram,
    NoLogin,
    TooSlow,
    TooLong,
    TooManyCalls,
    Said { output: Vec<u8>, errors: String },
}

static CALLS: Mutex<usize> = Mutex::new(0);
static CALL_ENDED: Condvar = Condvar::new();

struct RoomForCall;

impl RoomForCall {
    fn wait() -> Option<Self> {
        let calls = CALLS.lock().unwrap_or_else(PoisonError::into_inner);
        let (mut calls, _) = CALL_ENDED.wait_timeout_while(calls, WAIT_FOR_ROOM, |calls| *calls >= MOST_CALLS).unwrap_or_else(PoisonError::into_inner);
        if *calls >= MOST_CALLS {
            return None;
        }
        *calls += 1;
        Some(Self)
    }
}

impl Drop for RoomForCall {
    fn drop(&mut self) {
        *CALLS.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
        CALL_ENDED.notify_one();
    }
}

pub(crate) fn api(args: &[&str], limit: Duration) -> std::result::Result<Vec<u8>, Failure> {
    let program = program().ok_or(Failure::NoProgram)?;
    if !has_login() {
        return Err(Failure::NoLogin);
    }
    let _room = RoomForCall::wait().ok_or(Failure::TooManyCalls)?;
    run_api(&program, args, limit)
}

fn run_api(program: &Path, args: &[&str], limit: Duration) -> std::result::Result<Vec<u8>, Failure> {
    let mut command = Command::new(program);
    command
        .args(["api", "--hostname", "github.com"])
        .args(args)
        .env_remove("GH_REPO")
        .env_remove("GH_HOST")
        .envs([("GH_DEBUG", "0"), ("DEBUG", "0"), ("GH_PROMPT_DISABLED", "1"), ("NO_COLOR", "1"), ("GH_NO_UPDATE_NOTIFIER", "1"), ("GH_TELEMETRY", "false")])
        .stderr(Stdio::piped())
        .process_group(0);
    match inbox::run_within(&mut command, "gh", limit, inbox::end_group) {
        Ok((true, output, _)) => Ok(output),
        Ok((false, output, errors)) => Err(Failure::Said { output, errors: String::from_utf8_lossy(&errors).trim().to_string() }),
        Err(HelperFailure::TooSlow) => Err(Failure::TooSlow),
        Err(HelperFailure::TooLong) => Err(Failure::TooLong),
        Err(HelperFailure::Broken(errors)) => Err(Failure::Said { output: Vec::new(), errors }),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    fn runs(pid: libc::pid_t) -> bool {
        // SAFETY: signal 0 only asks if the process exists.
        unsafe { libc::kill(pid, 0) == 0 }
    }

    fn run_until_the_child_ended(name: &str, script: &str, limit: Duration) -> std::result::Result<Vec<u8>, Failure> {
        let folder = std::env::temp_dir().join(format!("senpai-gh-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let gh = folder.join("gh");
        std::fs::write(&gh, format!("#!/bin/sh\nsleep 30 & echo $! > \"${{0%/*}}/child\"\n{script}\n")).unwrap();
        std::fs::set_permissions(&gh, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let started = Instant::now();
        let answer = run_api(&gh, &["graphql"], limit);
        assert!(started.elapsed() < Duration::from_secs(15));
        let child = std::fs::read_to_string(folder.join("child")).unwrap().trim().parse().unwrap();
        let ends = Instant::now() + Duration::from_secs(5);
        while runs(child) {
            assert!(Instant::now() < ends, "what gh started ends with it");
            std::thread::sleep(Duration::from_millis(20));
        }
        std::fs::remove_dir_all(&folder).unwrap();
        answer
    }

    #[test]
    fn a_gh_that_does_not_answer_ends_at_the_limit() {
        assert_eq!(run_until_the_child_ended("slow", "wait", Duration::from_millis(700)), Err(Failure::TooSlow));
    }

    #[test]
    fn a_gh_that_never_stops_writing_ends_at_the_limit_of_its_output() {
        assert_eq!(run_until_the_child_ended("output", "exec yes", API_LIMIT), Err(Failure::TooLong));
        assert_eq!(run_until_the_child_ended("errors", "exec yes >&2", API_LIMIT), Err(Failure::TooLong));
    }

    #[test]
    fn a_login_is_a_user_of_github_com() {
        let hosts = |user: &str| format!("github.com:\n    git_protocol: https\n    users:\n        ada:\n            oauth_token: x\n{user}");
        assert!(has_user(&hosts("    user: ada\n")));
        for text in [hosts("    user: \"\"\n"), hosts(""), "github.example.com:\n    user: ada\n".into(), String::new(), "{".into()] {
            assert!(!has_user(&text), "{text}");
        }
    }

    fn sample(head: &str) -> String {
        format!(
            r#"{{"number":12,"url":"https://github.com/o/r/pull/12","title":"Add x","body":"Why **x**",
            "baseRefName":"main","baseRefOid":"{}","headRefName":"feature","headRefOid":"{head}",
            "commits":[{{"oid":"{}","messageHeadline":"first","authors":[{{"login":"ana","name":"Ana"}}]}},
                       {{"oid":"{}","messageHeadline":"second","authors":[{{"login":"","name":"Bo"}}]}}]}}"#,
            "a".repeat(40),
            "c".repeat(40),
            "d".repeat(40)
        )
    }

    #[test]
    fn parses_gh_pr_view_output() {
        let pr = parse(sample(&"b".repeat(40)).as_bytes()).unwrap();
        assert_eq!(pr.number, 12);
        assert_eq!((pr.base_ref.display(), pr.head_oid.clone()), ("main".to_string(), "b".repeat(40)));
        assert_eq!(pr.commits.len(), 2);
        assert_eq!(pr.commits[0].author, PyStr::from("ana"));
        assert_eq!(pr.commits[1].author, PyStr::from("Bo"));
    }

    #[test]
    fn rejects_malformed_output() {
        assert!(parse(b"not json").is_err());
        assert!(parse(sample(&"b".repeat(40)).replace("https://github.com/o/r/pull/12", "javascript:alert(1)").as_bytes()).is_err());
        assert!(parse(sample("HEAD").as_bytes()).is_err(), "a ref name is not a commit id");
        assert!(parse(sample(&"b".repeat(40)).replace("\"number\":12", "\"number\":0").as_bytes()).is_err());
        assert!(parse(sample(&"b".repeat(40)).replace("\"title\":\"Add x\",", "").as_bytes()).is_err());
    }
}
