//! The last check of `senpai commit`, made inside Git's own commit. Git calls
//! the `reference-transaction` hook when the commit exists and the branch is
//! locked at the commit it had, and moves the branch only when the hook agrees.
//! The hook compares that commit with the approval and writes `consumed` in the
//! same moment. It needs nothing from the process that started Git, which can
//! be dead by then.
//!
//! For this one command Git takes its hooks from a folder of links to senpai
//! itself, and senpai starts the hook of the person that a link stands for. A
//! new script would do too, but macOS takes a quarter of a second to check one.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::symlink;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::error::{os_error, Error, Result};
use crate::git::{self, Git, GitWith, SystemGit};
use crate::json::{self, Object, Value};
use crate::ledger::{self, Entry, Locked, Used};
use crate::os;
use crate::pystr::PyStr;
use crate::request::{encode_path, normalize_repository, Repository};
use crate::rule::{decide, Commit, Commits, Question, Refusal, Word};
use crate::tree::PrivateFolder;
use crate::{EXIT_NOT_APPROVED, EXIT_OK};

const FOLDER_ENV: &str = "SENPAI_COMMIT_PLAN";
const FOLDER_PREFIX: &str = "senpai-commit-";
const PLAN: &str = "plan.json";
const REFUSED: &str = "refused.json";
const HOOK: &str = "reference-transaction";

fn failed(path: &Path) -> impl Fn(std::io::Error) -> Error + '_ {
    move |e| Error::Other(os_error(&e, Some(&os::path_bytes(path))))
}

pub struct Plan {
    pub run: String,
    pub root: PyStr,
    pub tree: String,
    pub parents: Vec<String>,
    pub fingerprint: String,
    pub decision: Value,
    pub criterion: Value,
    pub repositories: Vec<Repository>,
    pub ledgers: Vec<Vec<u8>>,
    pub hooks: Vec<u8>,
    pub callers_settings: usize,
}

pub struct Refused {
    pub approval_is_gone: bool,
    pub reason: String,
}

impl Plan {
    fn to_value(&self) -> Value {
        Value::Object(
            Object::new()
                .with("run", self.run.as_str())
                .with("root", &self.root)
                .with("tree", self.tree.as_str())
                .with("parents", Value::Array(self.parents.iter().map(|id| Value::from(id.as_str())).collect()))
                .with("fingerprint", self.fingerprint.as_str())
                .with("decision", self.decision.clone())
                .with("criterion", self.criterion.clone())
                .with("repositories", Value::Array(self.repositories.iter().map(Repository::payload).collect()))
                .with("settings", self.callers_settings as i64)
                .with("hooks", PyStr::decode_surrogateescape(&self.hooks))
                .with("ledgers", Value::Array(self.ledgers.iter().map(|path| Value::Str(PyStr::decode_surrogateescape(path))).collect())),
        )
    }

    fn read(folder: &Path) -> Result<Plan> {
        let path = folder.join(PLAN);
        let text = fs::read_to_string(&path).map_err(failed(&path))?;
        let value = json::loads_str(&text).unwrap_or(Value::Null);
        let broken = || Error::Other(format!("{} is damaged", path.display()));
        let string = |key: &str| value.get(key).and_then(Value::as_pystr).cloned().ok_or_else(broken);
        let list = |key: &str| value.get(key).and_then(Value::as_array).ok_or_else(broken);
        let strings = |key: &str| list(key)?.iter().map(|item| item.as_pystr().cloned().ok_or_else(broken)).collect::<Result<Vec<_>>>();
        let field = |key: &str| value.get(key).cloned().unwrap_or(Value::Null);
        Ok(Plan {
            run: string("run")?.display(),
            root: string("root")?,
            tree: string("tree")?.display(),
            parents: strings("parents")?.iter().map(PyStr::display).collect(),
            fingerprint: string("fingerprint")?.display(),
            decision: field("decision"),
            criterion: field("criterion"),
            repositories: list("repositories")?.iter().map(normalize_repository).collect::<Result<_>>()?,
            hooks: encode_path(&string("hooks")?)?,
            callers_settings: field("settings").as_int().and_then(|count| count.try_into().ok()).ok_or_else(broken)?,
            ledgers: strings("ledgers")?.iter().map(encode_path).collect::<Result<_>>()?,
        })
    }

    pub fn committed(&self) -> Result<Option<String>> {
        ledger::commit_of_run(&self.own_ledger()?, &self.root, &self.run)
    }

