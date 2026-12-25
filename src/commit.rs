use std::ffi::OsString;
use std::path::Path;

use crate::commands::emit;
use crate::config::{interruption, Check, Config};
use crate::commit_hook::{self, HookFolder, Plan};
use crate::error::{Error, Result};
use crate::git::{self, Git};
use crate::json::{Object, Value};
use crate::ledger::{self, approval_state, newest_for, Used};
use crate::os;
use crate::pystr::PyStr;
use crate::request::{encode_path, normalize_repository, Repository};
use crate::reviewer::{interrupted, SignalGuard};
use crate::snapshot::{collect_snapshot, absolute_path, commit_parents, is_reviewed, raw_changes, FileSnapshot, RepositorySnapshot, Snapshot};
use crate::tree::{self, line, IndexCopy, Reviewed};
use crate::{EXIT_NOT_APPROVED, EXIT_OK};

const CHECK_TIMEOUT_ENV: &str = "SENPAI_CHECK_TIMEOUT";
const CHECK_TIMEOUT_SECONDS: u64 = 600;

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
    index: IndexCopy,
}

struct Done<'a> {
    repository: &'a Prepared<'a>,
    id: String,
}

enum Ended {
    Committed { id: String, problem: Option<String> },
    NothingToCommit,
    Refused { approval_is_gone: bool, reason: String },
}

impl<'a> Prepared<'a> {
    fn new(git: &dyn Git, snapshot: &'a RepositorySnapshot) -> Result<Self> {
        let root = encode_path(&snapshot.root)?;
        let index_path = git::path(git, &root, "index")?;
        Ok(Prepared { index: IndexCopy::read(&index_path)?, root, snapshot, index_path })
    }

    fn check_staged(&self, git: &dyn Git) -> Result<()> {
        let sides = || self.snapshot.files.iter().map(|f| (&f.path, f.old_path.as_ref()));
        let staged = raw_changes(git, &self.root, &["--cached", &self.snapshot.baseline])?;
        match staged.iter().find(|change| !is_reviewed(change, sides())) {
            None => Ok(()),
            Some(change) => Err(Error::Result(format!(
                "{} is staged in {} but is not part of the approval; unstage it first",
                change.path.display(),
                self.snapshot.root.display()
            ))),
        }
    }

    fn planned(&self) -> Result<(String, Vec<String>)> {
        let plan = self.snapshot.plan.as_ref().ok_or_else(|| Error::Result("the approval names no commit; review again".into()))?;
        let tree = plan.tree.clone().map_err(|reason| Error::Result(format!("unable to commit {}: {reason}", self.snapshot.root.display())))?;
        Ok((tree, plan.parents.clone()))
    }

    fn commit(&self, git: &dyn Git, message: &PyStr, plan: Plan, done: &[Done]) -> Result<Ended> {
        let outcome = self.stage_and_commit(git, message, plan, done);
        if !matches!(outcome, Ok(Ended::Committed { .. })) {
            if let Err(error) = self.index.restore(&self.index_path) {
                let name = self.snapshot.root.display();
                crate::diag::write(&format!("senpai: the reviewed files are still staged in {name} ({}); run `git restore --staged .` there to undo that\n", error.message()));
            }
        }
        outcome
    }

    fn path_of(&self, submodule: &Prepared) -> Option<&PyStr> {
        let is_there = |file: &&FileSnapshot| absolute_path(&self.root, &file.path).is_ok_and(|path| path == submodule.root);
        self.snapshot.files.iter().filter(|file| !file.staged && !file.is_deleted).find(is_there).map(|file| &file.path)
    }

