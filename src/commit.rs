//! `commit` and `gate` meet in a pass file: staging a new file changes the
//! fingerprint an approval is bound to, so the hook compares the tree it is
//! about to commit with the tree `senpai commit` prepared from the approved
//! state.

use std::fs;
use std::ffi::OsString;
use std::io::ErrorKind;

use crate::commands::emit;
use crate::config::{interruption, Check, Config};
use crate::error::{os_error, Error, Result};
use crate::git::{self, Git};
use crate::json::{Object, Value};
use crate::ledger::{self, approval_state, Entry};
use crate::os;
use crate::pystr::PyStr;
use crate::request::{encode_path, normalize_repository, Repository};
use crate::reviewer::{interrupted, SignalGuard};
use crate::snapshot::{
    absolute_path, collect_snapshot, committed_content_hash, hash_working_path, is_reviewed, raw_changes, FileSnapshot,
    RepositorySnapshot, Snapshot, StatusEntry,
};
use crate::{EXIT_NOT_APPROVED, EXIT_OK};

const PASS_NAME: &str = "senpai-commit-tree";
const PATHS_PER_CALL: usize = 500;
const CHECK_TIMEOUT_ENV: &str = "SENPAI_CHECK_TIMEOUT";
const CHECK_TIMEOUT_SECONDS: u64 = 600;

fn line(output: &[u8]) -> String {
    String::from_utf8_lossy(output).trim_end_matches(['\n', '\r']).to_string()
}

fn git_path(git: &dyn Git, root: &[u8], name: &str) -> Result<Vec<u8>> {
    let mut output = git::run(git, root, &["rev-parse", "--path-format=absolute", "--git-path", name])?;
    if output.ends_with(b"\n") {
        output.pop();
    }
    Ok(output)
}

fn read_optional(path: &[u8]) -> Result<Option<Vec<u8>>> {
    match fs::read(os::os_path(path)) {
        Ok(data) => Ok(Some(data)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Error::Other(os_error(&e, Some(path)))),
    }
}

fn write_or_remove(path: &[u8], data: Option<&[u8]>) -> Result<()> {
    let outcome = match data {
        Some(data) => fs::write(os::os_path(path), data),
        None => match fs::remove_file(os::os_path(path)) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            other => other,
        },
    };
    outcome.map_err(|e| Error::Other(os_error(&e, Some(path))))
}

/// Worktrees of one repository share a ledger, so the newest line can be about
/// another one.
fn newest_for(path: &[u8], root: &PyStr) -> Result<Option<Object>> {
    let names_root = |entry: &Object| {
        entry.get("repositories").and_then(Value::as_array).into_iter().flatten().any(|repository| {
            repository.get("root").and_then(Value::as_pystr).is_some_and(|named| named == root)
        })
    };
    Ok(ledger::read_entries(path)?.into_iter().rev().find(names_root))
}

fn refuse(reason: String) -> Result<i32> {
    emit(&Value::Object(Object::new().with("approved", false).with("state", Value::Null).with("reason", reason)))?;
    Ok(EXIT_NOT_APPROVED)
}

fn paths_of<'a>(files: impl Iterator<Item = &'a FileSnapshot>) -> Result<Vec<Vec<u8>>> {
    files.flat_map(|f| f.old_path.iter().chain([&f.path])).map(encode_path).collect()
}

fn check_timeout() -> Result<u64> {
    let Some(text) = std::env::var_os(CHECK_TIMEOUT_ENV) else { return Ok(CHECK_TIMEOUT_SECONDS) };
    text.to_str().and_then(|t| t.parse().ok()).filter(|&seconds| seconds > 0).ok_or_else(|| {
        Error::Usage(format!("{CHECK_TIMEOUT_ENV} must be a positive number of seconds"))
    })
}

/// Reads every config before the first check starts, so a refused config runs
/// nothing. False when no check is configured.
fn run_checks(snapshots: &[RepositorySnapshot], outcome: &str) -> Result<bool> {
    let config = Config::load()?;
    let mut runs: Vec<(Vec<u8>, Vec<OsString>, Vec<Check>)> = Vec::new();
    for snapshot in snapshots.iter().filter(|s| !s.files.is_empty()) {
        let root = encode_path(&snapshot.root)?;
        let checks = config.checks_for(os::os_path(&root))?;
        let paths = paths_of(snapshot.files.iter())?.into_iter().map(os::os_string).collect();
        runs.push((root, paths, checks));
    }
    let timeout = check_timeout()?;
    let _guard = SignalGuard::install(&[libc::SIGINT, libc::SIGTERM]);
    for (root, paths, checks) in &runs {
        for check in checks {
            check.run(os::os_path(root), paths, timeout, outcome)?;
            if interrupted() {
                return Err(interruption(outcome));
            }
        }
    }
    Ok(runs.iter().any(|(_, _, checks)| !checks.is_empty()))
}