    fn own_ledger(&self) -> Result<Vec<u8>> {
        let own = self.repositories.iter().zip(&self.ledgers).find(|(repository, _)| repository.root == self.root);
        own.map(|(_, path)| path.clone()).ok_or_else(|| Error::Other("the plan of the commit names no ledger".into()))
    }

    pub fn consumed(&self, commit: &str) -> Entry {
        let fingerprint = Value::from(self.fingerprint.as_str());
        let mut entry = Entry::new("consumed", self.decision.clone(), fingerprint, self.criterion.clone(), &self.repositories);
        entry.used = Some(Used { run: self.run.clone(), root: self.root.clone(), commit: commit.into() });
        entry
    }

    /// Asks the rule for each approved repository, because one approval covers all of them.
    fn refusal(&self, tree: &String, parents: &[String]) -> Result<Option<Refused>> {
        let is_done = self.committed()?.is_some();
        for (repository, path) in self.repositories.iter().zip(&self.ledgers) {
            let entry = ledger::newest_for(path, &repository.root)?;
            let word = if is_done { Word::Ended } else { ledger::word_of(entry.as_ref(), Some(&self.run)) };
            let question = Question {
                word,
                shown: None,
                approved: &ledger::approved_fingerprint(entry.as_ref()),
                now: &self.fingerprint,
                commit: Some(Commits { planned: Commit { tree: &self.tree, parents: &self.parents }, real: Commit { tree, parents } }),
            };
            if let Err(refusal) = decide(&question) {
                let approval_is_gone = matches!(refusal, Refusal::Word(_) | Refusal::ChangedSince);
                let what = ledger::explain(refusal, entry.as_ref());
                let reason = if approval_is_gone {
                    format!("the approval ended while the commit ran: {what}. Nothing was committed")
                } else {
                    format!("nothing was committed in {}: {what}. Run `git status`, then review again", self.root.display())
                };
                return Ok(Some(Refused { approval_is_gone, reason }));
            }
        }
        Ok(None)
    }
}

/// Where Git finds its hooks for one commit. A kill leaves it behind, and then
/// its plan allows no more than the ledger does.
pub struct HookFolder {
    folder: PrivateFolder,
    pub git: GitWith,
}

impl HookFolder {
    pub fn create(git: &dyn Git, root: &[u8], plan: &Plan) -> Result<HookFolder> {
        let folder = PrivateFolder::create(FOLDER_PREFIX)?;
        let path = &folder.0;
        let mut settings = vec![("core.hooksPath".to_string(), path.clone().into_os_string())];
        settings.extend(config_hooks(git, root, plan.callers_settings)?);
        let mut variables = git::settings(&settings);
        variables.push((FOLDER_ENV.into(), path.clone().into_os_string()));
        let git = GitWith(variables);
        let file = path.join(PLAN);
        fs::write(&file, json::dumps(&plan.to_value(), json::DEFAULT)).map_err(failed(&file))?;
        let senpai = std::env::current_exe().map_err(|e| Error::Other(format!("unable to locate senpai: {e}")))?;
        let names = files_in(os::os_path(&plan.hooks))?.into_iter().filter(|file| os::is_program(&file.path())).map(|file| file.file_name()).filter(|name| name != HOOK);
        for name in names.chain([HOOK.into()]) {
            let link = path.join(name);
            symlink(&senpai, &link).map_err(failed(&link))?;
        }
        // In both cases Git would commit without the last check.
        if !os::is_program(&path.join(HOOK)) {
            return Err(Error::Other(format!("{} is no program any more, so nothing was committed; run the command again", senpai.display())));
        }
        if git::path(&git, root, "hooks")? != os::path_bytes(path) {
            return Err(Error::Git(
                "Git does not take its hooks from senpai for this commit, so nothing was committed; it needs Git 2.31, and no `git -c core.hooksPath` around senpai".into(),
            ));
        }
        Ok(HookFolder { folder, git })
    }

    pub fn refused(&self) -> Option<Refused> {
        let value = json::loads_str(&fs::read_to_string(self.folder.0.join(REFUSED)).ok()?).ok()?;
        let reason = value.get("reason")?.as_pystr()?.display();
        Some(Refused { approval_is_gone: matches!(value.get("over"), Some(Value::Bool(true))), reason })
    }
}

/// Every file in the folder of hooks. A folder that cannot be listed could hide one that must run.
fn files_in(folder: &Path) -> Result<Vec<fs::DirEntry>> {
    match fs::read_dir(folder).and_then(|files| files.collect()) {
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => Ok(Vec::new()),
        files => files.map_err(failed(folder)),
    }
}

