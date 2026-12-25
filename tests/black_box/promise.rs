use std::path::{Path, PathBuf};
use std::process::{Child, Command};

use crate::support::*;

pub const TESTS: &[(&str, fn())] = &[
    ("a_page_that_showed_other_content_gives_no_approval", a_page_that_showed_other_content_gives_no_approval),
    ("a_document_page_that_showed_other_text_gives_no_approval", a_document_page_that_showed_other_text_gives_no_approval),
    ("a_reviewer_that_says_what_it_showed_must_be_right", a_reviewer_that_says_what_it_showed_must_be_right),
    ("the_page_shows_what_a_git_filter_stores", the_page_shows_what_a_git_filter_stores),
    ("a_file_mode_that_changes_while_git_stages_is_not_committed", a_file_mode_that_changes_while_git_stages_is_not_committed),
    ("content_that_is_there_only_while_git_stages_is_not_committed", content_that_is_there_only_while_git_stages_is_not_committed),
    ("a_filter_that_is_set_after_the_approval_stops_the_commit", a_filter_that_is_set_after_the_approval_stops_the_commit),
    ("a_filter_that_is_set_in_the_last_moment_stops_the_commit", a_filter_that_is_set_in_the_last_moment_stops_the_commit),
    ("a_commit_of_another_person_in_the_last_moment_stays", a_commit_of_another_person_in_the_last_moment_stays),
    ("an_index_that_changes_in_the_last_moment_is_not_committed", an_index_that_changes_in_the_last_moment_is_not_committed),
    ("half_a_ledger_line_does_not_hide_a_revoke", half_a_ledger_line_does_not_hide_a_revoke),
    ("a_ledger_that_cannot_be_read_or_written_grants_nothing", a_ledger_that_cannot_be_read_or_written_grants_nothing),
    ("a_kill_at_each_moment_never_gives_a_second_commit", a_kill_at_each_moment_never_gives_a_second_commit),
    ("a_kill_before_git_finishes_tells_what_to_do_next", a_kill_before_git_finishes_tells_what_to_do_next),
    ("two_commits_at_once_use_the_approval_once", two_commits_at_once_use_the_approval_once),
    ("a_revoke_stops_a_running_commit", a_revoke_stops_a_running_commit),
    ("a_revoke_that_is_too_late_says_so", a_revoke_that_is_too_late_says_so),
    ("nothing_of_a_killed_commit_opens_the_gate", nothing_of_a_killed_commit_opens_the_gate),
    ("the_decision_of_another_review_is_refused", the_decision_of_another_review_is_refused),
    ("a_git_error_after_the_commit_uses_the_approval", a_git_error_after_the_commit_uses_the_approval),
    ("a_merge_that_starts_after_the_approval_stops_the_commit", a_merge_that_starts_after_the_approval_stops_the_commit),
    ("every_hook_of_the_person_runs_as_with_plain_git", every_hook_of_the_person_runs_as_with_plain_git),
    ("a_hook_that_replaces_the_commit_is_reported", a_hook_that_replaces_the_commit_is_reported),
    ("a_refused_branch_update_of_the_person_keeps_the_approval", a_refused_branch_update_of_the_person_keeps_the_approval),
    ("commits_where_a_repository_is_unusual", commits_where_a_repository_is_unusual),
    ("a_new_file_can_be_staged_after_the_approval", a_new_file_can_be_staged_after_the_approval),
    ("a_review_and_a_status_write_nothing_into_the_repository", a_review_and_a_status_write_nothing_into_the_repository),
    ("a_repository_that_grows_keeps_the_approval", a_repository_that_grows_keeps_the_approval),
    ("the_page_shows_what_a_commit_stores_and_not_a_replacement", the_page_shows_what_a_commit_stores_and_not_a_replacement),
    ("commits_every_kind_of_merge", commits_every_kind_of_merge),
    ("whatever_another_program_stages_is_not_committed", whatever_another_program_stages_is_not_committed),
    ("a_partial_clone_asks_the_remote_for_no_new_file", a_partial_clone_asks_the_remote_for_no_new_file),
    ("a_submodule_commits_with_a_sparse_partial_clone_and_no_remote", a_submodule_commits_with_a_sparse_partial_clone_and_no_remote),
    ("a_submodule_and_its_repository_commit_together", a_submodule_and_its_repository_commit_together),
    ("a_submodule_with_another_commit_stops_its_repository", a_submodule_with_another_commit_stops_its_repository),
    ("a_folder_of_hooks_that_cannot_be_listed_stops_the_commit", a_folder_of_hooks_that_cannot_be_listed_stops_the_commit),
    ("a_hook_from_a_git_config_runs_as_with_plain_git", a_hook_from_a_git_config_runs_as_with_plain_git),
    ("a_filter_that_never_repeats_asks_for_git_add", a_filter_that_never_repeats_asks_for_git_add),
    ("a_review_that_no_commit_can_follow_does_not_open", a_review_that_no_commit_can_follow_does_not_open),
    ("a_revoke_finds_the_repository_by_each_of_its_names", a_revoke_finds_the_repository_by_each_of_its_names),
    ("a_merge_that_keeps_the_files_is_committed", a_merge_that_keeps_the_files_is_committed),
    ("an_approval_of_nothing_is_used_up_too", an_approval_of_nothing_is_used_up_too),
    ("a_change_that_git_stores_as_before_keeps_the_review_closed", a_change_that_git_stores_as_before_keeps_the_review_closed),
    ("a_file_that_is_gone_again_before_the_first_commit_keeps_the_review_closed", a_file_that_is_gone_again_before_the_first_commit_keeps_the_review_closed),
    ("a_repository_named_before_its_submodule_is_reported", a_repository_named_before_its_submodule_is_reported),
    ("a_folder_that_becomes_a_submodule_is_committed_as_one", a_folder_that_becomes_a_submodule_is_committed_as_one),
    ("a_deletion_that_the_page_shows_is_committed_though_the_file_is_still_there", a_deletion_that_the_page_shows_is_committed_though_the_file_is_still_there),
    ("a_submodule_that_leaves_its_repository_is_committed_alone", a_submodule_that_leaves_its_repository_is_committed_alone),
    ("a_merge_in_a_sparse_checkout_keeps_the_files_outside_it", a_merge_in_a_sparse_checkout_keeps_the_files_outside_it),
    ("the_same_content_can_be_approved_again_during_a_commit", the_same_content_can_be_approved_again_during_a_commit),
    ("a_head_outside_the_branches_has_the_last_check_too", a_head_outside_the_branches_has_the_last_check_too),
    ("git_packs_its_refs_after_a_commit", git_packs_its_refs_after_a_commit),
    ("an_index_that_another_program_holds_is_left_alone", an_index_that_another_program_holds_is_left_alone),
    ("a_name_with_separate_accents_is_committed_as_git_would", a_name_with_separate_accents_is_committed_as_git_would),
    ("a_scope_finds_a_name_with_its_accents_spelled_either_way", a_scope_finds_a_name_with_its_accents_spelled_either_way),
    ("a_conflict_outside_the_scope_keeps_the_review_closed", a_conflict_outside_the_scope_keeps_the_review_closed),
    ("a_part_of_a_merge_keeps_the_review_closed", a_part_of_a_merge_keeps_the_review_closed),
    ("a_file_that_is_only_touched_keeps_the_approval", a_file_that_is_only_touched_keeps_the_approval),
    ("a_file_that_changes_after_the_plan_gets_no_approval", a_file_that_changes_after_the_plan_gets_no_approval),
];

const FAKE_GIT: &str = r#"#!/bin/bash
sub=${3:-}
if [ "$sub" = "${WHEN:-none}" ] && [ ! -e "$AT/fired" ]; then
  if [ "${WHO:-}" != page ] || ps -o args= -p $PPID | grep -q html-review; then
    echo x >> "$AT/seen"
    if [ "$(wc -l < "$AT/seen")" -ge "${NTH:-1}" ]; then hit=1; : > "$AT/fired"; fi
  fi
fi
other() { env -u GIT_CONFIG_COUNT -u SENPAI_COMMIT_PLAN -u GIT_INDEX_FILE -u GIT_OBJECT_DIRECTORY -u GIT_ALTERNATE_OBJECT_DIRECTORIES WHEN= PATH="${PATH#*:}" bash "$1" $PPID >> "$AT/log" 2>&1; }
[ -n "${hit:-}" ] && [ -e "$AT/before" ] && other "$AT/before"
"$REAL_GIT" "$@"; code=$?
[ -n "${hit:-}" ] && [ -e "$AT/after" ] && other "$AT/after"
[ -n "${hit:-}" ] && [ -n "${FAIL:-}" ] && exit 1
exit $code
"#;

struct Shop {
    tmp: TempDir,
    root: PathBuf,
}

struct At<'a> {
    command: &'a str,
    nth: u32,
    before: &'a str,
    after: &'a str,
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn real_git() -> String {
    let found = Command::new("/bin/sh").args(["-c", "command -v git"]).output().expect("find git");
    String::from_utf8_lossy(&found.stdout).trim().to_string()
}

impl Shop {
    fn new() -> Self {
        let tmp = TempDir::new();
        let root = tmp.path().join("shop");
        write(&root.join("price"), "price 1\n");
        git(&root, &["init", "-q", "-b", "main", "."]);
        commit(&root, "start");
        write(&root.join("price"), "price 2\n");
        script(&tmp.path().join("bin/git"), FAKE_GIT);
        Shop { tmp, root }
    }