pub fn check_before_review(git: &dyn Git, repositories: &[Repository], snapshot: &Snapshot) -> Result<()> {
    if repositories.iter().any(|r| r.base.is_some() || r.pr.is_some()) {
        return Ok(());
    }
    let ran = run_checks(
        &snapshot.repositories,
        "the review did not open; fix the cause, repeat `senpai preflight` until it passes, then review again",
    )?;
    if ran && collect_snapshot(git, repositories)?.fingerprint != snapshot.fingerprint {
        return Err(Error::Result("a commit check changed the files under review; run the review again".into()));
    }
    Ok(())
}

struct Prepared<'a> {
    root: Vec<u8>,
    snapshot: &'a RepositorySnapshot,
    index_path: Vec<u8>,
    index: Option<Vec<u8>>,
    pass_path: Vec<u8>,
}

impl<'a> Prepared<'a> {
    fn new(git: &dyn Git, snapshot: &'a RepositorySnapshot) -> Result<Self> {
        let root = encode_path(&snapshot.root)?;
        let index_path = git_path(git, &root, "index")?;
        Ok(Prepared {
            index: read_optional(&index_path)?,
            pass_path: git_path(git, &root, PASS_NAME)?,
            root,
            snapshot,
            index_path,
        })
    }

    fn unreviewed(&self, changes: &[StatusEntry]) -> Option<String> {
        let sides = || self.snapshot.files.iter().map(|f| (&f.path, f.old_path.as_ref()));
        changes.iter().find(|change| !is_reviewed(change, sides())).map(|change| change.path.display())
    }

    fn check_staged(&self, git: &dyn Git) -> Result<()> {
        match self.unreviewed(&raw_changes(git, &self.root, &["--cached", &self.snapshot.baseline])?) {
            None => Ok(()),
            Some(path) => Err(Error::Result(format!(
                "{path} is staged in {} but is not part of the approval; unstage it first",
                self.snapshot.root.display()
            ))),
        }
    }

    fn stage(&self, git: &dyn Git) -> Result<String> {
        // A file that is back at the old path of a rename is a change nobody
        // reviewed, unless it has its own entry, so only an absent one is staged.
        let mut gone = Vec::new();
        for old in self.working_files().filter_map(|f| f.old_path.as_ref()) {
            if fs::symlink_metadata(os::os_path(&absolute_path(&self.root, old)?)).is_err_and(|e| e.kind() == ErrorKind::NotFound) {
                gone.push(encode_path(old)?);
            }
        }
        let present = self.working_files().map(|f| encode_path(&f.path)).collect::<Result<Vec<_>>>()?;
        for (options, paths) in [(&["--force-remove"][..], gone), (&["--add", "--remove", "--replace"][..], present)] {
            for paths in paths.chunks(PATHS_PER_CALL) {
                let mut args = git::args(&["update-index"]);
                args.extend(git::args(options));
                args.push("--".into());
                args.extend(paths.iter().map(|path| os::os_string(path.clone())));
                git.run(&self.root, &args, &[0])?;
            }
        }
        for file in self.working_files() {
            if hash_working_path(&absolute_path(&self.root, &file.path)?)? != file.content_hash {
                return Err(Error::Result(format!("{} changed while it was staged; review it again", file.path.display())));
            }
        }
        let tree = line(&git::run(git, &self.root, &["write-tree"])?);
        self.check_tree(git, &tree)?;
        Ok(tree)
    }

    /// Compares the written tree, because the index can still change after this check.
    fn check_tree(&self, git: &dyn Git, tree: &str) -> Result<()> {
        let changes = raw_changes(git, &self.root, &[&self.snapshot.baseline, tree])?;
        if let Some(path) = self.unreviewed(&changes) {
            return Err(Error::Result(format!(
                "the commit would also change {path} in {}, which is not part of the approval; review it too",
                self.snapshot.root.display()
            )));
        }
        for file in self.snapshot.files.iter().filter(|f| f.staged) {
            if !changes.iter().any(|c| c.path == file.path && committed_content_hash(c) == file.content_hash) {
                return Err(Error::Result(format!("the staged part of {} changed; review it again", file.path.display())));
            }
        }
        Ok(())
    }

    fn working_files(&self) -> impl Iterator<Item = &FileSnapshot> {
        self.snapshot.files.iter().filter(|f| !f.staged)
    }

    fn commit(&self, git: &dyn Git, message: &PyStr) -> Result<(String, bool)> {
        let tree = self.stage(git)?;
        write_or_remove(&self.pass_path, Some(tree.as_bytes()))?;
        let mut args = git::args(&["commit", "--quiet", "-m"]);
        args.push(os::os_string(encode_path(message)?));
        let outcome = git.run(&self.root, &args, &[0]);
        write_or_remove(&self.pass_path, None)?;
        outcome?;
        let commit = line(&git::run(git, &self.root, &["rev-parse", "HEAD"])?);
        let committed = line(&git::run(git, &self.root, &["rev-parse", "HEAD^{tree}"])?);
        Ok((commit, committed == tree))
    }

    fn restore(&self) -> Result<()> {
        write_or_remove(&self.index_path, self.index.as_deref())
    }
}