/// A hook from a Git config gets the environment of `git commit`, and Git in
/// it would take its hooks from senpai. So each command drops that first.
fn config_hooks(git: &dyn Git, root: &[u8], settings: usize) -> Result<Vec<(String, OsString)>> {
    let found = git.run(root, &git::args(&["config", "-z", "--get-regexp", r"^hook\..*\.command$"]), &[0, 1])?;
    let entries = found.split(|&byte| byte == 0).filter_map(|entry| {
        let end = entry.iter().position(|&byte| byte == b'\n')?;
        Some((String::from_utf8_lossy(&entry[..end]).into_owned(), &entry[end + 1..]))
    });
    // An empty command is an error that Git itself reports.
    let without_settings = |command: &[u8]| if command.trim_ascii().is_empty() { command.to_vec() } else { git::shell_without_new_settings(command, settings) };
    Ok(entries.map(|(key, command)| (key, os::os_string(without_settings(command)))).collect())
}

fn theirs(hook: &Path, arguments: &[OsString], settings: usize) -> Command {
    let mut command = Command::new(hook);
    git::drop_new_settings(&mut command, settings);
    command.args(arguments);
    command
}

/// Git too gives a hook without a first line to the shell.
fn in_shell(hook: &Path, arguments: &[OsString], settings: usize) -> Command {
    let arguments: Vec<OsString> = [hook.into()].into_iter().chain(arguments.iter().cloned()).collect();
    theirs(Path::new("/bin/sh"), &arguments, settings)
}

fn is_no_format(error: &std::io::Error) -> bool {
    error.raw_os_error() == Some(libc::ENOEXEC)
}

fn become_theirs(hook: &Path, arguments: &[OsString], settings: usize) -> i32 {
    let mut error = theirs(hook, arguments, settings).exec();
    if is_no_format(&error) {
        error = in_shell(hook, arguments, settings).exec();
    }
    crate::diag::write(&format!("senpai: unable to start the Git hook {}: {error}\n", hook.display()));
    EXIT_NOT_APPROVED
}

fn run_theirs(hook: &Path, arguments: &[OsString], settings: usize, input: &[u8]) -> std::io::Result<i32> {
    let start = |mut command: Command| command.stdin(Stdio::piped()).spawn();
    let mut child = start(theirs(hook, arguments, settings)).or_else(|e| if is_no_format(&e) { start(in_shell(hook, arguments, settings)) } else { Err(e) })?;
    // A hook does not have to read what Git sends.
    let _ = child.stdin.take().expect("piped stdin").write_all(input);
    let status = child.wait()?;
    Ok(status.code().unwrap_or_else(|| 128 + status.signal().unwrap_or(0)))
}

pub fn gate(tree: &String, parents: &[String]) -> Result<Option<bool>> {
    let Some(folder) = std::env::var_os(FOLDER_ENV).map(PathBuf::from).filter(|folder| folder.join(PLAN).exists()) else {
        return Ok(None);
    };
    let refused = Plan::read(&folder)?.refusal(tree, parents)?;
    if let Some(refused) = &refused {
        note(&folder, refused);
    }
    Ok(Some(refused.is_none()))
}

fn note(folder: &Path, refused: &Refused) {
    let value = Value::Object(Object::new().with("over", refused.approval_is_gone).with("reason", refused.reason.as_str()));
    let _ = fs::write(folder.join(REFUSED), json::dumps(&value, json::DEFAULT));
    crate::diag::write(&format!("senpai: {}\n", refused.reason));
}

/// Where a transaction of Git puts HEAD or a branch on another commit. `head` is
/// the ref that HEAD points to, which can be outside the branches.
fn moves<'a>(changes: &'a str, head: &str, now: impl Fn(&str) -> bool) -> Vec<&'a str> {
    let is_none = |id: &str| id.bytes().all(|byte| byte == b'0');
    let mut commits: Vec<&str> = changes
        .lines()
        .filter_map(|change| {
            let [old, new, name] = change.splitn(3, ' ').collect::<Vec<_>>()[..] else { return None };
            let is_ours = name == "HEAD" || name == head || name.starts_with("refs/heads/");
            // To pack a ref, Git writes the value that it has, without the old one.
            let is_kept = old == new || (is_none(old) && now(&format!("{new} {name}")));
            (is_ours && !new.starts_with("ref:") && !is_none(new) && !is_kept).then_some(new)
        })
        .collect();
    commits.dedup();
    commits
}