    fn command(&self, args: &[&str]) -> Command {
        let root = text(&self.root);
        let mut all = args.to_vec();
        all.extend(["--repo", &root]);
        let mut command = senpai(all);
        self.prepare(&mut command);
        command
    }

    fn prepare(&self, command: &mut Command) {
        let path = std::env::var("PATH").expect("PATH");
        command
            .env("PATH", format!("{}:{path}", text(&self.tmp.path().join("bin"))))
            .env("REAL_GIT", real_git())
            .env("AT", self.tmp.path())
            .env("TMPDIR", self.tmp.path())
            .env("SENPAI", binary())
            .env("SHOP", &self.root)
            .env(TIMEOUT_ENV, "60")
            .env_remove("WHEN");
    }

    fn act(&self, command: &mut Command, at: &At) {
        for name in ["fired", "seen", "log", "before", "after"] {
            let _ = std::fs::remove_file(self.tmp.path().join(name));
        }
        for (name, body) in [("before", at.before), ("after", at.after)] {
            if !body.is_empty() {
                write(&self.tmp.path().join(name), body);
            }
        }
        command.env("WHEN", at.command).env("NTH", at.nth.to_string());
    }

    fn did_act(&self) -> bool {
        self.tmp.path().join("fired").exists()
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.tmp.path().join("log")).unwrap_or_default()
    }

    fn open(&self, command: &mut Command) -> (Child, String) {
        let url_file = self.tmp.path().join("url");
        let _ = std::fs::remove_file(&url_file);
        let child = spawn(command.env(URL_FILE_ENV, &url_file));
        (child, wait_for_line(&url_file, 20.0))
    }

    fn review(&self, extra: &[&str]) {
        let mut args = vec!["review", "--criterion", "the price"];
        args.extend(extra);
        let (child, url) = self.open(&mut self.command(&args));
        approve(&url);
        let run = finish(child, 30);
        assert_eq!(run.code, EXIT_OK, "{}", run.stderr);
    }

    fn keeps_closed(&self, extra: &[&str], why: &str) {
        let mut args = vec!["review", "--criterion", "the price"];
        args.extend(extra);
        let result = run(self.command(&args).env(TIMEOUT_ENV, "2"));
        assert_eq!(result.code, EXIT_ERROR, "{}", result.stdout);
        assert!(result.stderr.contains(why), "{}", result.stderr);
    }

    fn commit(&self, at: Option<&At>) -> Run {
        let mut command = self.command(&["commit", "--message", "change"]);
        if let Some(at) = at {
            self.act(&mut command, at);
        }
        let result = run(&mut command);
        assert!(at.is_none() || self.did_act(), "the other program never acted");
        result
    }

    fn head(&self) -> String {
        git(&self.root, &["rev-parse", "HEAD"]).trim().into()
    }

    fn commits(&self) -> usize {
        git(&self.root, &["rev-list", "--count", "HEAD"]).trim().parse().expect("a count")
    }

    fn hook(&self, name: &str, body: &str) {
        script(&self.root.join(".git/hooks").join(name), &format!("#!/bin/bash\n{body}\n"));
    }

    fn refuses(&self, at: &At) -> Run {
        let before = self.head();
        let result = self.commit(Some(at));
        assert_ne!(result.code, EXIT_OK, "{}", result.stdout);
        assert_eq!(self.head(), before, "nothing is committed: {}{}", result.stdout, result.stderr);
        result
    }
}

fn approve(url: &str) {
    approve_at(&format!("{url}api/decision"));
}

fn approve_at(address: &str) {
    let answer = post(address, &json!({"decision": "approve", "annotations": []}));
    assert_eq!(answer.status, 204, "{}", answer.text());
}

fn at<'a>(command: &'a str, before: &'a str) -> At<'a> {
    At { command, nth: 1, before, after: "" }
}

fn reason(result: &Run) -> String {
    result.json()["reason"].as_str().expect("a reason").to_string()
}

fn a_page_that_showed_other_content_gives_no_approval() {
    let shop = Shop::new();
    let mut command = shop.command(&["review", "--criterion", "the price"]);
    shop.act(&mut command, &at("rev-parse", "echo 'price 9' > \"$SHOP/price\""));
    command.env("WHO", "page");
    let (child, url) = shop.open(&mut command);
    assert!(get(&format!("{url}api/review")).text().contains("price 9"));
    write(&shop.root.join("price"), "price 2\n");
    approve(&url);
    let result = finish(child, 30);
    assert_eq!(result.code, EXIT_ERROR, "{}", result.stdout);
    assert!(result.stderr.contains("the page showed other content"), "{}", result.stderr);
    assert_eq!(ledger(&shop.root).last().expect("an entry")["state"], json!("error"));
    assert_eq!(shop.commit(None).code, EXIT_NOT_APPROVED);
}

fn a_document_page_that_showed_other_text_gives_no_approval() {
    let shop = Shop::new();
    let plan = shop.tmp.path().join("plan.md");
    write(&plan, "price 2\n");
    let page = script(
        &shop.tmp.path().join("page"),
        &format!("#!/bin/bash\n(sleep 1; echo 'price 2' > {0}) &\necho 'price 9' > {0}\nexec {1} \"$@\"\n", shell_quote(&text(&plan)), reviewer_launcher()),
    );
    let mut command = senpai(["review-doc", "--criterion", "the plan", "--doc", &text(&plan)]);
    shop.prepare(&mut command);
    command.env(REVIEWER_ENV, &page);
    let (child, url) = shop.open(&mut command);
    assert!(get(&format!("{url}api/doc")).text().contains("price 9"));
    wait_for(10.0, "the old text", || (read(&plan) == "price 2\n").then_some(()));
    approve_at(&format!("{url}api/doc-decision"));
    let result = finish(child, 30);
    assert_eq!(result.code, EXIT_ERROR, "{}", result.stdout);
    assert!(result.stderr.contains("the page showed other text"), "{}", result.stderr);
    let verified = run(&mut senpai(["verify-doc", "--doc", &text(&plan)]));
    assert_eq!(verified.code, EXIT_NOT_APPROVED, "{}", verified.stdout);
}

