use std::path::{Path, PathBuf};
use std::process::Command;

use crate::support::*;

const APPROVE: &str = r#"{"version":"1","review_id":"__REVIEW_ID__","decision":"approve","annotations":[]}"#;
const REJECT: &str = r#"{"version":"1","review_id":"__REVIEW_ID__","decision":"request-changes","annotations":[{"text":"needs work","target":{"scope":"review"}}]}"#;

pub const TESTS: &[(&str, fn())] = &[
    ("commits_exactly_the_approved_state_once", commits_exactly_the_approved_state_once),
    ("refuses_without_a_matching_approval", refuses_without_a_matching_approval),
    ("takes_the_scope_from_the_approval", takes_the_scope_from_the_approval),
    ("refuses_staged_files_outside_the_approval", refuses_staged_files_outside_the_approval),
    ("commits_every_approved_repository", commits_every_approved_repository),
    ("commits_deletions_renames_and_links", commits_deletions_renames_and_links),
    ("a_failed_commit_keeps_the_index_and_the_approval", a_failed_commit_keeps_the_index_and_the_approval),
    ("a_second_repository_that_fails_spends_the_approval", a_second_repository_that_fails_spends_the_approval),
    ("reports_a_hook_that_changes_the_commit", reports_a_hook_that_changes_the_commit),
    ("refuses_range_approvals_and_bad_messages", refuses_range_approvals_and_bad_messages),
    ("a_review_in_another_worktree_does_not_hide_the_approval", a_review_in_another_worktree_does_not_hide_the_approval),
    ("gate_allows_only_senpai_commit", gate_allows_only_senpai_commit),
    ("gate_allows_replays_and_message_changes", gate_allows_replays_and_message_changes),
];

struct Case {
    tmp: TempDir,
    root: PathBuf,
}