    fn stage_and_commit(&self, git: &dyn Git, message: &PyStr, mut plan: Plan, done: &[Done]) -> Result<Ended> {
        let name = self.snapshot.root.display();
        let files = self.snapshot.files.iter().filter(|f| !f.staged).map(|f| Reviewed { path: &f.path, old_path: f.old_path.as_ref(), is_deleted: f.is_deleted });
        tree::stage(git, &self.root, files)?;
        // The person approved the content of the submodule, and its commit has an id only now.
        // So compare with the commit of the review, then take the new one.
        let submodules: Vec<(&PyStr, &Done)> = done.iter().filter_map(|done| Some((self.path_of(done.repository)?, done))).collect();
        for (path, done) in &submodules {
            tree::point_submodule(git, &self.root, path, &done.repository.snapshot.baseline)?;
        }
        // The last check would find this too, but only after the hooks of the person ran.
        if tree::write(git, &self.root)? != plan.tree {
            return Err(Error::Result(format!("the reviewed files in {name} changed while they were staged; nothing was committed. Review them again")));
        }
        if !submodules.is_empty() {
            let commits: Vec<(&PyStr, &str)> = submodules.iter().map(|(path, done)| (*path, done.id.as_str())).collect();
            plan.tree = tree::with_submodules(&self.root, &plan.tree, &commits)?;
            for (path, commit) in commits {
                tree::point_submodule(git, &self.root, path, commit)?;
            }
        }
        if !self.snapshot.is_merge() && raw_changes(git, &self.root, &[&self.snapshot.baseline, &plan.tree])?.is_empty() {
            return Ok(Ended::NothingToCommit);
        }
        let hooks = HookFolder::create(git, &self.root, &plan)?;
        let mut args = git::args(&["commit", "--quiet", "-m"]);
        args.push(os::os_string(encode_path(message)?));
        let outcome = hooks.git.run(&self.root, &args, &[0]);
        let Some(id) = plan.committed()? else {
            return match outcome {
                Ok(_) => self.committed_unchecked(git, &plan),
                Err(error) => match hooks.refused() {
                    Some(refused) => Ok(Ended::Refused { approval_is_gone: refused.approval_is_gone, reason: refused.reason }),
                    None => Err(error),
                },
            };
        };
        let is_there = is_on_branch(git, &self.root, &id)?;
        let problem = match outcome {
            Ok(_) if is_there => None,
            Ok(_) => Some(format!("the last commit in {name} differs from the approved state: a Git hook replaced commit {id} after it was made")),
            Err(error) if is_there => Some(format!("commit {id} in {name} is made and is as approved, but Git reported a problem after it: {}", error.message())),
            Err(error) => {
                let reason = format!("nothing was committed, but the approval is used up, because Git stopped in the last step. Your files are as they were; review them again. Git said: {}", error.message());
                return Ok(Ended::Refused { approval_is_gone: false, reason });
            }
        };
        Ok(Ended::Committed { id, problem })
    }

    fn committed_unchecked(&self, git: &dyn Git, plan: &Plan) -> Result<Ended> {
        let id = line(&git::run(git, &self.root, &["rev-parse", "HEAD"])?);
        ledger::append_ledger(&plan.ledgers, &plan.consumed(&id))?;
        let problem = Some(format!("Git did not run the last check of senpai for commit {id} in {}, so compare that commit with your review", self.snapshot.root.display()));
        Ok(Ended::Committed { id, problem })
    }
}

fn is_on_branch(git: &dyn Git, root: &[u8], commit: &str) -> Result<bool> {
    Ok(line(&git.run(root, &git::args(&["merge-base", commit, "HEAD"]), &[0, 1, 128])?) == commit)
}