fn moved_commits(changes: &str) -> Result<Vec<String>> {
    let head = SystemGit.run(b".", &git::args(&["symbolic-ref", "--quiet", "HEAD"]), &[0, 1])?;
    let refs = git::run(&SystemGit, b".", &["for-each-ref", "--format=%(objectname) %(refname)"])?;
    let refs = String::from_utf8_lossy(&refs);
    let refs: HashSet<&str> = refs.lines().collect();
    let moved = moves(changes, String::from_utf8_lossy(&head).trim_end(), |value| refs.contains(value));
    Ok(moved.into_iter().map(str::to_string).collect())
}

fn read_commit(git: &dyn Git, id: &str) -> Result<(String, Vec<String>)> {
    let text = git::run(git, b".", &["cat-file", "commit", id])?;
    let text = String::from_utf8_lossy(&text);
    let head = || text.lines().take_while(|line| !line.is_empty());
    let tree = head().find_map(|line| line.strip_prefix("tree ")).unwrap_or_default();
    Ok((tree.into(), head().filter_map(|line| line.strip_prefix("parent ")).map(str::to_string).collect()))
}

fn check(folder: &Path, changes: &str) -> Result<Option<Refused>> {
    let commits = moved_commits(changes)?;
    let Some(commit) = commits.first() else { return Ok(None) };
    let plan = Plan::read(folder)?;
    let mut locked = Locked::open(&plan.ledgers)?;
    let (tree, parents) = read_commit(&SystemGit, commit)?;
    if commits.len() > 1 {
        return Err(Error::Git("Git tried to put more than one commit on a branch; nothing was committed".into()));
    }
    let refused = plan.refusal(&tree, &parents)?;
    if refused.is_none() {
        locked.append(&plan.consumed(commit))?;
    }
    Ok(refused)
}

pub fn called_as_hook() -> Option<i32> {
    let mut arguments = std::env::args_os();
    let link = PathBuf::from(arguments.next()?);
    let (folder, name) = (link.parent()?, link.file_name()?);
    if !folder.file_name()?.to_string_lossy().starts_with(FOLDER_PREFIX) {
        return None;
    }
    let arguments: Vec<OsString> = arguments.collect();
    Some(run_hook(folder, name, &arguments).unwrap_or_else(|error| {
        note(folder, &Refused { approval_is_gone: false, reason: format!("nothing was committed: {}", error.message()) });
        EXIT_NOT_APPROVED
    }))
}

fn run_hook(folder: &Path, name: &OsStr, arguments: &[OsString]) -> Result<i32> {
    let plan = Plan::read(folder)?;
    let hook = os::os_path(&plan.hooks).join(name);
    let has_theirs = os::is_program(&hook);
    if name != HOOK || (has_theirs && !is_last_phase(arguments)) {
        return Ok(become_theirs(&hook, arguments, plan.callers_settings));
    }
    let mut changes = Vec::new();
    std::io::stdin().read_to_end(&mut changes).map_err(|e| Error::Other(os_error(&e, None)))?;
    if !is_last_phase(arguments) {
        return Ok(EXIT_OK);
    }
    if has_theirs {
        let code = run_theirs(&hook, arguments, plan.callers_settings, &changes).map_err(failed(&hook))?;
        if code != 0 {
            return Ok(code);
        }
    }
    let refused = check(folder, &String::from_utf8_lossy(&changes))?;
    if let Some(refused) = &refused {
        note(folder, refused);
    }
    Ok(if refused.is_some() { EXIT_NOT_APPROVED } else { EXIT_OK })
}

fn is_last_phase(arguments: &[OsString]) -> bool {
    arguments.first().is_some_and(|phase| phase == "prepared")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_ref_that_keeps_its_commit_moves_nothing() {
        let (none, a, b) = ("0".repeat(40), "a".repeat(40), "b".repeat(40));
        let kept = [format!("{a} refs/heads/main"), format!("{a} refs/heads/cups")];
        let moved = |changes: &[String]| moves(&changes.join("\n"), "refs/desk/shop", |value| kept.iter().any(|kept| kept == value)).len();
        for name in ["HEAD", "refs/heads/main", "refs/desk/shop"] {
            assert_eq!(moved(&[format!("{a} {b} {name}")]), 1);
            assert_eq!(moved(&[format!("{none} {b} {name}")]), 1);
            assert_eq!(moved(&[format!("{a} {none} {name}")]), 0);
        }
        let pack = [format!("{none} {a} refs/heads/cups"), format!("{none} {a} refs/heads/main")];
        assert_eq!(moved(&pack), 0);
        assert_eq!(moved(&[pack[0].clone(), format!("{none} {b} refs/heads/main")]), 1);
        assert_eq!(moved(&[format!("{none} {b} refs/tags/v1"), format!("{none} {none} AUTO_MERGE")]), 0);
    }
}
