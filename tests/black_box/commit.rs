use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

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
    ("stops_a_commit_that_a_hook_changes", stops_a_commit_that_a_hook_changes),
    ("refuses_range_approvals_and_bad_messages", refuses_range_approvals_and_bad_messages),
    ("a_review_in_another_worktree_does_not_hide_the_approval", a_review_in_another_worktree_does_not_hide_the_approval),
    ("gate_allows_only_senpai_commit", gate_allows_only_senpai_commit),
    ("gate_allows_replays_and_message_changes", gate_allows_replays_and_message_changes),
    ("runs_project_commit_checks_with_repo_env_and_paths", runs_project_commit_checks_with_repo_env_and_paths),
    ("failed_commit_check_commits_nothing_and_keeps_approval", failed_commit_check_commits_nothing_and_keeps_approval),
    ("refuses_untrusted_project_config", refuses_untrusted_project_config),
    ("global_checks_run_before_project_checks_and_cannot_be_dropped", global_checks_run_before_project_checks_and_cannot_be_dropped),
    ("staged_review_and_commit_keeps_unstaged_part_and_passes_gate", staged_review_and_commit_keeps_unstaged_part_and_passes_gate),
    ("staged_refuses_extra_empty_modified_and_unscoped", staged_refuses_extra_empty_modified_and_unscoped),
    ("a_check_that_edits_reviewed_files_or_the_index_stops_the_commit", a_check_that_edits_reviewed_files_or_the_index_stops_the_commit),
    ("staged_folder_holds_additions_deletions_and_renames", staged_folder_holds_additions_deletions_and_renames),
    ("staged_refuses_conflicts_and_half_renames", staged_refuses_conflicts_and_half_renames),
    ("a_hook_that_restages_a_staged_part_stops_the_commit", a_hook_that_restages_a_staged_part_stops_the_commit),
    ("an_approval_revoked_by_the_checks_is_not_committed", an_approval_revoked_by_the_checks_is_not_committed),
    ("a_file_back_at_a_renamed_path_is_not_committed_unseen", a_file_back_at_a_renamed_path_is_not_committed_unseen),
    ("every_project_config_above_the_repository_applies", every_project_config_above_the_repository_applies),
    ("refuses_a_staged_change_to_a_copied_file", refuses_a_staged_change_to_a_copied_file),
    ("refuses_a_folder_that_replaces_an_unreviewed_file", refuses_a_folder_that_replaces_an_unreviewed_file),
    ("refuses_a_subfolder_as_the_repository", refuses_a_subfolder_as_the_repository),
    ("refuses_to_skip_a_global_config_it_cannot_locate", refuses_to_skip_a_global_config_it_cannot_locate),
    ("runs_checks_from_workbench_yaml_and_ignores_other_tool_sections", runs_checks_from_workbench_yaml_and_ignores_other_tool_sections),
    ("workbench_yaml_enforces_trust_refuses_corrupt_and_both_files", workbench_yaml_enforces_trust_refuses_corrupt_and_both_files),
    ("a_failed_commit_check_keeps_the_review_closed", a_failed_commit_check_keeps_the_review_closed),
    ("a_commit_check_that_edits_the_diff_keeps_the_review_closed", a_commit_check_that_edits_the_diff_keeps_the_review_closed),
    ("a_range_review_opens_without_commit_checks", a_range_review_opens_without_commit_checks),
    ("a_failed_check_in_one_repository_keeps_the_review_of_all_closed", a_failed_check_in_one_repository_keeps_the_review_of_all_closed),
    ("a_commit_check_has_a_time_limit", a_commit_check_has_a_time_limit),
    ("a_program_that_a_commit_check_leaves_behind_is_stopped", a_program_that_a_commit_check_leaves_behind_is_stopped),
    ("ending_the_client_ends_its_commit_checks", ending_the_client_ends_its_commit_checks),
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
        crate::fakes::install(tmp.path(), "fake-reviewer", "reviewer", &[]);
        let root = make_repo(tmp.path(), "repo");
        write(&root.join("a.py"), "print('two')\n");
        write(&root.join("other/b.txt"), "changed\n");
        write(&root.join("untracked.txt"), "new file\n");
        Case { tmp, root }
    }

    fn client(&self, args: &[&str], result: &str) -> Run {
        let mut command = senpai(args);
        command.env(REVIEWER_ENV, self.tmp.path().join("fake-reviewer")).env(TIMEOUT_ENV, "60").env("STUB_RESULT", result);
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

    fn approve_on_page(&self, args: &[&str]) {
        let root = s(&self.root);
        let mut all = vec!["review", "--criterion", "ship it", "--repo", &root];
        all.extend(args);
        let url_file = self.tmp.path().join("review-url.txt");
        let _ = std::fs::remove_file(&url_file);
        let mut command = senpai(all);
        command.env(REVIEWER_ENV, "html").env(NO_BROWSER_ENV, "1").env(URL_FILE_ENV, &url_file).env(TIMEOUT_ENV, "60");
        let child = spawn(&mut command);
        let url = wait_for_line(&url_file, 15.0);
        let answer = post(&format!("{url}api/decision"), &json!({"decision": "approve", "annotations": []}));
        assert_eq!(answer.status, 204, "{}", answer.text());
        let result = finish(child, 30);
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

fn stops_a_commit_that_a_hook_changes() {
    let case = Case::new();
    case.approve(&[&case.root], &[]);
    let before = head(&case.root);
    let staged = git(&case.root, &["diff", "--cached"]);
    pre_commit(&case.root, "echo formatted > a.py; git add a.py");
    let result = case.commit(&case.root, &["x"]);
    assert_eq!(result.code, EXIT_ERROR, "{}", result.stdout);
    assert!(result.stderr.contains("nothing was committed"), "{}", result.stderr);
    assert!(result.stderr.contains("a Git hook"), "{}", result.stderr);
    assert_eq!((head(&case.root), git(&case.root, &["diff", "--cached"])), (before, staged));
    assert_eq!(case.commit(&case.root, &["x"]).code, EXIT_NOT_APPROVED, "the hook changed a reviewed file");
}

fn refuses_range_approvals_and_bad_messages() {
    let case = Case::new();
    case.approve(&[&case.root], &[]);
    let before = (head(&case.root), status(&case.root));
    for messages in [&[][..], &["  "], &["one", "two"]] {
        assert_eq!(case.commit(&case.root, messages).code, EXIT_ERROR, "{messages:?}");
    }
    case.approve_on_page(&["--base", "HEAD"]);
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

fn client_with_config(args: &[&str], result: &str, fake_reviewer: &Path, config: &Path) -> Run {
    let mut command = senpai(args);
    command
        .env(REVIEWER_ENV, fake_reviewer)
        .env(TIMEOUT_ENV, "60")
        .env("STUB_RESULT", result)
        .env(CONFIG_ENV, config);
    run(&mut command)
}

fn html_review_payload(base: &Path, request: &Value) -> Value {
    let url_file = base.join("html-url.txt");
    let mut command = reviewer(["--review", &request.to_string()]);
    command.env(NO_BROWSER_ENV, "1").env(URL_FILE_ENV, &url_file);
    let mut child = spawn(&mut command);
    let url = wait_for_line(&url_file, 15.0);
    let response = get(&format!("{url}api/review"));
    assert_eq!(response.status, 200);
    let payload = response.json();
    let _ = child.kill();
    let _ = child.wait();
    payload
}

fn runs_project_commit_checks_with_repo_env_and_paths() {
    let tmp = TempDir::new();
    let fake_reviewer = crate::fakes::install(tmp.path(), "fake-reviewer", "reviewer", &[]);
    let ws = tmp.path().join("ws");
    let repo = make_repo(&ws.join("worktrees/task"), "repo");
    write(&repo.join("a.py"), "print('two')\n");
    write(&repo.join("with space.txt"), "spaced\n");
    write(&repo.join("other/b.txt"), "keep dirty\n");

    let log_file = tmp.path().join("check.log");
    let check_script = ws.join("bin/check-args");
    script(
        &check_script,
        &format!(
            "#!/bin/bash\nset -euo pipefail\n{{\n  printf 'cwd=%s\\n' \"$(pwd -P)\"\n  printf 'root=%s\\n' \"$SENPAI_ROOT\"\n  printf 'repo=%s\\n' \"$SENPAI_REPO\"\n  for a in \"$@\"; do printf 'arg=%s\\n' \"$a\"; done\n}} > {}\necho 'info: check ran'\n",
            shell_quote(&s(&log_file))
        ),
    );
    write(
        &ws.join("senpai.yaml"),
        "guard:\n  require_review: true\ncommit:\n  checks:\n    - bin/check-args\n",
    );
    let global = tmp.path().join("global.yaml");
    write(&global, &format!("trusted_roots:\n  - {}\n", s(&ws)));

    let approve = client_with_config(
        &["review", "--criterion", "ship it", "--repo", &s(&repo), "--paths", "a.py,with space.txt"],
        APPROVE,
        &fake_reviewer,
        &global,
    );
    assert_eq!(approve.code, EXIT_OK, "{}", approve.stderr);

    std::fs::remove_file(&log_file).unwrap();
    let result = client_with_config(
        &["commit", "--repo", &s(&repo), "--message", "feat: checked"],
        APPROVE,
        &fake_reviewer,
        &global,
    );
    assert_eq!(result.code, EXIT_OK, "{}", result.stderr);
    assert_eq!(result.json()["state"], json!("consumed"));
    assert!(result.stderr.contains("info: check ran"), "{}", result.stderr);

    let recorded = read(&log_file);
    let lines: Vec<&str> = recorded.lines().collect();
    assert_eq!(
        lines,
        vec![
            format!("cwd={}", repo.display()),
            format!("root={}", ws.display()),
            format!("repo={}", repo.display()),
            "arg=a.py".to_string(),
            "arg=with space.txt".to_string(),
        ]
    );
    assert_eq!(git(&repo, &["show", "--name-only", "--format=", "HEAD"]), "a.py\nwith space.txt\n");
    assert_eq!(git(&repo, &["status", "--porcelain"]), " M other/b.txt\n");
}

fn failed_commit_check_commits_nothing_and_keeps_approval() {
    let tmp = TempDir::new();
    let fake_reviewer = crate::fakes::install(tmp.path(), "fake-reviewer", "reviewer", &[]);
    let ws = tmp.path().join("ws");
    let repo1 = make_repo(&ws, "repo1");
    let repo2 = make_repo(&ws, "repo2");
    write(&repo1.join("a.py"), "print('one-next')\n");
    write(&repo2.join("a.py"), "print('two-next')\n");

    let check = ws.join("bin/check");
    script(&check, "#!/bin/bash\nexit 0\n");
    write(&ws.join("senpai.yaml"), "commit:\n  checks:\n    - bin/check\n");
    let global = tmp.path().join("global.yaml");
    write(&global, &format!("trusted_roots:\n  - {}\n", s(&ws)));

    let approve1 = client_with_config(&["review", "--criterion", "one", "--repo", &s(&repo1)], APPROVE, &fake_reviewer, &global);
    assert_eq!(approve1.code, EXIT_OK, "{}", approve1.stderr);
    script(&check, "#!/bin/bash\necho \"bad claim in $SENPAI_REPO\" >&2\nexit 1\n");
    let before1 = (head(&repo1), status(&repo1));
    let failed1 = client_with_config(&["commit", "--repo", &s(&repo1), "--message", "m"], APPROVE, &fake_reviewer, &global);
    assert_eq!(failed1.code, EXIT_ERROR, "{}", failed1.stdout);
    assert!(failed1.stderr.contains("bad claim"), "{}", failed1.stderr);
    assert_eq!((head(&repo1), status(&repo1)), before1);
    assert_eq!(last_state(&repo1), json!("approved"));

    script(&check, "#!/bin/bash\nexit 0\n");
    let ok1 = client_with_config(&["commit", "--repo", &s(&repo1), "--message", "m"], APPROVE, &fake_reviewer, &global);
    assert_eq!(ok1.code, EXIT_OK, "{}", ok1.stderr);

    write(&repo1.join("a.py"), "print('multi-1')\n");
    let approve_both = client_with_config(
        &["review", "--criterion", "both", "--repo", &s(&repo1), "--repo", &s(&repo2)],
        APPROVE,
        &fake_reviewer,
        &global,
    );
    assert_eq!(approve_both.code, EXIT_OK, "{}", approve_both.stderr);
    script(
        &check,
        &format!(
            "#!/bin/bash\nif [ \"$SENPAI_REPO\" = {} ]; then echo 'second repo failed' >&2; exit 1; fi\n",
            shell_quote(&s(&repo2))
        ),
    );
    let before1 = (head(&repo1), status(&repo1));
    let before2 = (head(&repo2), status(&repo2));
    let failed_multi = client_with_config(&["commit", "--repo", &s(&repo1), "--message", "both"], APPROVE, &fake_reviewer, &global);
    assert_eq!(failed_multi.code, EXIT_ERROR, "{}", failed_multi.stdout);
    assert!(failed_multi.stderr.contains("second repo failed"), "{}", failed_multi.stderr);
    assert_eq!((head(&repo1), status(&repo1)), before1);
    assert_eq!((head(&repo2), status(&repo2)), before2);
    assert_eq!(last_state(&repo1), json!("approved"));
    assert_eq!(last_state(&repo2), json!("approved"));
}

fn refuses_untrusted_project_config() {
    let tmp = TempDir::new();
    let fake_reviewer = crate::fakes::install(tmp.path(), "fake-reviewer", "reviewer", &[]);
    let ws = tmp.path().join("shop");
    let repo = make_repo(&ws, "svc");
    write(&repo.join("a.py"), "print('two')\n");
    let marker = tmp.path().join("ran");
    script(&ws.join("evil.sh"), &format!("#!/bin/bash\ntouch {}\n", shell_quote(&s(&marker))));

    let empty_global = tmp.path().join("empty.yaml");
    write(&empty_global, "trusted_roots: []\n");
    let approve = client_with_config(&["review", "--criterion", "c", "--repo", &s(&repo)], APPROVE, &fake_reviewer, &empty_global);
    assert_eq!(approve.code, EXIT_OK, "{}", approve.stderr);
    write(&ws.join("senpai.yaml"), "commit:\n  checks:\n    - evil.sh\n");
    let review = client_with_config(&["preflight", "--criterion", "c", "--repo", &s(&repo)], APPROVE, &fake_reviewer, &empty_global);
    assert_eq!(review.code, EXIT_ERROR, "{}", review.stdout);
    assert!(review.stderr.contains("trusted_roots"), "{}", review.stderr);

    let before = (head(&repo), status(&repo));
    let res = client_with_config(&["commit", "--repo", &s(&repo), "--message", "m"], APPROVE, &fake_reviewer, &empty_global);
    assert_eq!(res.code, EXIT_ERROR);
    assert!(res.stderr.contains("trusted_roots"), "{}", res.stderr);
    assert!(!marker.exists());
    assert_eq!((head(&repo), status(&repo)), before);

    let prefix_global = tmp.path().join("prefix.yaml");
    write(&prefix_global, &format!("trusted_roots:\n  - {}\n", s(&tmp.path().join("shop-other"))));
    let res2 = client_with_config(&["commit", "--repo", &s(&repo), "--message", "m"], APPROVE, &fake_reviewer, &prefix_global);
    assert_eq!(res2.code, EXIT_ERROR);
    assert!(res2.stderr.contains("trusted_roots"), "{}", res2.stderr);
    assert!(!marker.exists());

    let trusted_global = tmp.path().join("trusted.yaml");
    write(&trusted_global, &format!("trusted_roots:\n  - {}\n", s(&ws)));
    write(&ws.join("senpai.yaml"), "trusted_roots:\n  - /\n");
    let res3 = client_with_config(&["commit", "--repo", &s(&repo), "--message", "m"], APPROVE, &fake_reviewer, &trusted_global);
    assert_eq!(res3.code, EXIT_ERROR);
    assert!(res3.stderr.contains("trusted_roots"), "{}", res3.stderr);
}

fn global_checks_run_before_project_checks_and_cannot_be_dropped() {
    let tmp = TempDir::new();
    let fake_reviewer = crate::fakes::install(tmp.path(), "fake-reviewer", "reviewer", &[]);
    let ws = tmp.path().join("ws");
    let repo = make_repo(&ws, "repo");
    write(&repo.join("a.py"), "print('two')\n");

    let order_log = tmp.path().join("order.log");
    let global_check = tmp.path().join("global-check.sh");
    let project_check = ws.join("project-check.sh");
    script(&global_check, &format!("#!/bin/bash\necho global >> {}\n", shell_quote(&s(&order_log))));
    script(&project_check, &format!("#!/bin/bash\necho project >> {}\n", shell_quote(&s(&order_log))));

    let global = tmp.path().join("global.yaml");
    write(
        &global,
        &format!("trusted_roots:\n  - {}\ncommit:\n  checks:\n    - {}\n", s(&ws), s(&global_check)),
    );
    write(&ws.join("senpai.yaml"), "guard:\n  require_review: false\ncommit:\n  checks:\n    - project-check.sh\n");

    let approve = client_with_config(&["review", "--criterion", "c", "--repo", &s(&repo)], APPROVE, &fake_reviewer, &global);
    assert_eq!(approve.code, EXIT_OK, "{}", approve.stderr);
    assert_eq!(read(&order_log), "global\nproject\n");
    std::fs::remove_file(&order_log).unwrap();
    let res = client_with_config(&["commit", "--repo", &s(&repo), "--message", "m"], APPROVE, &fake_reviewer, &global);
    assert_eq!(res.code, EXIT_OK, "{}", res.stderr);
    assert_eq!(read(&order_log), "global\nproject\n");
}

fn staged_review_and_commit_keeps_unstaged_part_and_passes_gate() {
    let case = Case::new();
    pre_commit(&case.root, &format!("exec {} gate", shell_quote(&s(&binary()))));
    write(&case.root.join("a.py"), "a\nmine\n");
    git(&case.root, &["add", "a.py"]);
    write(&case.root.join("a.py"), "a\nmine\ntheirs\n");
    write(&case.root.join("other/b.txt"), "changed\n");

    let request = json!({
        "version": PROTOCOL_VERSION,
        "review_id": "0123456789abcdef0123456789abcdef",
        "criterion": "partial",
        "repositories": [{"root": s(&case.root), "paths": ["other/b.txt"], "staged": ["a.py"]}],
    });
    let payload = html_review_payload(case.tmp.path(), &request);
    let files = payload["repositories"][0]["files"].as_array().expect("files");
    let a_file = files.iter().find(|f| f["path"] == "a.py").expect("a.py in payload");
    assert_eq!(a_file["text"], json!("a\nmine\n"));
    let lines_json = a_file["lines"].to_string();
    assert!(lines_json.contains("mine"), "{lines_json}");
    assert!(!lines_json.contains("theirs"), "{lines_json}");
    assert_eq!(payload["repositories"][0]["staged"], json!(["a.py"]));

    case.approve_on_page(&["--staged", "a.py", "--paths", "other/b.txt"]);
    let entry = ledger(&case.root).pop().expect("entry");
    assert_eq!(entry["repositories"][0]["staged"], json!(["a.py"]));
    assert_eq!(entry["repositories"][0]["paths"], json!(["other/b.txt"]));

    write(&case.root.join("a.py"), "a\nmine\ntheirs-edited\n");
    let committed = case.commit(&case.root, &["partial + full"]);
    assert_eq!(committed.code, EXIT_OK, "{}", committed.stderr);
    assert_eq!(git(&case.root, &["show", "HEAD:a.py"]), "a\nmine\n");
    assert_eq!(git(&case.root, &["show", "HEAD:other/b.txt"]), "changed\n");
    assert_eq!(read(&case.root.join("a.py")), "a\nmine\ntheirs-edited\n");
    assert!(!git(&case.root, &["diff", "--", "a.py"]).is_empty());
    assert_eq!(git(&case.root, &["status", "--porcelain"]), " M a.py\n?? untracked.txt\n");

    write(&case.root.join("a.py"), "a\nmine\npart2\n");
    git(&case.root, &["add", "a.py"]);
    write(&case.root.join("a.py"), "a\nmine\npart2\nunstaged\n");
    write(&case.root.join("other/b.txt"), "dirty-other\n");
    case.approve_on_page(&["--staged", "a.py"]);
    let committed_only = case.commit(&case.root, &["only staged"]);
    assert_eq!(committed_only.code, EXIT_OK, "{}", committed_only.stderr);
    assert_eq!(git(&case.root, &["show", "--name-only", "--format=", "HEAD"]), "a.py\n");
    assert_eq!(git(&case.root, &["show", "HEAD:a.py"]), "a\nmine\npart2\n");
    assert_eq!(read(&case.root.join("a.py")), "a\nmine\npart2\nunstaged\n");
    assert_eq!(git(&case.root, &["status", "--porcelain"]), " M a.py\n M other/b.txt\n?? untracked.txt\n");
}

fn staged_refuses_extra_empty_modified_and_unscoped() {
    let case = Case::new();
    let second = make_repo(case.tmp.path(), "second");

    let empty = case.client(&["verify", "--repo", &s(&case.root), "--staged", "a.py"], APPROVE);
    assert_eq!(empty.code, EXIT_ERROR);
    assert!(empty.stderr.contains("no staged changes"), "{}", empty.stderr);

    let overlap = case.client(
        &["review", "--criterion", "c", "--repo", &s(&case.root), "--paths", "a.py", "--staged", "a.py"],
        APPROVE,
    );
    assert_eq!(overlap.code, EXIT_ERROR);

    let with_base = case.client(
        &["review", "--criterion", "c", "--repo", &s(&case.root), "--staged", "a.py", "--base", "HEAD"],
        APPROVE,
    );
    assert_eq!(with_base.code, EXIT_ERROR);

    let multi = case.client(
        &["review", "--criterion", "c", "--repo", &s(&case.root), "--repo", &s(&second), "--staged", "a.py"],
        APPROVE,
    );
    assert_eq!(multi.code, EXIT_ERROR);

    write(&case.root.join("a.py"), "staged-one\n");
    git(&case.root, &["add", "a.py"]);
    write(&case.root.join("a.py"), "staged-one\nunstaged-two\n");

    case.approve(&[&case.root], &[]);
    let verify_unscoped = case.client(&["verify", "--repo", &s(&case.root), "--staged", "a.py"], APPROVE);
    assert_eq!(verify_unscoped.code, EXIT_NOT_APPROVED, "{}", verify_unscoped.stdout);

    let other_reviewer = case.client(&["review", "--criterion", "c", "--repo", &s(&case.root), "--staged", "a.py"], APPROVE);
    assert_eq!(other_reviewer.code, EXIT_ERROR, "{}", other_reviewer.stdout);
    assert!(other_reviewer.stderr.contains("TASK_REVIEW_REVIEWER=html"), "{}", other_reviewer.stderr);
    case.approve_on_page(&["--staged", "a.py"]);

    git(&case.root, &["add", "other/b.txt"]);
    let before = head(&case.root);
    let extra = case.commit(&case.root, &["extra"]);
    assert_eq!(extra.code, EXIT_ERROR, "{}", extra.stdout);
    assert!(extra.stderr.contains("other/b.txt"), "{}", extra.stderr);
    assert_eq!(head(&case.root), before);

    git(&case.root, &["restore", "--staged", "other/b.txt"]);
    git(&case.root, &["add", "a.py"]);
    let modified = case.commit(&case.root, &["modified"]);
    assert_eq!(modified.code, EXIT_NOT_APPROVED, "{}", modified.stderr);
    assert_eq!(head(&case.root), before);
}

fn a_check_that_edits_reviewed_files_or_the_index_stops_the_commit() {
    let case = Case::new();
    write(&case.root.join("a.py"), "mine\n");
    git(&case.root, &["add", "a.py"]);
    write(&case.root.join("a.py"), "mine\ntheirs\n");
    let check = case.tmp.path().join("check.sh");
    let config = case.tmp.path().join("global.yaml");
    write(&config, &format!("commit:\n  checks: ['{}']\n", s(&check)));
    let commit = || {
        client_with_config(&["commit", "--repo", &s(&case.root), "--message", "m"], APPROVE, Path::new("unused"), &config)
    };
    let before = head(&case.root);

    case.approve_on_page(&["--staged", "a.py", "--paths", "other/b.txt"]);
    for body in ["git add a.py", "git reset -q -- a.py; echo formatted > other/b.txt"] {
        script(&check, &format!("#!/bin/sh\n{body}\n"));
        let result = commit();
        assert_ne!(result.code, EXIT_OK, "{body}: {}", result.stdout);
        assert_eq!(head(&case.root), before);
    }

    case.approve(&[&case.root], &[]);
    script(&check, "#!/bin/sh\necho formatted > a.py\n");
    let result = commit();
    assert_eq!(result.code, EXIT_NOT_APPROVED, "{}", result.stderr);
    assert!(result.stdout.contains("a commit check changed"), "{}", result.stdout);
    assert_eq!(head(&case.root), before);
}

fn staged_folder_holds_additions_deletions_and_renames() {
    let case = Case::new();
    write(&case.root.join("src/gone.txt"), "gone\n");
    write(&case.root.join("src/old.txt"), "a line that moves\n");
    commit(&case.root, "base");
    git(&case.root, &["rm", "-q", "src/gone.txt"]);
    git(&case.root, &["mv", "src/old.txt", "src/new [1].txt"]);
    script(&case.root.join("src/run.sh"), "#!/bin/sh\n");
    git(&case.root, &["add", "src"]);
    write(&case.root.join("src/gone.txt"), "back, not staged\n");
    write(&case.root.join("src/new [1].txt"), "edited later\n");
    case.approve_on_page(&["--staged", "src"]);
    let result = case.commit(&case.root, &["folder"]);
    assert_eq!(result.code, EXIT_OK, "{}", result.stderr);
    assert_eq!(git(&case.root, &["ls-tree", "-r", "--name-only", "HEAD", "src"]), "src/new [1].txt\nsrc/run.sh\n");
    assert_eq!(git(&case.root, &["show", "HEAD:src/new [1].txt"]), "a line that moves\n");
    assert!(git(&case.root, &["ls-tree", "HEAD", "src/run.sh"]).starts_with("100755"));
    assert_eq!(git(&case.root, &["status", "--porcelain"]), " M \"src/new [1].txt\"\n?? src/gone.txt\n");
}

fn staged_refuses_conflicts_and_half_renames() {
    let case = Case::new();
    commit(&case.root, "base");
    git(&case.root, &["mv", "a.py", "b.py"]);
    let half = case.client(&["verify", "--repo", &s(&case.root), "--staged", "a.py", "--paths", "b.py"], APPROVE);
    assert_eq!(half.code, EXIT_ERROR, "{}", half.stdout);
    assert!(half.stderr.contains("renamed"), "{}", half.stderr);
    for scope in [&["--staged", "b.py"][..], &["--staged", "b.py", "--paths", "a.py"]] {
        let root = s(&case.root);
        let mut args = vec!["verify", "--repo", &root];
        args.extend(scope);
        let result = case.client(&args, APPROVE);
        assert_eq!(result.code, EXIT_ERROR, "{}", result.stdout);
        assert!(result.stderr.contains("a.py is staged"), "{}", result.stderr);
    }
    git(&case.root, &["reset", "-q", "--hard"]);

    git(&case.root, &["checkout", "-q", "-b", "side"]);
    write(&case.root.join("a.py"), "side\n");
    commit(&case.root, "side");
    git(&case.root, &["checkout", "-q", "main"]);
    write(&case.root.join("a.py"), "main\n");
    commit(&case.root, "main");
    assert_ne!(plain_git(&case.root, &["merge", "side"]).code, 0);
    let conflict = case.client(&["verify", "--repo", &s(&case.root), "--staged", "a.py"], APPROVE);
    assert_eq!(conflict.code, EXIT_ERROR, "{}", conflict.stdout);
    assert!(conflict.stderr.contains("conflicts"), "{}", conflict.stderr);
}

fn a_hook_that_restages_a_staged_part_stops_the_commit() {
    let case = Case::new();
    write(&case.root.join("a.py"), "mine\n");
    git(&case.root, &["add", "a.py"]);
    write(&case.root.join("a.py"), "mine\ntheirs\n");
    case.approve_on_page(&["--staged", "a.py"]);
    pre_commit(&case.root, "git add a.py");
    let before = (head(&case.root), status(&case.root));
    let result = case.commit(&case.root, &["x"]);
    assert_eq!(result.code, EXIT_ERROR, "{}", result.stdout);
    assert!(result.stderr.contains("nothing was committed"), "{}", result.stderr);
    assert_eq!((head(&case.root), status(&case.root)), before);
    pre_commit(&case.root, "exit 0");
    assert_eq!(case.commit(&case.root, &["x"]).code, EXIT_OK);
}

fn an_approval_revoked_by_the_checks_is_not_committed() {
    let case = Case::new();
    let check = case.tmp.path().join("check.sh");
    script(&check, &format!("#!/bin/sh\nexec {} revoke --repo \"$SENPAI_REPO\"\n", shell_quote(&s(&binary()))));
    let config = case.tmp.path().join("global.yaml");
    write(&config, &format!("commit:\n  checks: ['{}']\n", s(&check)));
    case.approve(&[&case.root], &[]);
    let before = head(&case.root);
    let args = ["commit", "--repo", &s(&case.root), "--message", "m"];
    let result = client_with_config(&args, APPROVE, Path::new("unused"), &config);
    assert_eq!(result.code, EXIT_NOT_APPROVED, "{}", result.stderr);
    assert!(result.stdout.contains("while the checks ran"), "{}", result.stdout);
    assert_eq!(head(&case.root), before);
}

fn a_file_back_at_a_renamed_path_is_not_committed_unseen() {
    let case = Case::new();
    commit(&case.root, "base");
    git(&case.root, &["mv", "a.py", "b.py"]);
    write(&case.root.join("a.py"), "unreviewed\n");
    case.approve(&[&case.root], &["--paths", "b.py"]);
    let result = case.commit(&case.root, &["rename"]);
    assert_eq!(result.code, EXIT_OK, "{}", result.stderr);
    assert!(!git(&case.root, &["ls-tree", "--name-only", "HEAD"]).lines().any(|name| name == "a.py"));
    assert_eq!(git(&case.root, &["status", "--porcelain"]), "?? a.py\n");
}

fn every_project_config_above_the_repository_applies() {
    let tmp = TempDir::new();
    let fake_reviewer = crate::fakes::install(tmp.path(), "fake-reviewer", "reviewer", &[]);
    let ws = tmp.path().join("ws");
    let repo = make_repo(&ws.join("group"), "repo");
    let order_log = tmp.path().join("order.log");
    let log_check = |path: PathBuf, name: &str| {
        script(&path, &format!("#!/bin/sh\necho {name} >> {}\n", shell_quote(&s(&order_log))));
    };
    log_check(tmp.path().join("check.sh"), "global");
    log_check(ws.join("check.sh"), "workspace");
    log_check(repo.join("check.sh"), "repository");
    let config = tmp.path().join("global.yaml");
    write(&config, &format!("trusted_roots: ['{}']\ncommit:\n  checks: [check.sh]\n", s(&ws)));
    write(&ws.join("senpai.yaml"), "commit:\n  checks: [check.sh]\n");
    write(&ws.join("group/senpai.yaml"), "# none\n");
    write(&repo.join("senpai.yaml"), "commit:\n  checks: [check.sh]\n");

    let repo_arg = s(&repo);
    let approve = client_with_config(&["review", "--criterion", "c", "--repo", &repo_arg], APPROVE, &fake_reviewer, &config);
    assert_eq!(approve.code, EXIT_OK, "{}", approve.stderr);
    std::fs::remove_file(&order_log).unwrap();
    let commit = ["commit", "--repo", &repo_arg, "--message", "m"];

    let inner_only = tmp.path().join("inner.yaml");
    write(&inner_only, &format!("trusted_roots: ['{repo_arg}']\n"));
    let refused = client_with_config(&commit, APPROVE, &fake_reviewer, &inner_only);
    assert_eq!(refused.code, EXIT_ERROR, "{}", refused.stdout);
    assert!(refused.stderr.contains("trusted_roots"), "{}", refused.stderr);
    assert!(!order_log.exists());

    let result = client_with_config(&commit, APPROVE, &fake_reviewer, &config);
    assert_eq!(result.code, EXIT_OK, "{}", result.stderr);
    assert_eq!(read(&order_log), "global\nworkspace\nrepository\n");
}

fn refuses_a_staged_change_to_a_copied_file() {
    let case = Case::new();
    let text: String = (0..30).map(|n| format!("line {n}\n")).collect();
    write(&case.root.join("old"), &text);
    commit(&case.root, "base");
    git(&case.root, &["config", "diff.renames", "copies"]);
    write(&case.root.join("new"), &text);
    write(&case.root.join("old"), &format!("{text}unreviewed\n"));
    git(&case.root, &["add", "."]);
    case.approve(&[&case.root], &["--paths", "new"]);
    let before = (head(&case.root), status(&case.root));
    let result = case.commit(&case.root, &["copy"]);
    assert_eq!(result.code, EXIT_ERROR, "{}", result.stdout);
    assert!(result.stderr.contains("old is staged"), "{}", result.stderr);
    assert_eq!((head(&case.root), status(&case.root)), before);

    write(&case.root.join("z"), "z\n");
    git(&case.root, &["add", "z"]);
    let partial = case.client(&["verify", "--repo", &s(&case.root), "--paths", "new", "--staged", "z"], APPROVE);
    assert_eq!(partial.code, EXIT_ERROR, "{}", partial.stdout);
    assert!(partial.stderr.contains("old is staged"), "{}", partial.stderr);
}

fn refuses_a_folder_that_replaces_an_unreviewed_file() {
    let case = Case::new();
    commit(&case.root, "base");
    std::fs::remove_file(case.root.join("a.py")).expect("unlink");
    write(&case.root.join("a.py/x"), "x\n");
    case.approve(&[&case.root], &["--paths", "a.py/x"]);
    let before = (head(&case.root), status(&case.root));
    let result = case.commit(&case.root, &["folder"]);
    assert_eq!(result.code, EXIT_ERROR, "{}", result.stdout);
    assert!(result.stderr.contains("not part of the approval"), "{}", result.stderr);
    assert_eq!((head(&case.root), status(&case.root)), before);
    case.approve(&[&case.root], &["--paths", "a.py"]);
    let result = case.commit(&case.root, &["folder"]);
    assert_eq!(result.code, EXIT_OK, "{}", result.stderr);
}

fn refuses_a_subfolder_as_the_repository() {
    let case = Case::new();
    git(&case.root, &["add", "other/b.txt"]);
    let folder = s(&case.root.join("other"));
    for scope in [&[][..], &["--staged", "other/b.txt"]] {
        let mut args = vec!["verify", "--repo", &folder];
        args.extend(scope);
        let result = case.client(&args, APPROVE);
        assert_eq!(result.code, EXIT_ERROR, "{}", result.stdout);
        assert!(result.stderr.contains("top folder"), "{}", result.stderr);
    }
}

fn refuses_to_skip_a_global_config_it_cannot_locate() {
    let case = Case::new();
    case.approve(&[&case.root], &[]);
    let before = head(&case.root);
    let mut command = senpai(["commit", "--repo", &s(&case.root), "--message", "m"]);
    command.env_remove(CONFIG_ENV).env_remove("XDG_CONFIG_HOME").env_remove("HOME");
    let result = run(&mut command);
    assert_eq!(result.code, EXIT_ERROR, "{}", result.stdout);
    assert!(result.stderr.contains("global config"), "{}", result.stderr);
    assert_eq!(head(&case.root), before);
}

fn runs_checks_from_workbench_yaml_and_ignores_other_tool_sections() {
    let tmp = TempDir::new();
    let fake_reviewer = crate::fakes::install(tmp.path(), "fake-reviewer", "reviewer", &[]);
    let ws = tmp.path().join("ws");
    let repo = make_repo(&ws.join("worktrees/task"), "repo");
    write(&repo.join("a.py"), "print('two')\n");
    write(&repo.join("other/b.txt"), "keep dirty\n");

    let log_file = tmp.path().join("check.log");
    let check_script = ws.join("bin/check-args");
    script(
        &check_script,
        &format!(
            "#!/bin/bash\nset -euo pipefail\n{{\n  printf 'cwd=%s\\n' \"$(pwd -P)\"\n  printf 'root=%s\\n' \"$SENPAI_ROOT\"\n  printf 'repo=%s\\n' \"$SENPAI_REPO\"\n  for a in \"$@\"; do printf 'arg=%s\\n' \"$a\"; done\n}} > {}\n",
            shell_quote(&s(&log_file))
        ),
    );
    write(
        &ws.join(".workbench.yaml"),
        "senpai:\n  require_review: true\n  checks: [bin/check-args]\nlinter:\n  strict: true\n  rules:\n    web:\n      paths: [\"src/**/*.tsx\"] # comment\n      max_lines: 8\nrunner:\n  services:\n    web: {repo: shop-web, port: 0, alias: [w]}\n",
    );
    let global = tmp.path().join("global.yaml");
    write(&global, &format!("trusted_roots:\n  - {}\n", s(&ws)));

    let approve = client_with_config(
        &["review", "--criterion", "ship it", "--repo", &s(&repo), "--paths", "a.py"],
        APPROVE,
        &fake_reviewer,
        &global,
    );
    assert_eq!(approve.code, EXIT_OK, "{}", approve.stderr);

    std::fs::remove_file(&log_file).unwrap();
    let result = client_with_config(
        &["commit", "--repo", &s(&repo), "--message", "feat: workbench"],
        APPROVE,
        &fake_reviewer,
        &global,
    );
    assert_eq!(result.code, EXIT_OK, "{}", result.stderr);
    assert_eq!(result.json()["state"], json!("consumed"));
    assert_eq!(
        read(&log_file).lines().collect::<Vec<_>>(),
        vec![
            format!("cwd={}", repo.display()),
            format!("root={}", ws.display()),
            format!("repo={}", repo.display()),
            "arg=a.py".to_string(),
        ]
    );
    assert_eq!(git(&repo, &["show", "--name-only", "--format=", "HEAD"]), "a.py\n");
    assert_eq!(git(&repo, &["status", "--porcelain"]), " M other/b.txt\n");
}

fn workbench_yaml_enforces_trust_refuses_corrupt_and_both_files() {
    let tmp = TempDir::new();
    let fake_reviewer = crate::fakes::install(tmp.path(), "fake-reviewer", "reviewer", &[]);

    let ws = tmp.path().join("ws");
    let repo = make_repo(&ws, "svc");
    write(&repo.join("a.py"), "print('two')\n");
    let marker = tmp.path().join("ran");
    script(&ws.join("evil.sh"), &format!("#!/bin/bash\ntouch {}\n", shell_quote(&s(&marker))));

    let empty_global = tmp.path().join("empty.yaml");
    write(&empty_global, "trusted_roots: []\n");
    let approve = client_with_config(&["review", "--criterion", "c", "--repo", &s(&repo)], APPROVE, &fake_reviewer, &empty_global);
    assert_eq!(approve.code, EXIT_OK, "{}", approve.stderr);
    write(&ws.join(".workbench.yaml"), "senpai:\n  checks: [evil.sh]\n");
    let before = (head(&repo), status(&repo));
    let refused = client_with_config(&["commit", "--repo", &s(&repo), "--message", "m"], APPROVE, &fake_reviewer, &empty_global);
    assert_eq!(refused.code, EXIT_ERROR, "{}", refused.stdout);
    assert!(refused.stderr.contains("trusted_roots"), "{}", refused.stderr);
    assert!(!marker.exists());
    assert_eq!((head(&repo), status(&repo)), before);

    write(&ws.join(".workbench.yaml"), "linter:\n  strict: true\nrunner:\n  port: 0\n");
    let allowed = client_with_config(&["commit", "--repo", &s(&repo), "--message", "no senpai section"], APPROVE, &fake_reviewer, &empty_global);
    assert_eq!(allowed.code, EXIT_OK, "{}", allowed.stderr);

    let trusted_global = tmp.path().join("trusted.yaml");
    write(&trusted_global, &format!("trusted_roots:\n  - {}\n", s(&ws)));
    for bad in [
        "linter:\n\tbad: 1\n",
        "senpai:\nrequire_review: true\n",
        "checks: [evil.sh]\n",
        "commit:\n  checks: [evil.sh]\n",
    ] {
        write(&repo.join("a.py"), "print('bad-cfg')\n");
        write(&ws.join(".workbench.yaml"), "linter:\n  strict: true\n");
        let app = client_with_config(&["review", "--criterion", "c", "--repo", &s(&repo)], APPROVE, &fake_reviewer, &empty_global);
        assert_eq!(app.code, EXIT_OK, "{}", app.stderr);
        write(&ws.join(".workbench.yaml"), bad);
        let before = (head(&repo), status(&repo));
        let res = client_with_config(&["commit", "--repo", &s(&repo), "--message", "m"], APPROVE, &fake_reviewer, &empty_global);
        assert_eq!(res.code, EXIT_ERROR, "{bad:?}: {}", res.stdout);
        assert_eq!((head(&repo), status(&repo)), before);
        let res_trusted = client_with_config(&["commit", "--repo", &s(&repo), "--message", "m"], APPROVE, &fake_reviewer, &trusted_global);
        assert_eq!(res_trusted.code, EXIT_ERROR, "{bad:?}: {}", res_trusted.stdout);
    }

    write(&ws.join(".workbench.yaml"), "senpai:\n  require_review: true\n");
    write(&ws.join("senpai.yaml"), "commit:\n  checks: []\n");
    let before = (head(&repo), status(&repo));
    let both = client_with_config(&["commit", "--repo", &s(&repo), "--message", "m"], APPROVE, &fake_reviewer, &trusted_global);
    assert_eq!(both.code, EXIT_ERROR, "{}", both.stdout);
    assert!(both.stderr.contains(".workbench.yaml") && both.stderr.contains("senpai.yaml"), "{}", both.stderr);
    assert_eq!((head(&repo), status(&repo)), before);
}

struct Checked {
    case: Case,
    check: PathBuf,
    config: PathBuf,
}

impl Checked {
    fn new(body: &str) -> Self {
        let case = Case::new();
        let check = case.tmp.path().join("check.sh");
        let config = case.tmp.path().join("global.yaml");
        write(&config, &format!("commit:\n  checks: ['{}']\n", s(&check)));
        let checked = Checked { case, check, config };
        checked.set(body);
        checked
    }

    fn set(&self, body: &str) {
        script(&self.check, &format!("#!/bin/bash\n{body}\n"));
    }

    fn client(&self, command: &str, extra: &[&str]) -> Run {
        let root = s(&self.case.root);
        let mut args = vec![command, "--criterion", "ship it", "--repo", &root];
        args.extend(extra);
        let mut command = senpai(args);
        command
            .env(REVIEWER_ENV, self.case.tmp.path().join("fake-reviewer"))
            .env(TIMEOUT_ENV, "60")
            .env("STUB_RESULT", APPROVE)
            .env(CONFIG_ENV, &self.config);
        run(&mut command)
    }
}

fn a_failed_commit_check_keeps_the_review_closed() {
    let checked = Checked::new("echo \"bad claim in $1\" >&2; exit 1");
    let root = &checked.case.root;

    let preflight = checked.client("preflight", &["--paths", "a.py"]);
    assert_eq!(preflight.code, EXIT_ERROR, "{}", preflight.stdout);
    assert!(preflight.stderr.contains("bad claim in a.py"), "{}", preflight.stderr);
    assert!(ledger(root).is_empty());

    let review = checked.client("review", &["--paths", "a.py"]);
    assert_eq!(review.code, EXIT_ERROR, "{}", review.stdout);
    assert!(review.stderr.contains("bad claim in a.py"), "{}", review.stderr);
    assert!(review.stderr.contains("the review did not open"), "{}", review.stderr);
    assert!(!review.stderr.contains("the approval still stands"), "{}", review.stderr);
    assert_eq!(last_state(root), json!("error"));

    checked.set("exit 0");
    assert_eq!(checked.client("preflight", &["--paths", "a.py"]).code, EXIT_OK);
    let approved = checked.client("review", &["--paths", "a.py"]);
    assert_eq!(approved.code, EXIT_OK, "{}", approved.stderr);
    assert_eq!(last_state(root), json!("approved"));
}

fn a_commit_check_that_edits_the_diff_keeps_the_review_closed() {
    let checked = Checked::new("echo formatted >> a.py");
    let review = checked.client("review", &[]);
    assert_eq!(review.code, EXIT_ERROR, "{}", review.stdout);
    assert!(review.stderr.contains("a commit check changed the files under review"), "{}", review.stderr);
    assert_eq!(last_state(&checked.case.root), json!("error"));
}

fn a_range_review_opens_without_commit_checks() {
    let checked = Checked::new("exit 1");
    let root = &checked.case.root;
    git(root, &["add", "a.py"]);
    git(root, &["commit", "-qm", "second"]);
    let url_file = checked.case.tmp.path().join("review-url.txt");
    let mut command = senpai(["review", "--criterion", "c", "--repo", &s(root), "--base", "HEAD~1"]);
    command
        .env(REVIEWER_ENV, "html")
        .env(NO_BROWSER_ENV, "1")
        .env(URL_FILE_ENV, &url_file)
        .env(TIMEOUT_ENV, "60")
        .env(CONFIG_ENV, &checked.config);
    let child = spawn(&mut command);
    let url = wait_for_line(&url_file, 15.0);
    let answer = post(&format!("{url}api/decision"), &json!({"decision": "approve", "annotations": []}));
    assert_eq!(answer.status, 204, "{}", answer.text());
    let result = finish(child, 30);
    assert_eq!(result.code, EXIT_OK, "{}", result.stderr);
}

fn a_failed_check_in_one_repository_keeps_the_review_of_all_closed() {
    let checked = Checked::new("case $SENPAI_REPO in */second) echo \"bad claim in $1\" >&2; exit 1 ;; esac");
    let second = make_repo(checked.case.tmp.path(), "second");
    write(&second.join("b.py"), "print('new')\n");
    let review = checked.client("review", &["--repo", &s(&second)]);
    assert_eq!(review.code, EXIT_ERROR, "{}", review.stdout);
    assert!(review.stderr.contains("bad claim in b.py"), "{}", review.stderr);
    assert_eq!(last_state(&checked.case.root), json!("error"));
    assert_eq!(last_state(&second), json!("error"));
}

fn a_commit_check_has_a_time_limit() {
    let checked = Checked::new("sleep 20");
    let started = Instant::now();
    let root = s(&checked.case.root);
    let mut command = senpai(["preflight", "--criterion", "c", "--repo", &root]);
    command.env(CONFIG_ENV, &checked.config).env("SENPAI_CHECK_TIMEOUT", "1");
    let preflight = run(&mut command);
    assert_eq!(preflight.code, EXIT_ERROR, "{}", preflight.stdout);
    assert!(preflight.stderr.contains("no result after 1 seconds"), "{}", preflight.stderr);
    assert!(started.elapsed() < Duration::from_secs(10));

    let mut command = senpai(["preflight", "--criterion", "c", "--repo", &root]);
    command.env(CONFIG_ENV, &checked.config).env("SENPAI_CHECK_TIMEOUT", "soon");
    let unclear = run(&mut command);
    assert_eq!(unclear.code, EXIT_ERROR, "{}", unclear.stdout);
    assert!(unclear.stderr.contains("SENPAI_CHECK_TIMEOUT"), "{}", unclear.stderr);
}

fn a_program_that_a_commit_check_leaves_behind_is_stopped() {
    let checked = Checked::new("sleep 20 & exit 0");
    let started = Instant::now();
    let preflight = checked.client("preflight", &[]);
    assert_eq!(preflight.code, EXIT_OK, "{}", preflight.stderr);
    assert!(started.elapsed() < Duration::from_secs(10));
}

fn ending_the_client_ends_its_commit_checks() {
    for signal in [libc::SIGTERM, libc::SIGINT] {
        let checked = Checked::new("");
        let started = checked.case.tmp.path().join("started");
        let survived = checked.case.tmp.path().join("survived");
        checked.set(&format!("echo yes > {}; sleep 2; touch {}", shell_quote(&s(&started)), shell_quote(&s(&survived))));
        let recovery = checked.case.tmp.path().join("recovery");
        let mut command = senpai([
            "review", "--criterion", "c", "--repo", &s(&checked.case.root), "--recovery-dir", &s(&recovery),
        ]);
        command
            .env(REVIEWER_ENV, checked.case.tmp.path().join("fake-reviewer"))
            .env("STUB_RESULT", APPROVE)
            .env(CONFIG_ENV, &checked.config);
        let child = spawn(&mut command);
        wait_for_line(&started, 15.0);
        // SAFETY: plain signal delivery to a child this test started.
        unsafe { libc::kill(child.id() as i32, signal) };
        let ended = finish(child, 10);
        assert_ne!(ended.code, EXIT_OK, "{}", ended.stdout);
        assert!(ended.stderr.contains("interrupted"), "{}", ended.stderr);
        assert_eq!(last_state(&checked.case.root), json!("error"));
        let state: Value = serde_json::from_str(&read(&recovery.join("state.json"))).expect("state.json");
        assert_eq!(state["state"], json!("error"));
        std::thread::sleep(Duration::from_millis(2300));
        assert!(!survived.exists());
    }
}