fn explain_used(git: &dyn Git, root: &PyStr, used: &Used) -> Result<Option<String>> {
    if used.root != *root {
        return Ok(None);
    }
    Ok(Some(if is_on_branch(git, &encode_path(root)?, &used.commit)? {
        format!("commit {}, which is on this branch, already used the approval; other changes need a new review", used.commit)
    } else {
        format!(
            "the approval was used for commit {}, which is not on this branch: the command was stopped before Git finished, or the commit was undone. \
             Your files are still there; run `senpai review` again, then `senpai commit`",
            used.commit
        )
    }))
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
            let entry = newest_for(path, &repository.root)?;
            let (approved, reason) = approval_state(entry.as_ref(), &snapshot.fingerprint);
            if !approved {
                let used = ledger::used_by(entry.as_ref()).map(|used| explain_used(git, &repository.root, &used)).transpose()?;
                return Ok(Some(used.flatten().unwrap_or(reason)));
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
        .filter(|(_, s)| !s.files.is_empty() || s.is_merge())
        .map(|(i, s)| Ok((i, Prepared::new(git, s)?)))
        .collect::<Result<_>>()?;
    for (turn, (_, repository)) in prepared.iter().enumerate() {
        if let Some(path) = prepared[turn + 1..].iter().find_map(|(_, later)| repository.path_of(later)) {
            let (name, path) = (repository.snapshot.root.display(), path.display());
            return Err(Error::Result(format!("a new commit of the submodule {path} would be missing in {name}; nothing was committed. Review again and name {path} before {name}")));
        }
        repository.check_staged(git)?;
        repository.planned()?;
    }
    let run = os::uuid4_hex();
    let field = |key: &str| approval.get(key).cloned().unwrap_or(Value::Null);
    let mut commits: Vec<Done> = Vec::new();
    let mut failure = None;
    for (index, repository) in &prepared {
        let (tree, parents) = repository.planned()?;
        let plan = Plan {
            run: run.clone(),
            root: repository.snapshot.root.clone(),
            tree,
            parents,
            fingerprint: snapshot.fingerprint.clone(),
            decision: field("decision"),
            criterion: field("criterion"),
            repositories: repositories.clone(),
            ledgers: ledgers.clone(),
            hooks: git::path(git, &repository.root, "hooks")?,
            callers_settings: git::settings_count(),
        };
        match repository.commit(git, messages.get(*index).unwrap_or(&messages[0]), plan, &commits) {
            Ok(Ended::Committed { id, problem }) => {
                commits.push(Done { repository, id });
                failure = problem;
            }
            Ok(Ended::NothingToCommit) => {}
            Ok(Ended::Refused { approval_is_gone: true, reason }) if commits.is_empty() => return refuse(reason),
            Ok(Ended::Refused { reason, .. }) => failure = Some(reason),
            Err(error) => failure = Some(error.message()),
        }
        if failure.is_some() {
            break;
        }
    }
    if let Some(failure) = failure {
        let done: Vec<String> = commits.iter().map(|done| format!("{} in {}", done.id, done.repository.snapshot.root.display())).collect();
        return Err(Error::Result(if done.is_empty() {
            failure
        } else {
            format!("{failure}\nalready committed: {}; the approval is spent", done.join(", "))
        }));
    }
    if commits.is_empty() {
        let mut locked = ledger::Locked::open(&ledgers)?;
        if let Some(reason) = missing_approval()? {
            return refuse(reason);
        }
        locked.append(&ledger::Entry::new("consumed", field("decision"), Value::from(snapshot.fingerprint.as_str()), field("criterion"), &repositories))?;
    }
    let commits = commits
        .iter()
        .map(|done| Value::Object(Object::new().with("root", done.repository.snapshot.root.display()).with("commit", done.id.as_str())))
        .collect();
    emit(&Value::Object(Object::new().with("state", "consumed").with("commits", Value::Array(commits))))?;
    Ok(EXIT_OK)
}

pub fn command_gate(git: &dyn Git) -> Result<i32> {
    let root = b".";
    for replay in ["CHERRY_PICK_HEAD", "REVERT_HEAD"] {
        if Path::new(&os::os_string(git::path(git, root, replay)?)).exists() {
            return Ok(EXIT_OK);
        }
    }
    let tree = line(&git::run(git, root, &["write-tree"])?);
    let head = |what: &str| -> Result<String> {
        Ok(line(&git.run(root, &git::args(&["rev-parse", "--verify", "--quiet", what]), &[0, 1, 128])?))
    };
    let last = Some(head("HEAD")?).filter(|id| !id.is_empty());
    let parents = commit_parents(git, root, last.clone())?;
    let is_merging = !parents.iter().eq(&last);
    if !is_merging && head("HEAD^{tree}")? == tree {
        return Ok(EXIT_OK);
    }
    if let Some(is_allowed) = commit_hook::gate(&tree, &parents)? {
        return Ok(if is_allowed { EXIT_OK } else { EXIT_NOT_APPROVED });
    }
    crate::diag::write(
        "senpai: no approval covers this commit. Get one with `senpai review`, then commit with \
         `senpai commit --message TEXT`. If you staged new files after the approval, unstage them first with `git restore --staged FILE`.\n",
    );
    Ok(EXIT_NOT_APPROVED)
}
