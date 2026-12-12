//! `commit` and `gate` meet in a pass file: staging a new file changes the
//! fingerprint an approval is bound to, so the hook compares the tree it is
//! about to commit with the tree `senpai commit` prepared from the approved
//! state.

use std::fs;
use std::io::ErrorKind;

use crate::commands::emit;
use crate::error::{os_error, Error, Result};
use crate::git::{self, Git};
use crate::json::{Object, Value};
use crate::ledger::{self, approval_state, Entry};
use crate::os;
use crate::pystr::PyStr;
use crate::request::{encode_path, normalize_repository, Repository};
use crate::snapshot::{absolute_path, collect_snapshot, hash_working_path, RepositorySnapshot};
use crate::{EXIT_NOT_APPROVED, EXIT_OK};

const PASS_NAME: &str = "senpai-commit-tree";
const PATHS_PER_CALL: usize = 500;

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

    fn paths(&self) -> Result<Vec<Vec<u8>>> {
        self.snapshot.files.iter().flat_map(|f| f.old_path.iter().chain([&f.path])).map(encode_path).collect()
    }

    fn check_staged(&self, git: &dyn Git) -> Result<()> {
        let reviewed = self.paths()?;
        let baseline = self.snapshot.baseline.as_str();
        let staged = git::run(git, &self.root, &["diff", "--cached", "--name-only", "--no-renames", "-z", baseline])?;
        let outside = staged.split(|&b| b == 0).find(|path| !path.is_empty() && !reviewed.iter().any(|r| r == path));
        match outside {
            None => Ok(()),
            Some(path) => Err(Error::Result(format!(
                "{} is staged in {} but is not part of the approval; unstage it first",
                PyStr::decode_surrogateescape(path).display(),
                self.snapshot.root.display()
            ))),
        }
    }

    fn stage(&self, git: &dyn Git) -> Result<String> {
        for paths in self.paths()?.chunks(PATHS_PER_CALL) {
            let mut args = git::args(&["update-index", "--add", "--remove", "--replace", "--"]);
            args.extend(paths.iter().map(|path| os::os_string(path.clone())));
            git.run(&self.root, &args, &[0])?;
        }
        for file in &self.snapshot.files {
            if hash_working_path(&absolute_path(&self.root, &file.path)?)? != file.content_hash {
                return Err(Error::Result(format!("{} changed while it was staged; review it again", file.path.display())));
            }
        }
        Ok(line(&git::run(git, &self.root, &["write-tree"])?))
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
    for (repository, path) in repositories.iter().zip(&ledgers) {
        let (approved, reason) = approval_state(newest_for(path, &repository.root)?.as_ref(), &snapshot.fingerprint);
        if !approved {
            return refuse(reason);
        }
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