fn a_reviewer_that_says_what_it_showed_must_be_right() {
    let shop = Shop::new();
    crate::fakes::install(shop.tmp.path(), "fake-reviewer", "reviewer", &[]);
    let review = |shown: &str| {
        let result = format!(r#"{{"version":"1","review_id":"__REVIEW_ID__","decision":"approve","annotations":[]{shown}}}"#);
        let mut command = shop.command(&["review", "--criterion", "c"]);
        command.env(REVIEWER_ENV, shop.tmp.path().join("fake-reviewer")).env("STUB_RESULT", result);
        run(&mut command)
    };
    let right = run(&mut shop.command(&["status"])).json()["fingerprint"].as_str().expect("a fingerprint").to_string();
    for (shown, code) in [
        (String::new(), EXIT_OK),
        (format!(r#","fingerprint":"{right}""#), EXIT_OK),
        (format!(r#","fingerprint":"{}""#, "0".repeat(64)), EXIT_ERROR),
        (r#","fingerprint":7"#.into(), EXIT_ERROR),
    ] {
        let result = review(&shown);
        assert_eq!(result.code, code, "{shown}: {}", result.stderr);
        if code == EXIT_OK {
            assert!(result.json().get("fingerprint").is_none(), "the result of the client stays as it was");
        }
    }
}

fn the_page_shows_what_a_git_filter_stores() {
    let shop = Shop::new();
    git(&shop.root, &["config", "filter.swap.clean", "sed s/secret/public/"]);
    write(&shop.root.join(".git/info/attributes"), "cups filter=swap\n");
    write(&shop.root.join("cups"), "secret cups\n");
    let (child, url) = shop.open(&mut shop.command(&["review", "--criterion", "c"]));
    let shown = get(&format!("{url}api/review")).text();
    assert!(shown.contains("public cups") && !shown.contains("secret cups"), "{shown}");
    approve(&url);
    assert_eq!(finish(child, 30).code, EXIT_OK);
    let result = shop.commit(None);
    assert_eq!(result.code, EXIT_OK, "{}", result.stderr);
    assert_eq!(git(&shop.root, &["show", "HEAD:cups"]), "public cups\n");
}

/// Call 1 of `update-index` builds the tree of the snapshot, call 2 stages.
fn a_file_mode_that_changes_while_git_stages_is_not_committed() {
    for nth in [1, 2] {
        let shop = Shop::new();
        shop.review(&[]);
        shop.refuses(&At { nth, ..at("update-index", "chmod +x \"$SHOP/price\"") });
    }
}

fn content_that_is_there_only_while_git_stages_is_not_committed() {
    for nth in [1, 2] {
        let shop = Shop::new();
        shop.review(&[]);
        shop.refuses(&At { command: "update-index", nth, before: "echo 'price 9' > \"$SHOP/price\"", after: "echo 'price 2' > \"$SHOP/price\"" });
        assert_eq!(git(&shop.root, &["diff", "--cached"]), "", "the index is as it was");
        assert_eq!(shop.commit(None).code, EXIT_OK, "the approval still stands");
        assert_eq!(git(&shop.root, &["show", "HEAD:price"]), "price 2\n");
    }
}

const SWAP: &str = "\"$REAL_GIT\" -C \"$SHOP\" config filter.swap.clean 'echo cups 9'; echo 'cups filter=swap' > \"$SHOP/.git/info/attributes\"";

fn a_filter_that_is_set_after_the_approval_stops_the_commit() {
    let shop = Shop::new();
    write(&shop.root.join("cups"), "cups 1\n");
    shop.review(&[]);
    git(&shop.root, &["config", "filter.swap.clean", "echo cups 9"]);
    write(&shop.root.join(".git/info/attributes"), "cups filter=swap\n");
    assert_eq!(shop.commit(None).code, EXIT_NOT_APPROVED);
    assert_eq!(shop.commits(), 1);
}

fn a_filter_that_is_set_in_the_last_moment_stops_the_commit() {
    let shop = Shop::new();
    write(&shop.root.join("cups"), "cups 1\n");
    shop.review(&[]);
    shop.refuses(&At { nth: 2, ..at("update-index", SWAP) });
}

fn a_commit_of_another_person_in_the_last_moment_stays() {
    let shop = Shop::new();
    shop.review(&[]);
    let other = "cd \"$SHOP\"; tree=$(printf '100644 blob %s\\tprice\\n' \"$(echo 'price 5' | \"$REAL_GIT\" hash-object -w --stdin)\" | \"$REAL_GIT\" mktree)\n\
                 \"$REAL_GIT\" update-ref HEAD \"$(\"$REAL_GIT\" commit-tree -p HEAD -m other \"$tree\")\"";
    let result = shop.commit(Some(&at("commit", other)));
    assert_eq!(result.code, EXIT_ERROR, "{}", result.stdout);
    assert!(result.stderr.contains("the branch moved"), "{}", result.stderr);
    assert_eq!((shop.commits(), git(&shop.root, &["show", "HEAD:price"])), (2, "price 5\n".into()));
}

fn an_index_that_changes_in_the_last_moment_is_not_committed() {
    let change = "\"$REAL_GIT\" -C \"$SHOP\" update-index --cacheinfo \"100644,$(echo 'price 9' | \"$REAL_GIT\" -C \"$SHOP\" hash-object -w --stdin),price\"";
    for has_gate in [false, true] {
        let shop = Shop::new();
        shop.review(&[]);
        if has_gate {
            shop.hook("pre-commit", &format!("exec {} gate", shell_quote(&text(&binary()))));
        }
        let result = shop.refuses(&at("commit", change));
        assert!(result.stderr.contains("nothing was committed"), "{}", result.stderr);
        assert_eq!(shop.commit(None).code, EXIT_OK, "the approval still stands");
    }
}

fn half_a_ledger_line_does_not_hide_a_revoke() {
    let shop = Shop::new();
    shop.review(&[]);
    let path = shop.root.join(".git").join(LEDGER_NAME);
    write(&path, &format!("{}{{\"producer\": \"task_rev", read(&path)));
    assert_eq!(run(&mut shop.command(&["revoke"])).code, EXIT_OK);
    assert_eq!(ledger(&shop.root).last().expect("an entry")["state"], json!("superseded"));
    assert_eq!(shop.commit(None).code, EXIT_NOT_APPROVED);
}

fn a_ledger_that_cannot_be_read_or_written_grants_nothing() {
    use std::os::unix::fs::PermissionsExt;
    for mode in [0o000, 0o400] {
        let shop = Shop::new();
        shop.review(&[]);
        let path = shop.root.join(".git").join(LEDGER_NAME);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).expect("chmod");
        assert_eq!(shop.commit(None).code, EXIT_ERROR);
        assert_eq!(shop.commits(), 1);
    }
}

fn a_kill_at_each_moment_never_gives_a_second_commit() {
    let up = "up() { ps -o ppid= -p $1 | tr -d ' '; }\n";
    // The parent of a hook is git, then the fake git, then senpai.
    let kill_all = format!("{up}git=$PPID; fake=$(up $git); kill -9 $(up $fake) $fake $git");
    let kill_senpai = format!("{up}git=$PPID; kill -9 $(up $(up $git))");
    let consumed_then_killed = format!("{up}[ \"$1\" = committed ] || exit 0\n{}", kill_all.replace(up, ""));
    for (name, body) in [
        ("pre-commit", &kill_all),
        ("pre-commit", &kill_senpai),
        ("commit-msg", &kill_senpai),
        ("reference-transaction", &consumed_then_killed),
        ("post-commit", &kill_all),
        ("post-commit", &kill_senpai),
    ] {
        let shop = Shop::new();
        shop.review(&[]);
        shop.hook(name, body);
        let start = shop.head();
        let killed = shop.commit(None);
        assert_ne!(killed.code, EXIT_OK, "{name}");
        std::fs::remove_file(shop.root.join(".git/hooks").join(name)).expect("remove the hook");
        std::thread::sleep(std::time::Duration::from_millis(600));
        let first = shop.head();
        let is_used = ledger(&shop.root).last().expect("an entry")["state"] == json!("consumed");
        assert!(is_used || first == start, "{name}: a commit without a used approval");
        git(&shop.root, &["reset", "-q", "--soft", &start]);
        let second = shop.commit(None);
        let made = usize::from(first != start) + usize::from(shop.head() != start);
        assert!(made <= 1, "{name}: {}{}", second.stdout, second.stderr);
        assert_eq!(second.code == EXIT_OK, !is_used, "{name}: {}{}", second.stdout, second.stderr);
    }
}

fn a_kill_before_git_finishes_tells_what_to_do_next() {
    let shop = Shop::new();
    shop.review(&[]);
    assert_eq!(shop.commit(None).code, EXIT_OK);
    git(&shop.root, &["reset", "-q", "--soft", "HEAD~1"]);
    let refused = shop.commit(None);
    assert_eq!(refused.code, EXIT_NOT_APPROVED);
    let words = reason(&refused);
    assert!(words.contains("not on this branch") && words.contains("run `senpai review` again"), "{words}");
    shop.review(&[]);
    assert_eq!(shop.commit(None).code, EXIT_OK);
    write(&shop.root.join("price"), "price 3\n");
    let words = reason(&shop.commit(None));
    assert!(words.contains("already used the approval"), "{words}");
}

fn two_commits_at_once_use_the_approval_once() {
    let shop = Shop::new();
    shop.review(&[]);
    let first = "\"$SENPAI\" commit --repo \"$SHOP\" --message first && \"$REAL_GIT\" -C \"$SHOP\" reset -q --soft HEAD~1";
    let result = shop.refuses(&at("commit", first));
    assert_eq!(result.code, EXIT_NOT_APPROVED, "{}", result.stderr);
    assert!(shop.log().contains("\"state\": \"consumed\""), "{}", shop.log());

    let shop = Shop::new();
    shop.review(&[]);
    let running: Vec<Child> = (0..4).map(|_| spawn(&mut shop.command(&["commit", "--message", "m"]))).collect();
    let done = running.into_iter().map(|child| finish(child, 60)).filter(|result| result.code == EXIT_OK).count();
    assert!(done <= 1);
    assert!(shop.commits() <= 2);
    assert_eq!(ledger(&shop.root).iter().filter(|entry| entry["state"] == json!("consumed")).count(), shop.commits() - 1);
}

fn a_revoke_stops_a_running_commit() {
    let shop = Shop::new();
    shop.review(&[]);
    let result = shop.refuses(&at("commit", "\"$SENPAI\" revoke --repo \"$SHOP\""));
    assert_eq!(result.code, EXIT_NOT_APPROVED, "{}", result.stderr);
    assert!(reason(&result).contains("'superseded'"), "{}", result.stdout);
    assert!(!shop.log().contains("too late"), "{}", shop.log());
}

fn a_revoke_that_is_too_late_says_so() {
    let shop = Shop::new();
    shop.review(&[]);
    assert_eq!(shop.commit(None).code, EXIT_OK);
    let revoked = run(&mut shop.command(&["revoke"]));
    assert_eq!(revoked.code, EXIT_OK);
    let words = reason(&revoked);
    assert!(words.contains("too late") && words.contains(&shop.head()), "{words}");
}

fn nothing_of_a_killed_commit_opens_the_gate() {
    let shop = Shop::new();
    shop.review(&[]);
    shop.hook("pre-commit", &format!("exec {} gate", shell_quote(&text(&binary()))));
    let mut command = shop.command(&["commit", "--message", "change"]);
    shop.act(&mut command, &at("commit", "kill -9 $1 $PPID"));
    let killed = run(&mut command);
    assert_ne!(killed.code, EXIT_OK);
    assert_eq!(run(&mut shop.command(&["revoke"])).code, EXIT_OK);
    let plain = |plan: Option<PathBuf>| {
        let mut command = Command::new("git");
        command.arg("-C").arg(&shop.root).args(["commit", "-qam", "by hand"]);
        isolate(&mut command);
        if let Some(plan) = plan {
            command.env("SENPAI_COMMIT_PLAN", plan);
        }
        run(&mut command).code
    };
    assert_eq!(plain(None), 1);
    let left = std::fs::read_dir(shop.tmp.path()).expect("read the folder").flatten().map(|file| file.path());
    let left = left.into_iter().find(|path| text(path).contains("senpai-commit-")).expect("the folder of the killed commit");
    assert_eq!(plain(Some(left)), 1, "its plan allows nothing after a revoke");
    assert_eq!(shop.commits(), 1);
}

fn the_decision_of_another_review_is_refused() {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::fs::PermissionsExt;
    let shop = Shop::new();
    let home = shop.tmp.path().join("s");
    std::fs::create_dir(&home).expect("a home");
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)).expect("chmod");
    let socket = std::os::unix::net::UnixListener::bind(home.join("senpai.sock")).expect("a socket");
    std::thread::spawn(move || {
        for mut stream in socket.incoming().flatten() {
            let mut line = String::new();
            let _ = BufReader::new(stream.try_clone().expect("clone")).read_line(&mut line);
            if serde_json::from_str::<Value>(&line).is_ok_and(|message| message["op"] == "submit") {
                let _ = writeln!(stream, "{}", json!({"url": "http://127.0.0.1/none/", "inbox": "http://127.0.0.1/none/", "id": 1}));
                let result = json!({"version": "1", "review_id": "of-another-review", "decision": "approve", "annotations": []});
                let _ = writeln!(stream, "{}", json!({"result": result}));
            }
        }
    });
    let mut command = shop.command(&["review", "--criterion", "c"]);
    let result = run(command.env(INBOX_ENV, "1").env(HOME_ENV, &home));
    assert_eq!(result.code, EXIT_ERROR, "{}", result.stdout);
    assert!(result.stderr.contains("the decision of another review"), "{}", result.stderr);
    assert_eq!(shop.commit(None).code, EXIT_NOT_APPROVED);
}

fn a_git_error_after_the_commit_uses_the_approval() {
    let shop = Shop::new();
    shop.review(&[]);
    let mut command = shop.command(&["commit", "--message", "change"]);
    shop.act(&mut command, &at("commit", ""));
    let result = run(command.env("FAIL", "1"));
    assert_eq!(result.code, EXIT_ERROR, "{}", result.stdout);
    assert!(result.stderr.contains("is made and is as approved"), "{}", result.stderr);
    assert_eq!(shop.commits(), 2);
    git(&shop.root, &["reset", "-q", "--soft", "HEAD~1"]);
    assert_eq!(shop.commit(None).code, EXIT_NOT_APPROVED);
}

fn a_merge_that_starts_after_the_approval_stops_the_commit() {
    let merge = "\"$REAL_GIT\" -C \"$SHOP\" rev-parse other > \"$SHOP/.git/MERGE_HEAD\"";
    for is_late in [false, true] {
        let shop = Shop::new();
        git(&shop.root, &["stash", "push", "-q", "-m", "in this private repository"]);
        git(&shop.root, &["checkout", "-q", "-b", "other"]);
        git(&shop.root, &["commit", "-q", "--allow-empty", "-m", "other"]);
        git(&shop.root, &["checkout", "-q", "main"]);
        git(&shop.root, &["stash", "pop", "-q"]);
        shop.review(&[]);
        if is_late {
            let result = shop.refuses(&at("commit", merge));
            assert!(result.stderr.contains("a merge started"), "{}", result.stderr);
        } else {
            git(&shop.root, &["merge", "-q", "-s", "ours", "--no-commit", "other"]);
            assert_eq!(shop.commit(None).code, EXIT_NOT_APPROVED);
        }
        assert_eq!(shop.commits(), 1);
    }
}

fn every_hook_of_the_person_runs_as_with_plain_git() {
    let shop = Shop::new();
    git(&shop.root, &["config", "core.hooksPath", "my hooks"]);
    write(&shop.root.join(".git/info/exclude"), "my hooks\n");
    let log = shop.tmp.path().join("hooks.log");
    let hooks = shop.root.join("my hooks");
    let note = format!(
        "echo \"$(basename \"$0\") $(git config core.hooksPath) $(git symbolic-ref --short HEAD) ${{GIT_CONFIG_COUNT:-none}} ${{1##*/}}\" >> {}\n",
        shell_quote(&text(&log))
    );
    for name in ["pre-commit", "prepare-commit-msg", "commit-msg", "post-commit", "reference-transaction"] {
        script(&hooks.join(name), &format!("#!/bin/bash\n{note}"));
    }
    script(&hooks.join("commit-msg"), &format!("{note}echo 'Shop-Id: 7' >> \"$1\"\n"));
    script(&hooks.join("not-started.sample"), "exit 1\n");
    shop.review(&[]);
    let _ = std::fs::remove_file(&log);
    let result = shop.commit(None);
    assert_eq!(result.code, EXIT_OK, "{}", result.stderr);
    assert_eq!(git(&shop.root, &["log", "-1", "--format=%B"]).trim(), "change\nShop-Id: 7");
    let by_senpai = read(&log);
    for line in [
        "pre-commit my hooks main none ",
        "prepare-commit-msg my hooks main none COMMIT_EDITMSG",
        "commit-msg my hooks main none COMMIT_EDITMSG",
        "reference-transaction my hooks main none prepared",
        "reference-transaction my hooks main none committed",
        "post-commit my hooks main none ",
    ] {
        assert!(by_senpai.lines().any(|found| found == line), "{line}: {by_senpai}");
    }
    std::fs::remove_file(&log).expect("remove the log");
    git(&shop.root, &["commit", "-q", "--allow-empty", "-m", "change"]);
    assert_eq!(by_senpai, read(&log), "the same calls in the same order");
}

fn a_hook_that_replaces_the_commit_is_reported() {
    let shop = Shop::new();
    shop.review(&[]);
    shop.hook("post-commit", "[ -e \"$AT/amended\" ] && exit; : > \"$AT/amended\"; echo 9 > \"$SHOP/price\"; git commit -q --amend -am other");
    let result = shop.commit(None);
    assert_eq!(result.code, EXIT_ERROR, "{}", result.stdout);
    assert!(result.stderr.contains("differs from the approved state"), "{}", result.stderr);

    let shop = Shop::new();
    shop.review(&[]);
    shop.hook("post-commit", "[ -e \"$AT/more\" ] && exit; : > \"$AT/more\"; git commit -q --allow-empty -m more");
    let result = shop.commit(None);
    assert_eq!(result.code, EXIT_OK, "a commit on top leaves ours as it is: {}", result.stderr);
}

fn a_refused_branch_update_of_the_person_keeps_the_approval() {
    let shop = Shop::new();
    shop.review(&[]);
    shop.hook("reference-transaction", "echo 'branch is closed' >&2; [ \"$1\" != prepared ]");
    let result = shop.commit(None);
    assert_eq!(result.code, EXIT_ERROR, "{}", result.stdout);
    assert!(result.stderr.contains("branch is closed"), "{}", result.stderr);
    shop.hook("reference-transaction", "exit 0");
    assert_eq!(shop.commit(None).code, EXIT_OK);
}

fn commits_where_a_repository_is_unusual() {
    let check = |shop: &Shop, extra: &[&str], paths: &str| {
        shop.review(extra);
        let result = shop.commit(None);
        assert_eq!(result.code, EXIT_OK, "{}{}", result.stdout, result.stderr);
        assert_eq!(git(&shop.root, &["show", "-m", "--first-parent", "--name-only", "--format=", "HEAD"]), paths);
    };

    let detached = Shop::new();
    git(&detached.root, &["checkout", "-q", "--detach"]);
    check(&detached, &[], "price\n");

    let mut unborn = Shop::new();
    unborn.root = unborn.tmp.path().join("new shop");
    write(&unborn.root.join("cups"), "cups\n");
    write(&unborn.root.join("later"), "later\n");
    git(&unborn.root, &["init", "-q", "."]);
    git(&unborn.root, &["add", "later"]);
    let scoped = unborn.command(&["status", "--paths", "cups"]).output().expect("status");
    assert_eq!(scoped.status.code(), Some(EXIT_NOT_APPROVED), "{}", String::from_utf8_lossy(&scoped.stderr));
    unborn.review(&["--paths", "cups"]);
    git(&unborn.root, &["rm", "-q", "--cached", "later"]);
    let result = unborn.commit(None);
    assert_eq!(result.code, EXIT_OK, "the approval never held the other staged file: {}{}", result.stdout, result.stderr);

    let split = Shop::new();
    git(&split.root, &["config", "core.splitIndex", "true"]);
    git(&split.root, &["update-index", "--split-index"]);
    check(&split, &[], "price\n");

    let submodule = Shop::new();
    let part = make_repo(submodule.tmp.path(), "part");
    git(&submodule.root, &["-c", "protocol.file.allow=always", "submodule", "add", "-q", &text(&part), "part"]);
    commit(&submodule.root, "part");
    write(&submodule.root.join("part/a.py"), "changed\n");
    let shown = submodule.command(&["status"]).output().expect("status");
    assert_eq!(shown.status.code(), Some(EXIT_NOT_APPROVED), "{}", String::from_utf8_lossy(&shown.stderr));
    commit(&submodule.root.join("part"), "in the part");
    check(&submodule, &[], "part\n");

    let mut linked = Shop::new();
    let tree = linked.tmp.path().join("linked");
    git(&linked.root, &["worktree", "add", "-q", "-b", "side", &text(&tree)]);
    linked.root = tree;
    write(&linked.root.join("price"), "price 3\n");
    check(&linked, &[], "price\n");

    let nested = Shop::new();
    make_repo(&nested.root, "inside");
    check(&nested, &[], "price\n");

    let mut two_lines = Shop::new();
    let named = two_lines.tmp.path().join("two\nlines");
    std::fs::rename(&two_lines.root, &named).expect("rename");
    two_lines.root = named;
    check(&two_lines, &[], "price\n");

    let no_temporary = Shop::new();
    let mut status = no_temporary.command(&["status"]);
    assert_eq!(run(status.env("TMPDIR", "/none/of/it")).code, EXIT_NOT_APPROVED);

    let converted = Shop::new();
    write(&converted.root.join(".gitattributes"), "* text=auto\n");
    commit(&converted.root, "attributes");
    std::fs::remove_file(converted.root.join(".gitattributes")).expect("remove");
    write(&converted.root.join("cups"), "1\r\n");
    check(&converted, &["--paths", "cups"], "cups\n");
    assert_eq!(git(&converted.root, &["show", "HEAD:cups"]), "1\n");

    // The new file sorts before the attributes that go away.
    let unconverted = Shop::new();
    git(&unconverted.root, &["checkout", "-q", "--", "price"]);
    write(&unconverted.root.join(".gitattributes"), "* text=auto\n");
    commit(&unconverted.root, "attributes");
    std::fs::remove_file(unconverted.root.join(".gitattributes")).expect("remove");
    write(&unconverted.root.join("+page"), "1\r\n");
    check(&unconverted, &[], "+page\n.gitattributes\n");
    assert_eq!(git(&unconverted.root, &["show", "HEAD:+page"]), "1\r\n");

    // Git reads the attributes in the index when those on the disk are a link.
    for is_new in [true, false] {
        let linked = Shop::new();
        git(&linked.root, &["checkout", "-q", "--", "price"]);
        write(&linked.root.join("rules"), "* text=auto\n");
        if !is_new {
            write(&linked.root.join(".gitattributes"), "* text=auto\n");
        }
        commit(&linked.root, "attributes");
        let _ = std::fs::remove_file(linked.root.join(".gitattributes"));
        std::os::unix::fs::symlink("rules", linked.root.join(".gitattributes")).expect("a link");
        write(&linked.root.join("+page"), "1\r\n");
        check(&linked, &[], "+page\n.gitattributes\n");
    }

    let mut names = [".gitattributes", "cups"].map(|name| (name, false)).to_vec();
    names.push(("cups", true));
    for (name, is_staged) in names {
        let folder = Shop::new();
        std::fs::remove_file(folder.root.join("price")).expect("remove");
        write(&folder.root.join("price").join(name), "* text=auto\n");
        if is_staged {
            git(&folder.root, &["add", "-A"]);
        }
        check(&folder, &[], &format!("price\nprice/{name}\n"));
        std::fs::remove_dir_all(folder.root.join("price")).expect("remove");
        write(&folder.root.join("price"), "price 3\n");
        check(&folder, &[], &format!("price\nprice/{name}\n"));
    }

    let folder = Shop::new();
    std::fs::remove_file(folder.root.join("price")).expect("remove");
    write(&folder.root.join("price/cups"), "1\n");
    check(&folder, &[], "price\nprice/cups\n");

    for format in ["sha1", "sha256"] {
        let mut link = Shop::new();
        link.root = link.tmp.path().join(format);
        write(&link.root.join("price"), "price 1\n");
        write(&link.root.join("old/cups"), "cups\n");
        git(&link.root, &["init", "-q", "--object-format", format, "."]);
        commit(&link.root, "start");
        std::os::unix::fs::symlink("price", link.root.join("same")).expect("a link");
        check(&link, &[], "same\n");
        std::fs::rename(link.root.join("old"), link.tmp.path().join("moved")).expect("move a folder");
        std::os::unix::fs::symlink("../moved", link.root.join("old")).expect("a link");
        check(&link, &[], "old\nold/cups\n");
    }
}

fn a_new_file_can_be_staged_after_the_approval() {
    let shop = Shop::new();
    git(&shop.root, &["checkout", "-q", "--", "price"]);
    write(&shop.root.join("cups"), "cups 1\n");
    shop.review(&["--paths", "cups"]);
    write(&shop.root.join("other"), "not reviewed\n");
    let result = shop.commit(None);
    assert_eq!(result.code, EXIT_OK, "{}{}", result.stdout, result.stderr);
    assert_eq!(git(&shop.root, &["status", "--porcelain"]), "?? other\n");
}

fn a_review_and_a_status_write_nothing_into_the_repository() {
    let shop = Shop::new();
    write(&shop.root.join("cups"), "cups 1\n");
    let objects = || git(&shop.root, &["count-objects"]);
    let before = (objects(), git(&shop.root, &["diff", "--cached"]));
    shop.review(&[]);
    assert_eq!(run(&mut shop.command(&["verify"])).code, EXIT_OK);
    assert_eq!((objects(), git(&shop.root, &["diff", "--cached"])), before);
}

fn a_repository_that_grows_keeps_the_approval() {
    let shop = Shop::new();
    shop.review(&[]);
    // Git takes the length of a short id from the setting or from the number of objects.
    git(&shop.root, &["config", "core.abbrev", "12"]);
    assert_eq!(shop.commit(None).code, EXIT_OK);
}

fn the_page_shows_what_a_commit_stores_and_not_a_replacement() {
    let shop = Shop::new();
    write(&shop.root.join("run"), "echo hello\n");
    let harmless = git(&shop.root, &["hash-object", "-w", "run"]);
    write(&shop.root.join("run"), "remove all\n");
    let stored = git(&shop.root, &["hash-object", "-w", "run"]);
    git(&shop.root, &["replace", stored.trim(), harmless.trim()]);
    git(&shop.root, &["add", "run"]);
    let (child, url) = shop.open(&mut shop.command(&["review", "--criterion", "c"]));
    let shown = get(&format!("{url}api/review")).text();
    assert!(shown.contains("remove all") && !shown.contains("echo hello"), "{shown}");
    approve(&url);
    assert_eq!(finish(child, 30).code, EXIT_OK);
    assert_eq!(shop.commit(None).code, EXIT_OK);
}

fn commits_every_kind_of_merge() {
    let start = || {
        let shop = Shop::new();
        git(&shop.root, &["checkout", "-q", "--", "price"]);
        for name in ["cups", "bowls"] {
            git(&shop.root, &["checkout", "-q", "-b", name, "main"]);
            write(&shop.root.join(name), name);
            commit(&shop.root, name);
        }
        git(&shop.root, &["checkout", "-q", "main"]);
        git(&shop.root, &["tag", "-a", "-m", "v1", "v1", "cups"]);
        shop
    };
    let id = |shop: &Shop, name: &str| git(&shop.root, &["rev-parse", &format!("{name}^{{commit}}")]).trim().to_string();
    for (merge, parents) in [
        (&["--no-ff", "v1"][..], &["main", "cups"][..]),
        (&["cups", "bowls"], &["cups", "bowls"]),
    ] {
        let shop = start();
        let parents: Vec<String> = parents.iter().map(|name| id(&shop, name)).collect();
        git(&shop.root, &[&["merge", "-q", "--no-commit"], merge].concat());
        shop.review(&[]);
        let result = shop.commit(None);
        assert_eq!(result.code, EXIT_OK, "{merge:?}: {}{}", result.stdout, result.stderr);
        assert_eq!(git(&shop.root, &["log", "-1", "--format=%P"]).trim(), parents.join(" "));
    }
}

fn a_partial_clone_asks_the_remote_for_no_new_file() {
    let mut shop = Shop::new();
    git(&shop.root, &["config", "uploadpack.allowFilter", "true"]);
    let clone = shop.tmp.path().join("clone");
    git(&shop.root, &["clone", "-q", "--filter=blob:none", &format!("file://{}", text(&shop.root)), &text(&clone)]);
    shop.root = clone;
    git(&shop.root, &["config", "core.autocrlf", "true"]);
    write(&shop.root.join("cups"), "cups\r\n");
    let trace = shop.tmp.path().join("trace");
    let result = run(shop.command(&["status"]).env("GIT_TRACE", &trace));
    assert_eq!(result.code, EXIT_NOT_APPROVED, "{}", result.stderr);
    let trace = read(&trace);
    assert!(trace.contains("cat-file blob") && !trace.contains("fetch"), "{trace}");
}

fn a_submodule_commits_with_a_sparse_partial_clone_and_no_remote() {
    let mut shop = shop_with_a_part();
    let origin = shop.root.clone();
    write(&origin.join("in/cups"), "cups 1\n");
    git(&origin, &["add", "in"]);
    git(&origin, &["commit", "-qm", "cups"]);
    git(&origin, &["config", "uploadpack.allowFilter", "true"]);
    shop.root = shop.tmp.path().join("clone");
    git(&origin, &["clone", "-q", "--no-checkout", "--filter=blob:none", &format!("file://{}", text(&origin)), &text(&shop.root)]);
    git(&shop.root, &["sparse-checkout", "set", "--no-cone", "/in/", "/.gitmodules", "/part"]);
    git(&shop.root, &["checkout", "-q", "main"]);
    git(&shop.root, &["-c", "protocol.file.allow=always", "submodule", "--quiet", "update", "--init"]);
    std::fs::rename(&origin, shop.tmp.path().join("gone")).expect("take the remote away");
    write(&shop.root.join("part/a.py"), "changed\n");
    write(&shop.root.join("in/cups"), "cups 2\n");
    review_with_its_part(&shop);
    let result = shop.commit(None);
    assert_eq!(result.code, EXIT_OK, "{}{}", result.stdout, result.stderr);
}

fn shop_with_a_part() -> Shop {
    let shop = Shop::new();
    git(&shop.root, &["checkout", "-q", "--", "price"]);
    let part = make_repo(shop.tmp.path(), "part");
    git(&shop.root, &["-c", "protocol.file.allow=always", "submodule", "add", "-q", &text(&part), "part"]);
    commit(&shop.root, "part");
    write(&shop.root.join("part/a.py"), "changed\n");
    shop
}

fn review_with_its_part(shop: &Shop) {
    let mut command = senpai(["review", "--criterion", "c", "--repo", &text(&shop.root.join("part")), "--repo", &text(&shop.root)]);
    shop.prepare(&mut command);
    let (child, url) = shop.open(&mut command);
    approve(&url);
    let result = finish(child, 30);
    assert_eq!(result.code, EXIT_OK, "{}", result.stderr);
}

fn whatever_another_program_stages_is_not_committed() {
    let other = "cd \"$SHOP\"; echo 'price 9' > price; echo 'cups 9' > cups; \"$REAL_GIT\" add price cups";
    let with_part = || {
        let shop = shop_with_a_part();
        write(&shop.root.join("price"), "price 2\n");
        review_with_its_part(&shop);
        shop
    };
    let alone = || {
        let shop = Shop::new();
        shop.review(&[]);
        shop
    };
    for (start, command, calls) in [
        (&alone as &dyn Fn() -> Shop, "write-tree", 2),
        (&alone, "update-index", 2),
        (&with_part, "write-tree", 5),
        (&with_part, "update-index", 6),
    ] {
        for nth in 1..=calls {
            let shop = start();
            let mut commit = shop.command(&["commit", "--message", "change"]);
            shop.act(&mut commit, &At { nth, ..at(command, other) });
            let result = run(&mut commit);
            assert!(shop.did_act(), "{command} has no call {nth}");
            assert_eq!(git(&shop.root, &["ls-tree", "HEAD", "cups"]), "", "{command} {nth}");
            let price = if result.code == EXIT_OK { "price 2\n" } else { "price 1\n" };
            assert_eq!(git(&shop.root, &["show", "HEAD:price"]), price, "{command} {nth}: {}", result.stderr);
        }
    }
}

fn a_submodule_and_its_repository_commit_together() {
    let shop = shop_with_a_part();
    let part = shop.root.join("part");
    review_with_its_part(&shop);
    let result = shop.commit(None);
    assert_eq!(result.code, EXIT_OK, "{}{}", result.stdout, result.stderr);
    assert_eq!(git(&shop.root, &["rev-parse", "HEAD:part"]), git(&part, &["rev-parse", "HEAD"]));
    assert_eq!(git(&shop.root, &["status", "--porcelain"]), "");
}

fn a_submodule_with_another_commit_stops_its_repository() {
    let shop = shop_with_a_part();
    commit(&shop.root.join("part"), "approved");
    shop.review(&[]);
    shop.refuses(&At { nth: 2, ..at("update-index", "cd \"$SHOP/part\" && \"$REAL_GIT\" commit -q --allow-empty -m other") });
}

fn a_folder_of_hooks_that_cannot_be_listed_stops_the_commit() {
    use std::os::unix::fs::PermissionsExt;
    let shop = Shop::new();
    shop.review(&[]);
    shop.hook("pre-commit", "exit 1");
    let hooks = shop.root.join(".git/hooks");
    std::fs::set_permissions(&hooks, std::fs::Permissions::from_mode(0o111)).expect("chmod");
    let result = shop.commit(None);
    std::fs::set_permissions(&hooks, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    assert_eq!((result.code, shop.commits()), (EXIT_ERROR, 1), "{}", result.stdout);
}

fn a_hook_from_a_git_config_runs_as_with_plain_git() {
    let shop = Shop::new();
    let other = make_repo(shop.tmp.path(), "other");
    let log = shop.tmp.path().join("log of hooks");
    for (name, event, command) in [
        ("mark", "post-commit", "git branch -f mark HEAD~1".to_string()),
        ("other", "pre-commit", format!("env -u GIT_INDEX_FILE -u GIT_DIR git -C {} commit -q --allow-empty -m other", shell_quote(&text(&other)))),
        ("words", "commit-msg", format!("printf '%s %s\\n' \"${{GIT_CONFIG_COUNT:-none}}\" \"$(git config core.hooksPath || echo none)\" >> {}; basename", shell_quote(&text(&log)))),
    ] {
        git(&shop.root, &["config", &format!("hook.{name}.event"), event]);
        git(&shop.root, &["config", &format!("hook.{name}.command"), &command]);
    }
    git(&shop.root, &["commit", "-q", "--allow-empty", "-m", "by plain git"]);
    let Ok(by_git) = std::fs::read_to_string(&log) else {
        // Git before 2.54 has no hooks in its config.
        return;
    };
    shop.review(&[]);
    let result = shop.commit(None);
    assert_eq!(result.code, EXIT_OK, "{}{}", result.stdout, result.stderr);
    assert_eq!(read(&log), by_git.repeat(2));
    assert_eq!(git(&shop.root, &["rev-parse", "mark"]), git(&shop.root, &["rev-parse", "HEAD~1"]));
    assert_eq!(git(&other, &["rev-list", "--count", "HEAD"]).trim(), "3");
}

fn a_filter_that_never_repeats_asks_for_git_add() {
    let shop = Shop::new();
    git(&shop.root, &["checkout", "-q", "--", "price"]);
    git(&shop.root, &["config", "filter.lock.clean", "cat; echo $$-$RANDOM"]);
    write(&shop.root.join(".git/info/attributes"), "key filter=lock\n");
    write(&shop.root.join("key"), "a key\n");
    let refused = run(&mut shop.command(&["review", "--criterion", "c"]));
    assert_eq!(refused.code, EXIT_ERROR);
    assert!(refused.stderr.contains("run `git add` for it first"), "{}", refused.stderr);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    git(&shop.root, &["add", "key"]);
    shop.review(&[]);
    let result = shop.commit(None);
    assert_eq!(result.code, EXIT_OK, "{}{}", result.stdout, result.stderr);
}

fn a_review_that_no_commit_can_follow_does_not_open() {
    let shop = Shop::new();
    git(&shop.root, &["checkout", "-q", "--", "price"]);
    write(&shop.root.join("cups"), "cups\n");
    git(&shop.root, &["config", "core.autocrlf", "true"]);
    git(&shop.root, &["config", "core.safecrlf", "true"]);
    for command in ["preflight", "review"] {
        let refused = run(&mut shop.command(&[command, "--criterion", "c"]));
        assert_eq!(refused.code, EXIT_ERROR, "{}", refused.stdout);
        assert!(refused.stderr.contains("cannot be committed as it is"), "{}", refused.stderr);
    }
}

fn a_revoke_finds_the_repository_by_each_of_its_names() {
    let shop = Shop::new();
    let other_name = shop.tmp.path().join("SHOP");
    if !other_name.exists() {
        return;
    }
    shop.review(&[]);
    assert_eq!(run(&mut senpai(["revoke", "--repo", &text(&other_name)])).code, EXIT_OK);
    assert_eq!(shop.commit(None).code, EXIT_NOT_APPROVED);
}

fn shop_with_a_merge_that_keeps_the_files() -> Shop {
    let shop = Shop::new();
    git(&shop.root, &["checkout", "-q", "--", "price"]);
    git(&shop.root, &["checkout", "-q", "-b", "other"]);
    write(&shop.root.join("price"), "price 5\n");
    commit(&shop.root, "other");
    git(&shop.root, &["checkout", "-q", "main"]);
    git(&shop.root, &["merge", "-q", "-s", "ours", "--no-commit", "other"]);
    shop
}

fn a_merge_that_keeps_the_files_is_committed() {
    let shop = shop_with_a_merge_that_keeps_the_files();
    let parents = git(&shop.root, &["rev-parse", "main", "other"]);
    shop.review(&[]);
    let result = shop.commit(None);
    assert_eq!(result.code, EXIT_OK, "{}", result.stderr);
    assert_eq!(result.json()["commits"][0]["commit"], json!(shop.head()));
    assert_eq!(git(&shop.root, &["rev-parse", "HEAD^1", "HEAD^2"]), parents);
    assert_eq!(ledger(&shop.root).last().expect("an entry")["state"], json!("consumed"));
    assert!(!shop.root.join(".git/MERGE_HEAD").exists());

    let shop = shop_with_a_merge_that_keeps_the_files();
    let beside = make_repo(shop.tmp.path(), "beside");
    write(&beside.join("a.py"), "changed\n");
    let mut command = senpai(["review", "--criterion", "c", "--repo", &text(&beside), "--repo", &text(&shop.root)]);
    shop.prepare(&mut command);
    let (child, url) = shop.open(&mut command);
    approve(&url);
    assert_eq!(finish(child, 30).code, EXIT_OK);
    let result = shop.commit(None);
    assert_eq!(result.code, EXIT_OK, "{}", result.stderr);
    assert_eq!(result.json()["commits"].as_array().map(Vec::len), Some(2), "{}", result.stdout);
    assert!(!shop.root.join(".git/MERGE_HEAD").exists());
}

fn an_approval_of_nothing_is_used_up_too() {
    let shop = Shop::new();
    git(&shop.root, &["checkout", "-q", "--", "price"]);
    shop.review(&[]);
    let result = shop.commit(None);
    assert_eq!((result.code, &result.json()["commits"]), (EXIT_OK, &json!([])), "{}", result.stderr);
    assert_eq!(ledger(&shop.root).last().expect("an entry")["state"], json!("consumed"));
    assert_eq!(shop.commit(None).code, EXIT_NOT_APPROVED);
}

fn a_change_that_git_stores_as_before_keeps_the_review_closed() {
    let shop = Shop::new();
    git(&shop.root, &["add", "price"]);
    write(&shop.root.join("price"), "price 1\n");
    let beside = make_repo(shop.tmp.path(), "beside");
    write(&beside.join("a.py"), "changed\n");
    for more in [&[][..], &["--repo", &text(&beside)]] {
        shop.keeps_closed(more, "`git add` for that file");
    }
    git(&shop.root, &["add", "price"]);
    shop.review(&[]);
    let inside = make_repo(&shop.root, "inside");
    write(&inside.join("a.py"), "changed\n");
    shop.keeps_closed(&[], "review it with --repo");
}

fn a_file_that_is_gone_again_before_the_first_commit_keeps_the_review_closed() {
    let mut shop = Shop::new();
    shop.root = shop.tmp.path().join("new shop");
    write(&shop.root.join("price"), "price 1\n");
    git(&shop.root, &["init", "-q", "."]);
    git(&shop.root, &["add", "price"]);
    std::fs::remove_file(shop.root.join("price")).expect("remove");
    shop.keeps_closed(&[], "nothing would be committed");

    let shop = Shop::new();
    git(&shop.root, &["checkout", "-q", "price"]);
    git(&shop.root, &["mv", "price", "cost"]);
    std::fs::remove_file(shop.root.join("cost")).expect("remove");
    shop.keeps_closed(&["--paths", "cost"], "name the old one in --paths too");
    shop.review(&["--paths", "cost,price"]);
    let result = shop.commit(None);
    assert_eq!(result.code, EXIT_OK, "{}", result.stderr);
}

fn a_repository_named_before_its_submodule_is_reported() {
    for has_own_change in [true, false] {
        let shop = Shop::new();
        git(&shop.root, &["checkout", "-q", "--", "price"]);
        let part = make_repo(&shop.root, "part");
        git(&shop.root, &["add", "part"]);
        git(&shop.root, &["commit", "-q", "-m", "part"]);
        write(&part.join("a.py"), "changed\n");
        if has_own_change {
            write(&shop.root.join("price"), "price 2\n");
        }
        let mut command = senpai(["review", "--criterion", "c", "--repo", &text(&shop.root), "--repo", &text(&part)]);
        shop.prepare(&mut command);
        let (child, url) = shop.open(&mut command);
        approve(&url);
        assert_eq!(finish(child, 30).code, EXIT_OK);
        let before = shop.head();
        let result = shop.commit(None);
        assert_eq!(result.code, EXIT_ERROR, "{}", result.stdout);
        assert!(result.stderr.contains("name part before"), "{}", result.stderr);
        assert_eq!((shop.head(), git(&part, &["rev-list", "--count", "HEAD"])), (before, "1\n".into()));
    }
}

fn a_deletion_that_the_page_shows_is_committed_though_the_file_is_still_there() {
    let shop = || {
        let shop = Shop::new();
        git(&shop.root, &["checkout", "-q", "--", "price"]);
        write(&shop.root.join("env/key"), "key 1\n");
        commit(&shop.root, "a key");
        git(&shop.root, &["rm", "-q", "-r", "--cached", "env"]);
        shop
    };
    let check = |shop: &Shop| {
        shop.review(&[]);
        let result = shop.commit(None);
        assert_eq!(result.code, EXIT_OK, "{}", result.stderr);
        assert_eq!(git(&shop.root, &["ls-tree", "-r", "--name-only", "HEAD", "env"]), "");
        assert_eq!(read(&shop.root.join("env/key")), "key 1\n");
    };
    let ignored = shop();
    write(&ignored.root.join(".gitignore"), "env\n");
    check(&ignored);

    let repository = shop();
    git(&repository.root.join("env"), &["init", "-q", "."]);
    commit(&repository.root.join("env"), "start");
    check(&repository);

    let kept = shop();
    write(&kept.root.join("env/key"), "key 2\n");
    kept.review(&[]);
    assert_eq!(kept.commit(None).code, EXIT_OK);
    assert_eq!(git(&kept.root, &["show", "HEAD:env/key"]), "key 2\n", "a file that is not ignored is a new file");
}

fn a_merge_in_a_sparse_checkout_keeps_the_files_outside_it() {
    let shop = Shop::new();
    git(&shop.root, &["checkout", "-q", "--", "price"]);
    write(&shop.root.join("far/cups"), "cups 1\n");
    commit(&shop.root, "far");
    git(&shop.root, &["checkout", "-q", "-b", "other"]);
    write(&shop.root.join("far/cups"), "cups 2\n");
    write(&shop.root.join("far/more"), "more 1\n");
    commit(&shop.root, "other");
    git(&shop.root, &["checkout", "-q", "main"]);
    git(&shop.root, &["sparse-checkout", "set", "--no-cone", "/price"]);
    git(&shop.root, &["merge", "-q", "--no-ff", "--no-commit", "other"]);
    assert!(!shop.root.join("far").exists());
    shop.review(&[]);
    let result = shop.commit(None);
    assert_eq!(result.code, EXIT_OK, "{}", result.stderr);
    assert_eq!(git(&shop.root, &["diff", "--name-status", "other", "HEAD"]), "");
}

fn a_submodule_that_leaves_its_repository_is_committed_alone() {
    let shop = Shop::new();
    git(&shop.root, &["checkout", "-q", "--", "price"]);
    let part = make_repo(&shop.root, "part");
    git(&shop.root, &["add", "part"]);
    git(&shop.root, &["commit", "-q", "-m", "part"]);
    git(&shop.root, &["rm", "-q", "--cached", "part"]);
    write(&part.join("a.py"), "changed\n");
    let mut command = senpai(["review", "--criterion", "c", "--repo", &text(&part), "--repo", &text(&shop.root)]);
    shop.prepare(&mut command);
    let (child, url) = shop.open(&mut command);
    approve(&url);
    assert_eq!(finish(child, 30).code, EXIT_OK);
    let result = shop.commit(None);
    assert_eq!(result.code, EXIT_OK, "{}", result.stderr);
    assert_eq!(git(&shop.root, &["ls-tree", "HEAD", "part"]), "");
    assert_eq!(git(&part, &["show", "HEAD:a.py"]), "changed\n");
}

fn a_folder_that_becomes_a_submodule_is_committed_as_one() {
    for file in ["a.py", ".gitattributes"] {
        let shop = Shop::new();
        git(&shop.root, &["checkout", "-q", "--", "price"]);
        let part = make_repo(shop.tmp.path(), "part");
        write(&part.join(file), "* text=auto\n");
        commit(&part, "in the part");
        write(&shop.root.join("part").join(file), "* text=auto\n");
        commit(&shop.root, "a folder");
        git(&shop.root, &["rm", "-q", "-r", "part"]);
        git(&shop.root, &["-c", "protocol.file.allow=always", "submodule", "add", "-q", &text(&part), "part"]);
        shop.review(&[]);
        let result = shop.commit(None);
        assert_eq!(result.code, EXIT_OK, "{}", result.stderr);
        assert!(git(&shop.root, &["ls-tree", "HEAD", "part"]).starts_with("160000 commit"));
        assert_eq!(git(&shop.root, &["status", "--porcelain"]), "");
    }
}

fn the_same_content_can_be_approved_again_during_a_commit() {
    let shop = Shop::new();
    shop.review(&[]);
    shop.hook("pre-commit", "read -r entry < <(grep '\"approved\"' .git/task-review-approval.jsonl); echo \"$entry\" >> .git/task-review-approval.jsonl");
    let result = shop.commit(None);
    assert_eq!(result.code, EXIT_OK, "{}", result.stderr);
    assert_eq!(shop.commit(None).code, EXIT_NOT_APPROVED);
    assert_eq!(shop.commits(), 2);
}

fn a_head_outside_the_branches_has_the_last_check_too() {
    let shop = Shop::new();
    git(&shop.root, &["symbolic-ref", "HEAD", "refs/desk/shop"]);
    git(&shop.root, &["commit", "-q", "--allow-empty", "-m", "start"]);
    shop.review(&[]);
    shop.hook("pre-commit", "echo 'price 9' > price; git add price");
    let before = shop.head();
    let result = shop.commit(None);
    assert_eq!(result.code, EXIT_ERROR, "{}", result.stdout);
    assert_eq!(shop.head(), before, "nothing is committed: {}", result.stderr);
    shop.hook("pre-commit", "exit 0");
    write(&shop.root.join("price"), "price 2\n");
    let result = shop.commit(None);
    assert_eq!(result.code, EXIT_OK, "{}", result.stderr);
}

const LOOSE: [&str; 6] = ["32", "119", "334", "782", "907", "922"];

fn git_packs_its_refs_after_a_commit() {
    let shop = |by_senpai: bool| {
        let shop = Shop::new();
        for number in 1..40 {
            git(&shop.root, &["branch", &format!("cup-{number}")]);
        }
        // Git guesses the number of its objects from those that start with 17.
        for number in LOOSE {
            write(&shop.tmp.path().join("loose"), number);
            git(&shop.root, &["hash-object", "-w", &text(&shop.tmp.path().join("loose"))]);
        }
        for (key, value) in [("gc.auto", "1"), ("gc.autoDetach", "false"), ("maintenance.autoDetach", "false"), ("maintenance.strategy", "gc")] {
            git(&shop.root, &["config", key, value]);
        }
        if by_senpai {
            shop.review(&[]);
            let result = shop.commit(None);
            assert_eq!(result.code, EXIT_OK, "{}", result.stderr);
        } else {
            git(&shop.root, &["commit", "-qam", "by plain git"]);
        }
        let packed = std::fs::read_to_string(shop.root.join(".git/packed-refs")).unwrap_or_default();
        packed.matches("refs/heads/").count()
    };
    assert_eq!(shop(true), 40);
    assert_eq!(shop(false), 40);
}

fn an_index_that_another_program_holds_is_left_alone() {
    let shop = Shop::new();
    shop.review(&[]);
    shop.hook("pre-commit", "exit 1");
    let mut command = shop.command(&["commit", "--message", "change"]);
    shop.act(&mut command, &At { command: "commit", nth: 1, before: "", after: "cp \"$SHOP/.git/index\" \"$AT/index\"; : > \"$SHOP/.git/index.lock\"" });
    let result = run(&mut command);
    assert_eq!(result.code, EXIT_ERROR, "{}", result.stdout);
    assert!(result.stderr.contains("git restore --staged"), "{}", result.stderr);
    let bytes = |path: PathBuf| std::fs::read(path).expect("read an index");
    assert_eq!(bytes(shop.root.join(".git/index")), bytes(shop.tmp.path().join("index")));
    std::fs::remove_file(shop.root.join(".git/index.lock")).expect("remove the lock");
}

fn shop_with_separate_accents(steps: &str) -> Shop {
    let shop = Shop::new();
    let steps = format!(
        r#"git checkout -q price; mkdir $'de\314\201'; echo 1 > $'cafe\314\201'; echo 1 > $'de\314\201/in'
git -c core.precomposeunicode=false add -A; git commit -qm accents
{steps}"#
    );
    let mut bash = Command::new("bash");
    bash.args(["-c", &steps]).current_dir(&shop.root).env("LC_ALL", "C").env("GIT_CONFIG_GLOBAL", "/dev/null");
    for name in ["GIT_AUTHOR_NAME", "GIT_COMMITTER_NAME"] {
        bash.env(name, "Shop").env(name.replace("NAME", "EMAIL"), "shop@example.com");
    }
    let result = run(&mut bash);
    assert_eq!(result.code, EXIT_OK, "{}", result.stderr);
    shop
}

fn a_name_with_separate_accents_is_committed_as_git_would() {
    for steps in [
        r"rm $'cafe\314\201'",
        r"rm $'cafe\314\201'; echo 2 > price",
        r"mv $'de\314\201' away",
        r"echo 2 >> $'cafe\314\201'",
        r"echo 2 > $'the\314\201'; echo 2 > $'\303\251t\303\251'",
    ] {
        let (shop, plain) = (shop_with_separate_accents(steps), shop_with_separate_accents(steps));
        git(&plain.root, &["add", "-A"]);
        git(&plain.root, &["commit", "-q", "-m", "change"]);
        let (child, url) = shop.open(&mut shop.command(&["review", "--criterion", "c"]));
        let page: serde_json::Value = serde_json::from_str(&get(&format!("{url}api/review")).text()).expect("a page");
        let rows = page["repositories"][0]["files"].as_array().expect("rows");
        assert!(rows.iter().all(|row| row["lines"].as_array().is_some_and(|lines| !lines.is_empty())), "{steps}: {page}");
        approve(&url);
        assert_eq!(finish(child, 30).code, EXIT_OK);
        let result = shop.commit(None);
        assert_eq!(result.code, EXIT_OK, "{steps}: {}", result.stderr);
        let tree = |shop: &Shop| git(&shop.root, &["ls-tree", "-r", "-z", "HEAD"]);
        assert_eq!(tree(&shop), tree(&plain), "{steps}");
        assert_eq!(shop.commits(), 3, "{steps}");
    }
}

fn a_scope_finds_a_name_with_its_accents_spelled_either_way() {
    if cfg!(not(target_os = "macos")) {
        return;
    }
    for (name, scope) in [("cafe\u{301}", "caf\u{e9}"), ("cafe\u{301}", "cafe\u{301}"), ("de\u{301}/in", "d\u{e9}"), ("th\u{e9}", "the\u{301}")] {
        let shop = shop_with_separate_accents(r"echo 2 > $'th\303\251'");
        if !name.starts_with("th") {
            std::fs::remove_file(shop.root.join(name)).expect("remove");
        }
        write(&shop.root.join("price"), "price 2\n");
        shop.review(&["--paths", scope]);
        let result = shop.commit(None);
        assert_eq!(result.code, EXIT_OK, "{name}: {}", result.stderr);
        let changed = git(&shop.root, &["diff", "--name-only", "-z", "HEAD~1", "HEAD"]);
        assert_eq!(changed, format!("{name}\0"));
    }
}

fn a_conflict_outside_the_scope_keeps_the_review_closed() {
    let shop = Shop::new();
    git(&shop.root, &["checkout", "-q", "-b", "side"]);
    commit(&shop.root, "side");
    git(&shop.root, &["checkout", "-q", "main"]);
    write(&shop.root.join("price"), "price 3\n");
    commit(&shop.root, "main");
    let merge = Command::new("git").arg("-C").arg(&shop.root).args(["merge", "side"]).envs(GIT_ENV).output().expect("run git");
    assert!(String::from_utf8_lossy(&merge.stdout).contains("CONFLICT"), "{}", String::from_utf8_lossy(&merge.stderr));
    write(&shop.root.join("cup"), "cup 1\n");
    for scope in [&["--paths", "cup"][..], &["--paths", "price"], &[]] {
        shop.keeps_closed(scope, "price has merge conflicts; resolve and stage it first");
    }
}

fn a_part_of_a_merge_keeps_the_review_closed() {
    let shop = Shop::new();
    git(&shop.root, &["checkout", "-q", "-b", "side"]);
    write(&shop.root.join("cup"), "cup 1\n");
    commit(&shop.root, "side");
    git(&shop.root, &["checkout", "-q", "main"]);
    git(&shop.root, &["merge", "-q", "--no-ff", "--no-commit", "side"]);
    write(&shop.root.join("plate"), "plate 1\n");
    shop.keeps_closed(&["--paths", "plate"], "cup belongs to the open merge but not to this review; review without --paths");
    shop.review(&[]);
    let result = shop.commit(None);
    assert_eq!(result.code, EXIT_OK, "{}", result.stderr);
}

const PLAN_ENDS: &str = "write-tree";
const PLANS_OF_A_REVIEW: [&str; 3] = ["of the client", "of the page", "after the click"];

fn review_with(shop: &Shop, plan: &str, after: &str) -> Run {
    let nth = 1 + PLANS_OF_A_REVIEW.iter().position(|name| *name == plan).expect("a plan") as u32;
    let mut command = shop.command(&["review", "--criterion", "the price"]);
    shop.act(&mut command, &At { command: PLAN_ENDS, nth, before: "", after });
    let url_file = shop.tmp.path().join("url");
    let _ = std::fs::remove_file(&url_file);
    let mut child = spawn(command.env(URL_FILE_ENV, &url_file));
    while child.try_wait().expect("a state").is_none() {
        if let Some(url) = std::fs::read_to_string(&url_file).ok().filter(|url| url.ends_with('\n')) {
            approve(url.trim());
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let result = finish(child, 30);
    assert!(shop.did_act(), "the other program never acted");
    result
}

fn a_file_that_is_only_touched_keeps_the_approval() {
    let touch = "touch -t 202001010000 \"$SHOP/price\"";
    for plan in PLANS_OF_A_REVIEW {
        let shop = Shop::new();
        let result = review_with(&shop, plan, touch);
        assert_eq!(result.code, EXIT_OK, "{plan}: {}", result.stderr);
        let result = shop.commit(Some(&At { command: PLAN_ENDS, nth: 1, before: "", after: touch }));
        assert_eq!(result.code, EXIT_OK, "{plan}: {}", result.stderr);
    }
}

fn a_file_that_changes_after_the_plan_gets_no_approval() {
    for plan in PLANS_OF_A_REVIEW {
        let shop = Shop::new();
        let result = review_with(&shop, plan, "echo price 3 > \"$SHOP/price\"");
        assert_ne!(result.code, EXIT_OK, "{plan}: {}", result.stdout);
        assert_eq!(shop.commit(None).code, EXIT_NOT_APPROVED, "{plan}");
    }
}