fn s(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

impl Case {
    fn new() -> Self {
        let tmp = TempDir::new();
        crate::fakes::install(tmp.path(), "fake-rdg", "reviewer", &[]);
        let root = make_repo(tmp.path(), "repo");
        write(&root.join("a.py"), "print('two')\n");
        write(&root.join("other/b.txt"), "changed\n");
        write(&root.join("untracked.txt"), "new file\n");
        Case { tmp, root }
    }

    fn client(&self, args: &[&str], result: &str) -> Run {
        let mut command = senpai(args);
        command.env(LAUNCHER_ENV, self.tmp.path().join("fake-rdg")).env(TIMEOUT_ENV, "60").env("STUB_RESULT", result);
        run(&mut command)
    }

    fn approve(&self, roots: &[&Path], extra: &[&str]) {
        let roots: Vec<String> = roots.iter().map(|r| s(r)).collect();
        let mut args = vec!["review", "--criterion", "ship it"];
        for root in &roots {
            args.extend(["--repo", root]);
        }
        args.extend(extra);
        let result = self.client(&args, APPROVE);
        assert_eq!(result.code, EXIT_OK, "{}", result.stderr);
    }

    fn commit(&self, root: &Path, messages: &[&str]) -> Run {
        let root = s(root);
        let mut args = vec!["commit", "--repo", &root];
        for message in messages {
            args.extend(["--message", message]);
        }
        self.client(&args, APPROVE)
    }
}

fn head(root: &Path) -> String {
    git(root, &["rev-parse", "HEAD"])
}

fn status(root: &Path) -> String {
    git(root, &["status", "--porcelain=v2", "--untracked-files=all"])
}

fn last_state(root: &Path) -> Value {
    ledger(root).last().expect("an entry")["state"].clone()
}

fn pre_commit(root: &Path, body: &str) {
    script(&git_common_dir(root).join("hooks/pre-commit"), &format!("#!/bin/sh\n{body}\n"));
}

fn plain_git(root: &Path, args: &[&str]) -> Run {
    let mut command = Command::new("git");
    command.arg("-C").arg(root).args(args).env("GIT_EDITOR", "true");
    isolate(&mut command);
    run(&mut command)
}

fn commits_exactly_the_approved_state_once() {
    let case = Case::new();
    case.approve(&[&case.root], &[]);
    let result = case.commit(&case.root, &["feat: two\n\nA body."]);
    assert_eq!(result.code, EXIT_OK, "{}", result.stderr);
    let payload = result.json();
    assert_eq!(payload["state"], json!("consumed"));
    assert_eq!(payload["commits"][0]["commit"], json!(head(&case.root).trim()));
    assert_eq!(status(&case.root), "");
    assert_eq!(git(&case.root, &["log", "-1", "--format=%B"]).trim(), "feat: two\n\nA body.");
    assert_eq!(last_state(&case.root), json!("consumed"));

    write(&case.root.join("a.py"), "print('three')\n");
    let before = head(&case.root);
    assert_eq!(case.commit(&case.root, &["again"]).code, EXIT_NOT_APPROVED);
    assert_eq!(head(&case.root), before);
}

fn refuses_without_a_matching_approval() {
    let case = Case::new();
    let before = (head(&case.root), status(&case.root));
    let result = case.commit(&case.root, &["x"]);
    assert_eq!(result.code, EXIT_NOT_APPROVED, "{}", result.stderr);
    assert!(result.json()["reason"].as_str().unwrap().contains("no task review approval"), "{}", result.stdout);
    assert_eq!((head(&case.root), status(&case.root)), before);

    case.approve(&[&case.root], &[]);
    write(&case.root.join("a.py"), "print('changed after approval')\n");
    let before = (head(&case.root), status(&case.root));
    let result = case.commit(&case.root, &["x"]);
    assert_eq!(result.code, EXIT_NOT_APPROVED, "{}", result.stderr);
    assert!(result.json()["reason"].as_str().unwrap().contains("changed since"), "{}", result.stdout);
    assert_eq!((head(&case.root), status(&case.root)), before);
}

fn takes_the_scope_from_the_approval() {
    let case = Case::new();
    case.approve(&[&case.root], &["--paths", "a.py"]);
    let result = case.commit(&case.root, &["only a"]);
    assert_eq!(result.code, EXIT_OK, "{}", result.stderr);
    assert_eq!(git(&case.root, &["show", "--name-only", "--format=", "HEAD"]), "a.py\n");
    let left = git(&case.root, &["status", "--porcelain"]);
    assert_eq!(left, " M other/b.txt\n?? untracked.txt\n");
}

fn refuses_staged_files_outside_the_approval() {
    let case = Case::new();
    git(&case.root, &["add", "other/b.txt"]);
    case.approve(&[&case.root], &["--paths", "a.py"]);
    let before = (head(&case.root), status(&case.root));
    let result = case.commit(&case.root, &["x"]);
    assert_eq!(result.code, EXIT_ERROR, "{}", result.stderr);
    assert!(result.stderr.contains("other/b.txt"), "{}", result.stderr);
    assert_eq!((head(&case.root), status(&case.root)), before);
}

fn commits_every_approved_repository() {
    let case = Case::new();
    let second = make_repo(case.tmp.path(), "second");
    write(&second.join("a.py"), "print('second')\n");
    case.approve(&[&case.root, &second], &[]);
    let result = case.commit(&second, &["first message", "second message"]);
    assert_eq!(result.code, EXIT_OK, "{}", result.stderr);
    for (root, message) in [(&case.root, "first message"), (&second, "second message")] {
        assert_eq!(git(root, &["log", "-1", "--format=%s"]).trim(), message);
        assert_eq!(status(root), "");
        assert_eq!(last_state(root), json!("consumed"));
    }
}

fn commits_deletions_renames_and_links() {
    let case = Case::new();
    std::fs::remove_file(case.root.join("a.py")).expect("unlink");
    git(&case.root, &["mv", "other/b.txt", "moved [1].txt"]);
    std::os::unix::fs::symlink("untracked.txt", case.root.join("link")).expect("symlink");
    case.approve(&[&case.root], &[]);
    let result = case.commit(&case.root, &["shapes"]);
    assert_eq!(result.code, EXIT_OK, "{}", result.stderr);
    assert_eq!(status(&case.root), "");
    assert_eq!(git(&case.root, &["ls-tree", "-r", "--name-only", "HEAD"]), "link\nmoved [1].txt\nuntracked.txt\n");
}

fn a_failed_commit_keeps_the_index_and_the_approval() {
    let case = Case::new();
    case.approve(&[&case.root], &[]);
    pre_commit(&case.root, "echo lint-says-no >&2; exit 1");
    let before = (head(&case.root), status(&case.root));
    let result = case.commit(&case.root, &["x"]);
    assert_eq!(result.code, EXIT_ERROR, "{}", result.stdout);
    assert!(result.stderr.contains("lint-says-no"), "{}", result.stderr);
    assert_eq!((head(&case.root), status(&case.root)), before);
    pre_commit(&case.root, "exit 0");
    assert_eq!(case.commit(&case.root, &["x"]).code, EXIT_OK);
}

fn a_second_repository_that_fails_spends_the_approval() {
    let case = Case::new();
    let second = make_repo(case.tmp.path(), "second");
    write(&second.join("a.py"), "print('second')\n");
    case.approve(&[&case.root, &second], &[]);
    pre_commit(&second, "exit 1");
    let before = (head(&second), status(&second));
    let result = case.commit(&case.root, &["x"]);
    assert_eq!(result.code, EXIT_ERROR, "{}", result.stdout);
    assert!(result.stderr.contains(head(&case.root).trim()), "{}", result.stderr);
    assert_eq!((head(&second), status(&second)), before);
    for root in [&case.root, &second] {
        assert_eq!(last_state(root), json!("consumed"));
    }
}

fn reports_a_hook_that_changes_the_commit() {
    let case = Case::new();
    case.approve(&[&case.root], &[]);
    pre_commit(&case.root, "echo formatted > a.py; git add a.py");
    let result = case.commit(&case.root, &["x"]);
    assert_eq!(result.code, EXIT_ERROR, "{}", result.stdout);
    assert!(result.stderr.contains("differs from the approved state"), "{}", result.stderr);
    assert_eq!(last_state(&case.root), json!("consumed"));
}

fn refuses_range_approvals_and_bad_messages() {
    let case = Case::new();
    case.approve(&[&case.root], &[]);
    let before = (head(&case.root), status(&case.root));
    for messages in [&[][..], &["  "], &["one", "two"]] {
        assert_eq!(case.commit(&case.root, messages).code, EXIT_ERROR, "{messages:?}");
    }
    let mut entry = ledger(&case.root).pop().expect("an entry");
    entry["repositories"][0]["base"] = json!("HEAD");
    let path = git_common_dir(&case.root).join(LEDGER_NAME);
    write(&path, &format!("{}{entry}\n", read(&path)));
    let result = case.commit(&case.root, &["x"]);
    assert_eq!(result.code, EXIT_ERROR, "{}", result.stdout);
    assert!(result.stderr.contains("range"), "{}", result.stderr);
    assert_eq!((head(&case.root), status(&case.root)), before);
}

fn a_review_in_another_worktree_does_not_hide_the_approval() {
    let case = Case::new();
    let tree = case.tmp.path().join("tree");
    git(&case.root, &["worktree", "add", "-q", "-b", "side", &s(&tree)]);
    write(&tree.join("a.py"), "print('side')\n");
    case.approve(&[&tree], &[]);
    let rejected = case.client(&["review", "--criterion", "c", "--repo", &s(&case.root)], REJECT);
    assert_eq!(rejected.code, EXIT_NOT_APPROVED);
    assert_eq!(case.commit(&case.root, &["x"]).code, EXIT_NOT_APPROVED);
    let result = case.commit(&tree, &["side"]);
    assert_eq!(result.code, EXIT_OK, "{}{}", result.stdout, result.stderr);
    assert_eq!(status(&tree), "");
}

fn gate_allows_only_senpai_commit() {
    let case = Case::new();
    pre_commit(&case.root, &format!("exec {} gate", shell_quote(&s(&binary()))));
    case.approve(&[&case.root], &[]);
    let before = head(&case.root);
    let refused = plain_git(&case.root, &["commit", "-qam", "plain"]);
    assert_eq!(refused.code, 1, "{}", refused.stderr);
    assert!(refused.stderr.contains("senpai commit"), "{}", refused.stderr);
    assert_eq!(head(&case.root), before);
    let result = case.commit(&case.root, &["approved"]);
    assert_eq!(result.code, EXIT_OK, "{}", result.stderr);
    write(&case.root.join("a.py"), "print('later')\n");
    assert_eq!(plain_git(&case.root, &["commit", "-qam", "plain"]).code, 1);
}

fn gate_allows_replays_and_message_changes() {
    let case = Case::new();
    commit(&case.root, "base");
    git(&case.root, &["checkout", "-q", "-b", "side"]);
    write(&case.root.join("a.py"), "side\n");
    commit(&case.root, "side");
    git(&case.root, &["checkout", "-q", "main"]);
    write(&case.root.join("a.py"), "main\n");
    commit(&case.root, "main");
    pre_commit(&case.root, &format!("exec {} gate", shell_quote(&s(&binary()))));

    let amended = plain_git(&case.root, &["commit", "-q", "--amend", "-m", "better words"]);
    assert_eq!(amended.code, 0, "{}", amended.stderr);
    assert_ne!(plain_git(&case.root, &["cherry-pick", "side"]).code, 0);
    write(&case.root.join("a.py"), "resolved\n");
    git(&case.root, &["add", "a.py"]);
    let picked = plain_git(&case.root, &["cherry-pick", "--continue"]);
    assert_eq!(picked.code, 0, "{}", picked.stderr);

    git(&case.root, &["reset", "-q", "--hard", "HEAD~1"]);
    assert_ne!(plain_git(&case.root, &["merge", "side"]).code, 0);
    write(&case.root.join("a.py"), "merged\n");
    git(&case.root, &["add", "a.py"]);
    assert_eq!(plain_git(&case.root, &["commit", "--no-edit"]).code, 1);
    case.approve(&[&case.root], &[]);
    let merged = case.commit(&case.root, &["merge side"]);
    assert_eq!(merged.code, EXIT_OK, "{}", merged.stderr);
    assert_eq!(git(&case.root, &["log", "-1", "--format=%P"]).split_whitespace().count(), 2);
}