pub fn command_commit(git: &dyn Git, root: &PyStr, messages: &[PyStr]) -> Result<i32> {
    ledger::check_worktree(git, root)?;
    let Some(approval) = newest_for(&ledger::ledger_path(git, &encode_path(root)?)?, root)? else {
        return refuse("no task review approval is recorded for this worktree".into());
    };
    let repositories: Vec<Repository> = approval
        .get("repositories")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(normalize_repository)
        .collect::<Result<_>>()?;
    let snapshot = collect_snapshot(git, &repositories)?;
    let ledgers = ledger::ledger_paths(git, &repositories)?;
    let missing_approval = || -> Result<Option<String>> {
        for (repository, path) in repositories.iter().zip(&ledgers) {
            let (approved, reason) = approval_state(newest_for(path, &repository.root)?.as_ref(), &snapshot.fingerprint);
            if !approved {
                return Ok(Some(reason));
            }
        }
        Ok(None)
    };
    if let Some(reason) = missing_approval()? {
        return refuse(reason);
    }
    if repositories.iter().any(|r| r.base.is_some() || r.pr.is_some()) {
        return Err(Error::Usage("the approval covers a commit range, not only uncommitted changes; commit it by hand".into()));
    }
    if messages.iter().any(PyStr::is_blank) || !(messages.len() == 1 || messages.len() == repositories.len()) {
        return Err(Error::Usage(format!(
            "commit needs one --message, or one for each of the {} approved repositories",
            repositories.len()
        )));
    }
    if run_checks(&snapshot.repositories, "nothing was committed; the approval still stands")? {
        if collect_snapshot(git, &repositories)?.fingerprint != snapshot.fingerprint {
            return refuse("a commit check changed the reviewed state; review it again".into());
        }
        if let Some(reason) = missing_approval()? {
            return refuse(format!("the approval ended while the checks ran: {reason}"));
        }
    }
    let prepared: Vec<(usize, Prepared)> = snapshot
        .repositories
        .iter()
        .enumerate()
        .filter(|(_, s)| !s.files.is_empty())
        .map(|(i, s)| Ok((i, Prepared::new(git, s)?)))
        .collect::<Result<_>>()?;
    for (_, repository) in &prepared {
        repository.check_staged(git)?;
    }
    let mut commits: Vec<(String, String)> = Vec::new();
    let mut failure = None;
    for (index, repository) in &prepared {
        let name = repository.snapshot.root.display();
        match repository.commit(git, messages.get(*index).unwrap_or(&messages[0])) {
            Ok((commit, exact)) => {
                commits.push((name.clone(), commit.clone()));
                if !exact {
                    failure = Some(format!("commit {commit} in {name} differs from the approved state: a Git hook changed it"));
                    break;
                }
            }
            Err(error) => {
                repository.restore()?;
                failure = Some(error.message());
                break;
            }
        }
    }
    if failure.is_none() || !commits.is_empty() {
        let field = |key: &str| approval.get(key).cloned().unwrap_or(Value::Null);
        let entry = Entry::new("consumed", field("decision"), field("fingerprint"), field("criterion"), &repositories);
        ledger::append_ledger(&ledgers, &entry)?;
    }
    if let Some(failure) = failure {
        let done: Vec<String> = commits.iter().map(|(name, commit)| format!("{commit} in {name}")).collect();
        return Err(Error::Result(if done.is_empty() {
            failure
        } else {
            format!("{failure}\nalready committed: {}; the approval is spent", done.join(", "))
        }));
    }
    let commits = commits
        .iter()
        .map(|(name, commit)| Value::Object(Object::new().with("root", name.as_str()).with("commit", commit.as_str())))
        .collect();
    emit(&Value::Object(Object::new().with("state", "consumed").with("commits", Value::Array(commits))))?;
    Ok(EXIT_OK)
}

pub fn command_gate(git: &dyn Git) -> Result<i32> {
    let root = b".";
    for replay in ["CHERRY_PICK_HEAD", "REVERT_HEAD"] {
        if read_optional(&git_path(git, root, replay)?)?.is_some() {
            return Ok(EXIT_OK);
        }
    }
    let tree = line(&git::run(git, root, &["write-tree"])?);
    let pass = read_optional(&git_path(git, root, PASS_NAME)?)?;
    let merging = read_optional(&git_path(git, root, "MERGE_HEAD")?)?.is_some();
    let head = git.run(root, &git::args(&["rev-parse", "--verify", "--quiet", "HEAD^{tree}"]), &[0, 1, 128])?;
    if pass.as_deref() == Some(tree.as_bytes()) || (!merging && line(&head) == tree) {
        return Ok(EXIT_OK);
    }
    crate::diag::write(
        "senpai: no approval covers this commit. Get one with `senpai review`, then commit with \
         `senpai commit --message TEXT`. If you staged new files after the approval, unstage them first with `git restore --staged FILE`.\n",
    );
    Ok(EXIT_NOT_APPROVED)
}
