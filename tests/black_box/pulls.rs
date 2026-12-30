use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::address::ActivatedService;
use crate::fakes::{GhFolder, GH_LIST, GH_ONE};
use crate::phone::{Phones, HOST};
use crate::support::*;
use crate::work::Desk;

pub const TESTS: &[(&str, fn())] = &[
    ("the_list_says_the_state_of_each_pull_request", the_list_says_the_state_of_each_pull_request),
    ("a_part_that_cannot_be_read_does_not_hide_the_others", a_part_that_cannot_be_read_does_not_hide_the_others),
    ("one_pull_request_says_why_it_cannot_merge", one_pull_request_says_why_it_cannot_merge),
    ("what_senpai_does_not_know_is_never_passed", what_senpai_does_not_know_is_never_passed),
    ("comments_and_reviews_come_in_the_order_of_time", comments_and_reviews_come_in_the_order_of_time),
    ("the_code_comes_as_the_diff_of_a_review", the_code_comes_as_the_diff_of_a_review),
    ("the_code_page_decides_nothing", the_code_page_decides_nothing),
    ("without_gh_nothing_changes", without_gh_nothing_changes),
    ("without_a_login_nothing_changes", without_a_login_nothing_changes),
    ("no_other_page_starts_gh", no_other_page_starts_gh),
    ("each_failure_has_its_own_words", each_failure_has_its_own_words),
    ("a_wrong_name_never_reaches_gh", a_wrong_name_never_reaches_gh),
    ("a_slow_gh_blocks_no_other_page", a_slow_gh_blocks_no_other_page),
    ("a_phone_reads_pull_requests_by_the_same_rules", a_phone_reads_pull_requests_by_the_same_rules),
    ("the_fixed_address_needs_its_key", the_fixed_address_needs_its_key),
    ("a_very_large_answer_is_refused", a_very_large_answer_is_refused),
    ("many_errors_do_not_block_gh", many_errors_do_not_block_gh),
    ("only_a_few_gh_run_at_once", only_a_few_gh_run_at_once),
    ("small_files_with_high_line_numbers_stay_small", small_files_with_high_line_numbers_stay_small),
    ("a_very_long_diff_says_which_files_it_leaves_out", a_very_long_diff_says_which_files_it_leaves_out),
    ("missing_checks_in_the_list_are_unknown", missing_checks_in_the_list_are_unknown),
    ("missing_parts_never_say_that_it_can_merge", missing_parts_never_say_that_it_can_merge),
    ("a_diff_of_unknown_length_says_so", a_diff_of_unknown_length_says_so),
    ("missing_comments_are_not_no_comments", missing_comments_are_not_no_comments),
    ("an_error_of_gh_shows_one_line_without_secrets", an_error_of_gh_shows_one_line_without_secrets),
];

const HOSTS: &str = "github.com:\n    git_protocol: https\n    users:\n        ada:\n    user: ada\n";
const PICTURES: &str = "https://private-user-images.githubusercontent.com";

fn folder(desk: &Desk) -> PathBuf {
    desk.tmp.path().join("gh")
}

fn shared(desk: &Desk) -> GhFolder {
    GhFolder(folder(desk))
}

fn with_gh(desk: Desk) -> Desk {
    let gh = folder(&desk);
    std::fs::create_dir(&gh).unwrap();
    write(&gh.join("hosts.yml"), HOSTS);
    crate::fakes::install(&gh, "gh", "gh", &[("FAKE_GH_API", gh.to_string_lossy().into_owned())]);
    desk
}

struct Hub {
    desk: Desk,
    base: String,
}

impl Hub {
    fn new() -> Self {
        Self::of(with_gh(Desk::new()))
    }

    fn of(desk: Desk) -> Self {
        Self::with_env(desk, &[])
    }

    fn with_env(desk: Desk, env: &[(&str, &str)]) -> Self {
        let done = run(desk.command(&["open"]).env(NO_BROWSER_ENV, "1").envs(env.iter().copied()));
        assert_eq!(done.code, EXIT_OK, "{done:?}");
        let base = done.json()["url"].as_str().unwrap().strip_suffix("work/").unwrap().to_string();
        Self { desk, base }
    }

    fn answers(&self, name: &str, value: &Value) {
        write(&shared(&self.desk).answer(name), &value.to_string());
    }

    fn fails(&self, name: &str, error: &str) {
        write(&shared(&self.desk).error(name), error);
    }

    fn calls(&self) -> Vec<Vec<String>> {
        let calls = std::fs::read_to_string(shared(&self.desk).calls()).unwrap_or_default();
        calls.lines().map(|line| serde_json::from_str(line).unwrap()).collect()
    }

    fn get(&self, path: &str) -> Response {
        get(&format!("{}{path}", self.base))
    }

    fn json(&self, path: &str) -> Value {
        let answer = self.get(path);
        assert_eq!(answer.status, 200, "{path}: {}", answer.text());
        answer.json()
    }

    fn refusal(&self, path: &str) -> (u16, String) {
        let answer = self.get(path);
        (answer.status, answer.json()["error"].as_str().unwrap_or_else(|| panic!("{path}: {}", answer.text())).to_string())
    }
}

impl Drop for Hub {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(shared(&self.desk).hangs_while_present());
        let _ = run(&mut self.desk.command(&["serve", "--stop"]));
    }
}

fn counts(runs: &[(&str, u32)], statuses: &[(&str, u32)]) -> Value {
    let rows = |rows: &[(&str, u32)]| rows.iter().map(|(state, count)| json!({"state": state, "count": count})).collect::<Vec<_>>();
    json!({"nodes": [{"commit": {"statusCheckRollup": {"contexts": {"checkRunCountsByState": rows(runs), "statusContextCountsByState": rows(statuses)}}}}]})
}

fn listed(number: u32, title: &str, more: Value) -> Value {
    let mut node = json!({"number": number, "title": title, "isDraft": false, "updatedAt": "2026-12-30T15:10:56Z", "repository": {"nameWithOwner": "ada/shop"},
        "headRefName": "count-cups", "baseRefName": "main", "reviewDecision": "REVIEW_REQUIRED", "latestOpinionatedReviews": {"nodes": []}, "reviews": {"totalCount": 0}, "commits": counts(&[("SUCCESS", 3), ("FAILURE", 0)], &[])});
    node.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    node
}

fn list(nodes: Vec<Value>, total: usize) -> Value {
    json!({"data": {"viewer": {"pullRequests": {"totalCount": total, "nodes": nodes}}}})
}

fn check(name: &str, status: &str, conclusion: Value) -> Value {
    json!({"__typename": "CheckRun", "name": name, "status": status, "conclusion": conclusion, "detailsUrl": format!("https://ci.example.com/{name}")})
}

fn checks(nodes: Vec<Value>, total: usize) -> Value {
    json!({"nodes": [{"commit": {"statusCheckRollup": {"contexts": {"totalCount": total, "nodes": nodes}}}}]})
}

fn one(more: Value) -> Value {
    let mut pull = json!({"number": 12, "title": "fix(cart): Count the cups", "url": "https://github.com/ada/shop/pull/12", "state": "OPEN", "isDraft": false,
        "updatedAt": "2026-12-30T15:10:56Z", "changedFiles": 3, "baseRefName": "main", "headRefName": "count-cups", "author": {"login": "ada"},
        "mergeable": "MERGEABLE", "mergeStateStatus": "CLEAN", "reviewDecision": "APPROVED", "bodyHTML": "<p>Cups</p>",
        "latestOpinionatedReviews": {"nodes": [{"state": "APPROVED", "author": {"login": "bo"}}]},
        "comments": {"totalCount": 0, "nodes": []}, "reviews": {"totalCount": 0, "nodes": []},
        "commits": checks(vec![check("build", "COMPLETED", json!("SUCCESS"))], 1)});
    pull.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    json!({"data": {"repository": {"pullRequest": pull}}})
}

fn merge_lines(pull: &Value) -> Vec<String> {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
    let line = |line: &Value| {
        let names: Vec<_> = line["names"].as_array().into_iter().flatten().map(text).collect();
        let words = [text(&line["name"]), text(&line["text"]), names.join(", ")].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>();
        format!("{}: {}", text(&line["mark"]), words.join(" "))
    };
    pull["merge"]["lines"].as_array().unwrap().iter().map(line).collect()
}

fn the_list_says_the_state_of_each_pull_request() {
    let hub = Hub::new();
    let approved = json!({"nodes": [{"state": "APPROVED"}]});
    hub.answers(GH_LIST, &list(vec![
        listed(1, "feat(shop-ui)!: Sell cups", json!({"commits": counts(&[("FAILURE", 1), ("SUCCESS", 4)], &[])})),
        listed(2, "Mugs and cups: a first look", json!({"reviewDecision": "CHANGES_REQUESTED", "commits": counts(&[("TIMED_OUT", 1)], &[("ERROR", 1)])})),
        listed(3, "Plates", json!({"reviewDecision": "APPROVED", "commits": counts(&[("IN_PROGRESS", 1)], &[("EXPECTED", 1)])})),
        listed(4, "Bowls", json!({"isDraft": true, "commits": counts(&[("STALE", 1), ("NEW_STATE", 1)], &[])})),
        listed(5, "Forks", json!({"reviewDecision": null, "commits": {"nodes": [{"commit": {"statusCheckRollup": null}}]}})),
        listed(6, "Knives", json!({"reviewDecision": "SOMETHING_NEW"})),
        listed(7, "Spoons", json!({"latestOpinionatedReviews": approved})),
        listed(8, "Trays", json!({"reviews": {"totalCount": 2}})),
    ], 9));
    let answer = hub.json("api/pulls");
    let rows: Vec<_> = answer["pulls"].as_array().unwrap().iter().map(|row| (row["title"].as_str().unwrap(), row["state"].as_str().unwrap(), row["bad"].as_bool().unwrap())).collect();
    assert_eq!(rows, [
        ("Sell cups", "1 check failed, no review yet", true),
        ("Mugs and cups: a first look", "Changes requested, 2 checks failed", true),
        ("Plates", "2 checks still run, approved", false),
        ("Bowls", "Draft, 2 checks unknown, no review yet", false),
        ("Forks", "No review yet", false),
        ("Knives", "Review state unknown", false),
        ("Spoons", "Needs another approval", false),
        ("Trays", "No approval yet", false),
    ]);
    assert_eq!((&answer["pulls"][0]["repository"], &answer["pulls"][0]["number"], &answer["pulls"][0]["changed"]), (&json!("ada/shop"), &json!(1), &json!("2026-12-30T15:10:56Z")));
    assert_eq!((&answer["pulls"][0]["head"], &answer["pulls"][0]["base"]), (&json!("count-cups"), &json!("main")));
    assert!(hub.calls()[0].join(" ").contains("headRefName baseRefName"), "the list asks GitHub for both branches");
    assert_eq!((&answer["left"], &answer["unread"]), (&json!(1), &json!(0)));
    assert_eq!(hub.calls().len(), 1);
}

fn a_part_that_cannot_be_read_does_not_hide_the_others() {
    let hub = Hub::new();
    let mut answer = list(vec![listed(1, "Cups", json!({"commits": {"nodes": [{"commit": {"statusCheckRollup": null}}]}})), Value::Null], 2);
    answer["errors"] = json!([{"type": "FORBIDDEN", "message": "Resource protected by organization SAML enforcement."}]);
    hub.answers(GH_LIST, &answer);
    hub.fails(GH_LIST, "gh: Resource protected by organization SAML enforcement.\n");
    let answer = hub.json("api/pulls");
    assert_eq!(answer["unread"], json!(1));
    assert_eq!(answer["pulls"][0]["state"], json!("Checks unknown, no review yet"), "an answer with an error says nothing about checks that are not in it");
}

fn one_pull_request_says_why_it_cannot_merge() {
    let hub = Hub::new();
    let nodes = vec![
        check("lint", "COMPLETED", json!("SUCCESS")),
        check("deploy", "COMPLETED", json!("FAILURE")),
        check("docs", "COMPLETED", json!("SKIPPED")),
        check("slow", "COMPLETED", json!("TIMED_OUT")),
        check("bench", "IN_PROGRESS", Value::Null),
        json!({"__typename": "StatusContext", "context": "scan", "state": "SUCCESS", "targetUrl": null}),
    ];
    hub.answers(GH_ONE, &one(json!({"mergeable": "CONFLICTING", "mergeStateStatus": "DIRTY", "reviewDecision": "REVIEW_REQUIRED",
        "latestOpinionatedReviews": {"nodes": []}, "commits": checks(nodes, 6)})));
    let pull = hub.json("api/pulls/ada/shop/12");
    let facts = ["title", "state", "repository", "number", "url", "head", "base", "files", "changed", "html"].map(|key| pull[key].clone());
    assert_eq!(json!(facts), json!(["Count the cups", "Open", "ada/shop", 12, "https://github.com/ada/shop/pull/12", "count-cups", "main", 3, "2026-12-30T15:10:56Z", "<p>Cups</p>"]));
    assert_eq!(pull["merge"]["title"], json!("Cannot merge yet"));
    assert_eq!(merge_lines(&pull), ["bad: deploy failed", "bad: slow took too long", "wait: Nobody has reviewed it", "bad: It has conflicts with main",
        "wait: bench still runs", "ok: 2 checks passed lint, scan, docs (skipped)"]);
    assert_eq!(pull["merge"]["lines"][0]["url"], json!("https://ci.example.com/deploy"));
    let titles = [
        (json!({}), "Can merge"),
        (json!({"mergeStateStatus": "UNSTABLE"}), "Can merge, but not every check passed"),
        (json!({"mergeStateStatus": "BLOCKED"}), "Cannot merge yet"),
        (json!({"mergeStateStatus": "BEHIND"}), "Cannot merge yet"),
        (json!({"isDraft": true}), "Cannot merge yet"),
        (json!({"mergeStateStatus": "UNKNOWN", "mergeable": "UNKNOWN"}), "GitHub does not know yet if it can merge"),
        (json!({"state": "MERGED", "mergeStateStatus": "UNKNOWN"}), "Merged"),
        (json!({"state": "CLOSED"}), "Closed without a merge"),
    ];
    for (more, title) in titles {
        hub.answers(GH_ONE, &one(more.clone()));
        assert_eq!(hub.json("api/pulls/ada/shop/12")["merge"]["title"], json!(title), "{more}");
    }
    hub.answers(GH_ONE, &one(json!({"mergeStateStatus": "BLOCKED"})));
    assert_eq!(merge_lines(&hub.json("api/pulls/ada/shop/12")), ["ok: Approved by bo", "wait: A rule of the repository blocks the merge, and GitHub does not say which one", "ok: 1 check passed build"]);
    hub.answers(GH_ONE, &one(json!({"mergeStateStatus": "BLOCKED", "reviewDecision": "CHANGES_REQUESTED",
        "latestOpinionatedReviews": {"nodes": [{"state": "CHANGES_REQUESTED", "author": {"login": "bo"}}, {"state": "APPROVED", "author": {"login": "cy"}}]}})));
    assert_eq!(merge_lines(&hub.json("api/pulls/ada/shop/12"))[0], "bad: bo asked for changes");
}

fn what_senpai_does_not_know_is_never_passed() {
    let hub = Hub::new();
    let nodes = vec![check("new", "COMPLETED", json!("BRAND_NEW")), check("odd", "SOMETHING", Value::Null), json!({"__typename": "Other"}), check("build", "COMPLETED", json!("SUCCESS"))];
    hub.answers(GH_ONE, &one(json!({"state": "FROZEN", "mergeStateStatus": "SHINY", "reviewDecision": "PERHAPS", "commits": checks(nodes, 7)})));
    let pull = hub.json("api/pulls/ada/shop/12");
    assert_eq!((&pull["state"], &pull["merge"]["title"]), (&json!("State unknown"), &json!("It is unknown if it can merge")));
    assert_eq!(merge_lines(&pull), ["unknown: The state of the review is unknown", "unknown: new has an unknown result", "unknown: odd has an unknown result", "unknown: A check has an unknown result",
        "unknown: 3 more checks are not in this list, and one of them can have failed", "ok: 1 check passed build"]);
    let mut answer = one(json!({"commits": {"nodes": [{"commit": {"statusCheckRollup": null}}]}}));
    answer["errors"] = json!([{"type": "FORBIDDEN", "message": "no"}]);
    hub.answers(GH_ONE, &answer);
    hub.fails(GH_ONE, "gh: no\n");
    assert_eq!(merge_lines(&hub.json("api/pulls/ada/shop/12")), ["ok: Approved by bo", "unknown: GitHub did not show all the checks"]);
}

fn comments_and_reviews_come_in_the_order_of_time() {
    let hub = Hub::new();
    let comments = json!({"totalCount": 105, "nodes": [{"author": {"login": "ada"}, "createdAt": "2026-12-02T10:00:00Z", "bodyHTML": "<p>Two</p>"}, {"author": null, "createdAt": "2026-12-04T10:00:00Z", "bodyHTML": "<p>Four</p>"}]});
    let review = |state: &str, day: u32, body: &str, notes: Value| json!({"author": {"login": "bo"}, "state": state, "submittedAt": format!("2026-12-0{day}T10:00:00Z"), "bodyHTML": body, "comments": notes});
    let none = json!({"totalCount": 0, "nodes": []});
    let notes = json!({"totalCount": 3, "nodes": [{"path": "src/cups.rs", "line": 7, "originalLine": 5, "bodyHTML": "<p>Why?</p>"}, {"path": "a.md", "line": null, "originalLine": null, "bodyHTML": "<p>All</p>"}]});
    hub.answers(GH_ONE, &one(json!({"comments": comments, "reviews": {"totalCount": 5, "nodes": [
        review("COMMENTED", 1, "", notes), review("CHANGES_REQUESTED", 3, "<p>Three</p>", none.clone()), review("APPROVED", 5, "", none.clone()), review("ODD", 6, "<p>Six</p>", none.clone())]}})));
    let pull = hub.json("api/pulls/ada/shop/12");
    let talk: Vec<_> = pull["conversation"].as_array().unwrap().iter().map(|said| (said["author"].as_str().unwrap(), said["did"].as_str().unwrap(), said["html"].as_str().unwrap())).collect();
    assert_eq!(talk, [("bo", "reviewed", ""), ("ada", "commented", "<p>Two</p>"), ("bo", "asked for changes", "<p>Three</p>"), ("A deleted user", "commented", "<p>Four</p>"), ("bo", "approved", ""), ("bo", "gave a review of an unknown kind", "<p>Six</p>")]);
    assert_eq!(pull["conversation"][0]["notes"], json!([{"place": "src/cups.rs:7", "html": "<p>Why?</p>"}, {"place": "a.md", "html": "<p>All</p>"}]));
    assert_eq!((&pull["conversation"][0]["left"], &pull["left"]), (&json!(1), &json!(104)));
}

fn file(name: &str, status: &str, added: u32, removed: u32, patch: Option<&str>) -> Value {
    let mut file = json!({"filename": name, "status": status, "additions": added, "deletions": removed});
    if let Some(patch) = patch {
        file["patch"] = json!(patch);
    }
    file
}

fn the_code_comes_as_the_diff_of_a_review() {
    let hub = Hub::new();
    hub.answers(GH_ONE, &one(json!({"changedFiles": 106})));
    let mut first = vec![
        file("src/cups.rs", "modified", 1, 1, Some("@@ -40,2 +40,2 @@ fn cups()\n let a = 1;\n-let b = 2;\n+let b = 3;")),
        file("new.rs", "renamed", 0, 0, None),
        file("huge.json", "added", 90_000, 0, None),
        file("logo.png", "removed", 0, 0, None),
        file("part.txt", "odd", 9, 0, Some("@@ -0,0 +1 @@\n+one")),
    ];
    first[1]["previous_filename"] = json!("old.rs");
    first.extend((0..95).map(|n| file(&format!("f{n}"), "added", 1, 0, Some("@@ -0,0 +1 @@\n+one"))));
    hub.answers(&GhFolder::files_page("1"), &json!(first));
    hub.answers(&GhFolder::files_page("2"), &json!([file("last", "added", 1, 0, Some("@@ -0,0 +1 @@\n+one"))]));
    let code = hub.json("api/pulls/ada/shop/12/files");
    let repository = &code["repositories"][0];
    let files = repository["files"].as_array().unwrap();
    assert_eq!((&code["criterion"], &repository["root"], files.len()), (&json!("Count the cups"), &json!("ada/shop"), 101));
    assert_eq!(code["totals"], json!({"files": 101, "added": 90_106, "removed": 1}));
    assert_eq!(code["left"], json!(5), "the page says how many files are not there");
    assert_eq!(files[0]["lines"][3], json!({"type": "add", "old_line": null, "new_line": 41, "text": "let b = 3;"}));
    assert_eq!((&files[0]["language"], files[0]["text"].as_str().unwrap().lines().nth(40)), (&json!("rust"), Some("let b = 3;")));
    assert_eq!((&files[1]["old_path"], &files[1]["status"], &files[3]["status"], &files[4]["status"]), (&json!("old.rs"), &json!("renamed"), &json!("deleted"), &json!("unknown")));
    let said = |at: usize| files[at]["lines"].as_array().unwrap().last().unwrap()["text"].as_str().unwrap().to_string();
    assert_eq!(said(1), "The file has a new name and the same content.");
    assert_eq!(said(2), "GitHub does not send the lines of this file, because the change is large. Open it on GitHub.");
    assert_eq!(said(3), "There are no lines to show: the file is empty or is not text, or only its mode changed.");
    assert_eq!(said(4), "GitHub sent only a part of this file. Open it on GitHub for the rest.");
    let paths: Vec<_> = hub.calls().into_iter().flatten().filter(|arg| arg.starts_with("repos/")).collect();
    assert_eq!(paths, ["repos/ada/shop/pulls/12/files?per_page=100&page=1", "repos/ada/shop/pulls/12/files?per_page=100&page=2"]);
    hub.fails(&GhFolder::files_page("2"), "gh: Not Found (HTTP 404)\n");
    assert_eq!(hub.get("api/pulls/ada/shop/12/files").status, 404, "a part of the diff is no diff");
}

fn the_code_page_decides_nothing() {
    let hub = Hub::new();
    let page = hub.get("pulls/code");
    assert_eq!(page.status, 200);
    let text = page.text();
    assert!(text.contains("<body class=\"read-only\">") && text.contains("\"readOnly\":true") && !text.contains("__SENPAI_") && !text.contains("__HTML_"), "{}", &text[..400]);
    for script in ["vendor/highlight.min.js", "font/allo-latin-var.woff2"] {
        assert!(text.contains(&format!("\"../{script}\"")), "{script}");
        assert_eq!(hub.get(script).status, 200);
    }
    let policy = page.header("Content-Security-Policy").unwrap();
    assert!(policy.contains("default-src 'none'") && !policy.contains("githubusercontent") && !policy.contains("script-src 'unsafe"), "{policy}");
    for path in ["pulls/code", "pulls/api/decision", "api/decision", "api/pulls", "api/pulls/ada/shop/12", "api/pulls/ada/shop/12/files", "api/pulls/ada/shop/12/merge"] {
        let expected = if path == "api/decision" { 409 } else { 404 };
        assert_eq!(post(&format!("{}{path}", hub.base), &json!({"decision": "approve"})).status, expected, "{path}");
    }
    assert!(hub.calls().is_empty());
}

fn without_gh_nothing_changes() {
    let hub = Hub::of(Desk::new());
    let page = hub.get("work/");
    assert!(!page.text().contains("data-place=\"pulls\""));
    assert!(!page.header("Content-Security-Policy").unwrap().contains("githubusercontent"));
    let (status, error) = hub.refusal("api/pulls");
    assert_eq!(status, 502);
    assert!(error.contains("did not find gh") && error.contains("cli.github.com"), "{error}");
}

fn without_a_login_nothing_changes() {
    let desk = with_gh(Desk::new());
    write(&folder(&desk).join("hosts.yml"), "github.example.com:\n    user: ada\n");
    let hub = Hub::of(desk);
    assert!(!hub.get("work/").text().contains("data-place=\"pulls\""));
    let (status, error) = hub.refusal("api/pulls/ada/shop/12");
    assert_eq!(status, 502);
    assert!(error.contains("not logged in") && error.contains("gh auth login"), "{error}");
    assert!(hub.calls().is_empty(), "senpai knows it without gh");
    write(&folder(&hub.desk).join("hosts.yml"), HOSTS);
    assert!(hub.get("work/").text().contains("data-place=\"pulls\""), "a login counts at once");
}

fn no_other_page_starts_gh() {
    let hub = Hub::new();
    let page = hub.get("work/");
    assert!(page.text().contains("data-place=\"pulls\" href=\"#/pulls\""));
    assert!(page.header("Content-Security-Policy").unwrap().contains(PICTURES));
    for path in ["", "api/works", "api/works?page=visible", "api/items", "api/documents", "api/search?q=cups", "api/find/cups", "pulls/code", "vendor/highlight.min.js"] {
        assert_eq!(hub.get(path).status, 200, "{path}");
    }
    hub.desk.ok(&["task", "add", "Cups"]);
    hub.get("api/works/build-with-ai/1");
    assert!(hub.calls().is_empty(), "{:?}", hub.calls());
}

fn each_failure_has_its_own_words() {
    let hub = Hub::new();
    let cases = [
        ("gh: Bad credentials (HTTP 401)\n", 502, "gh auth login"),
        ("To get started with GitHub CLI, please run:  gh auth login\n", 502, "gh auth login"),
        ("error connecting to api.github.com\ncheck your internet connection or https://githubstatus.com\n", 502, "internet connection"),
        ("Post \"https://api.github.com/graphql\": dial tcp: lookup api.github.com: no such host\n", 502, "internet connection"),
        ("gh: API rate limit exceeded for user ID 1. (HTTP 403)\n", 502, "too many requests"),
        ("gh: Resource protected by organization SAML enforcement. (HTTP 403)\n", 502, "single sign-on"),
        ("gh: Could not resolve to a PullRequest with the number of 12.\n", 404, "did not find"),
        ("gh: Could not resolve to a Repository with the name 'ada/shop'.\n", 404, "did not find"),
        ("gh: The cups broke\n", 502, "The cups broke"),
        ("", 502, "said nothing"),
    ];
    let mut seen = std::collections::BTreeSet::new();
    for (said, status, words) in cases {
        hub.fails(GH_ONE, said);
        let (got, error) = hub.refusal("api/pulls/ada/shop/12");
        assert_eq!(got, status, "{said}: {error}");
        assert!(error.contains(words) && !error.contains('\u{2014}'), "{said}: {error}");
        seen.insert(error);
    }
    assert_eq!(seen.len(), 7);
    std::fs::remove_file(shared(&hub.desk).error(GH_ONE)).unwrap();
    for text in ["not json", "[]", "{\"data\": {}}", "{\"data\": {\"repository\": {\"pullRequest\": 3}}}"] {
        write(&shared(&hub.desk).answer(GH_ONE), text);
        let (status, error) = hub.refusal("api/pulls/ada/shop/12");
        assert_eq!(status, 502, "{text}");
        assert!(error.contains("cannot read"), "{text}: {error}");
    }
}

fn a_wrong_name_never_reaches_gh() {
    let hub = Hub::new();
    for path in ["ada/shop/0", "ada/shop/-1", "ada/shop/1.5", "ada/shop/12a", "ada/shop/99999999999", "ada/shop/%31%32", "-ada/shop/12", "a%20da/shop/12", "ada/sh%2Fop/12", "ada/../12", "ada/%2e%2e/12", "ada/./12",
        "ada/sh$op/12", "ada/@file/12", "ada/shop%0a/12", &format!("{}/shop/12", "a".repeat(80)), &format!("ada/{}/12", "a".repeat(101))] {
        for end in ["", "/files"] {
            let (status, error) = hub.refusal(&format!("api/pulls/{path}{end}"));
            assert_eq!(status, 400, "{path}{end}");
            assert!(error.contains("not the address of a pull request"), "{error}");
        }
    }
    assert!(hub.calls().is_empty(), "{:?}", hub.calls());
    hub.answers(GH_ONE, &one(json!({})));
    hub.json("api/pulls/a-da_1/sh.op_-2/12");
    let call = hub.calls().remove(0);
    for pair in ["owner=a-da_1", "name=sh.op_-2", "number=12"] {
        assert!(call.contains(&pair.to_string()), "{call:?}");
    }
    assert!(call.windows(2).any(|pair| pair == ["--hostname", "github.com"]), "{call:?}");
    assert!(!call.iter().any(|arg| arg.contains("mutation") || arg == "-X" || arg == "--method"), "{call:?}");
}

fn a_slow_gh_blocks_no_other_page() {
    let hub = Hub::new();
    hub.answers(GH_LIST, &list(vec![], 0));
    let hangs = shared(&hub.desk).hangs_while_present();
    write(&hangs, "");
    std::thread::scope(|scope| {
        let slow = scope.spawn(|| hub.json("api/pulls"));
        wait_for(5.0, "the call", || (!hub.calls().is_empty()).then_some(()));
        let started = Instant::now();
        for path in ["work/", "api/works", "api/items"] {
            assert_eq!(hub.get(path).status, 200, "{path}");
        }
        assert!(started.elapsed() < Duration::from_secs(4) && !slow.is_finished());
        std::fs::remove_file(&hangs).unwrap();
        assert_eq!(slow.join().unwrap()["pulls"], json!([]));
    });
}

fn a_phone_reads_pull_requests_by_the_same_rules() {
    let phones = Phones::of(with_gh(Desk::new()));
    let desk = &phones.service.desk;
    write(&shared(desk).answer(GH_LIST), &list(vec![listed(1, "Cups", json!({}))], 1).to_string());
    let cookie = phones.add("Counter");
    assert!(phones.get(&cookie, "/").text().contains("data-place=\"pulls\""));
    assert_eq!(phones.get(&cookie, "/api/pulls").json()["pulls"][0]["title"], json!("Cups"));
    let page = phones.get(&cookie, "/pulls/code");
    assert_eq!(page.status, 200);
    assert!(page.text().contains("data-phone") && page.header("Content-Security-Policy").unwrap().contains("frame-ancestors 'none'"));
    assert_eq!(phones.get("", "/api/pulls").status, 401);
    assert!(!phones.get("", "/pulls/code").text().contains("read-only"));
    let from_another = [("Host", HOST), ("Tailscale-User-Login", "ada@example.com"), ("Cookie", cookie.as_str()), ("Sec-Fetch-Site", "same-site")];
    assert_eq!(phones.call_as(&from_another, "GET", "/api/pulls", "").status, 403);
    assert_eq!(std::fs::read_to_string(shared(desk).calls()).unwrap().lines().count(), 1, "a refused phone starts nothing");
}

fn the_fixed_address_needs_its_key() {
    let service = ActivatedService::at(with_gh(Desk::new()), None);
    write(&shared(&service.desk).answer(GH_LIST), &list(vec![], 0).to_string());
    assert_eq!(service.get("/api/pulls", None).status, 401);
    assert_eq!(service.get("/pulls/code", None).status, 200, "the page itself holds no data");
    assert!(!shared(&service.desk).calls().exists());
    let key = service.sign_in();
    assert_eq!(service.get("/api/pulls", Some(&key)).json()["pulls"], json!([]));
}

fn a_very_large_answer_is_refused() {
    let hub = Hub::new();
    let body = "x".repeat(17_000_000);
    hub.answers(GH_ONE, &one(json!({"bodyHTML": body})));
    hub.answers(GH_LIST, &list(vec![listed(1, &body, json!({}))], 1));
    hub.answers(&GhFolder::files_page("1"), &json!([file("a.rs", "added", 1, 0, Some(&body))]));
    for path in ["api/pulls", "api/pulls/ada/shop/12", "api/pulls/ada/shop/12/files"] {
        let (status, error) = hub.refusal(path);
        assert_eq!(status, 502, "{path}");
        assert!(error.contains("16 MB") && error.contains("on GitHub"), "{path}: {error}");
    }
}

fn many_errors_do_not_block_gh() {
    let hub = Hub::new();
    hub.answers(GH_ONE, &one(json!({})));
    hub.fails(GH_ONE, &"gh: a part is missing\n".repeat(14_000));
    let started = Instant::now();
    assert_eq!(hub.json("api/pulls/ada/shop/12")["title"], json!("Count the cups"));
    assert!(started.elapsed() < Duration::from_secs(10));
}

fn only_a_few_gh_run_at_once() {
    let hub = Hub::new();
    hub.answers(GH_ONE, &one(json!({})));
    let hangs = shared(&hub.desk).hangs_while_present();
    write(&hangs, "");
    std::thread::scope(|scope| {
        let asked: Vec<_> = (0..9).map(|_| scope.spawn(|| hub.get("api/pulls/ada/shop/12"))).collect();
        wait_for(15.0, "the requests that found no room", || (asked.iter().filter(|asked| asked.is_finished()).count() == 5).then_some(()));
        assert_eq!(hub.calls().len(), 4);
        std::fs::remove_file(&hangs).unwrap();
        let (served, refused): (Vec<_>, Vec<_>) = asked.into_iter().map(|asked| asked.join().unwrap()).partition(|answer| answer.status == 200);
        assert_eq!((served.len(), refused.len()), (4, 5));
        for answer in refused {
            assert_eq!(answer.status, 503);
            assert!(answer.json()["error"].as_str().unwrap().contains("Try again"), "{}", answer.text());
        }
    });
    hub.json("api/pulls/ada/shop/12");
}

fn small_files_with_high_line_numbers_stay_small() {
    let hub = Hub::new();
    hub.answers(GH_ONE, &one(json!({"changedFiles": 99})));
    let files: Vec<_> = (0..99).map(|n| file(&format!("f{n}.rs"), "modified", 1, 0, Some("@@ -99998,0 +99999,1 @@\n+let cups = 1;"))).collect();
    hub.answers(&GhFolder::files_page("1"), &json!(files));
    let answer = hub.get("api/pulls/ada/shop/12/files");
    assert!(answer.status == 200 && answer.body.len() < 5_000_000, "{} with {} bytes: {:.300}", answer.status, answer.body.len(), answer.text());
    let code = answer.json();
    let files = code["repositories"][0]["files"].as_array().unwrap();
    assert!(files[0]["text"].is_string() && files[98]["text"].is_null(), "the last files have no colours");
    for file in files {
        assert_eq!(file["lines"].as_array().unwrap().last().unwrap()["text"], json!("let cups = 1;"));
    }
}

fn a_very_long_diff_says_which_files_it_leaves_out() {
    let hub = Hub::new();
    hub.answers(GH_ONE, &one(json!({"changedFiles": 3})));
    let long = format!("@@ -0,0 +1,60000 @@{}", "\n+a".repeat(60_000));
    hub.answers(&GhFolder::files_page("1"), &json!([file("a", "added", 60_000, 0, Some(&long)), file("b", "added", 60_000, 0, Some(&long)), file("c", "added", 1, 0, Some("@@ -0,0 +1 @@\n+one"))]));
    let code = hub.json("api/pulls/ada/shop/12/files");
    let files = code["repositories"][0]["files"].as_array().unwrap();
    let lengths: Vec<_> = files.iter().map(|file| file["lines"].as_array().unwrap().len()).collect();
    assert_eq!(lengths, [60_001, 1, 2]);
    let note = files[1]["lines"][0]["text"].as_str().unwrap();
    assert!(note.contains("too long") && note.contains("on GitHub"), "{note}");
    assert_eq!((&files[1]["added"], &code["totals"]["added"]), (&json!(60_000), &json!(120_001)));
}

fn rollup(contexts: Value) -> Value {
    json!({"nodes": [{"commit": {"statusCheckRollup": {"contexts": contexts}}}]})
}

fn missing_checks_in_the_list_are_unknown() {
    let hub = Hub::new();
    let passed = json!([{"state": "SUCCESS", "count": 2}]);
    let cases = [
        rollup(Value::Null),
        rollup(json!({})),
        rollup(json!({"checkRunCountsByState": null, "statusContextCountsByState": passed})),
        rollup(json!({"checkRunCountsByState": passed})),
        rollup(json!({"checkRunCountsByState": [null], "statusContextCountsByState": []})),
        rollup(json!({"checkRunCountsByState": [{"state": "FAILURE", "count": null}], "statusContextCountsByState": []})),
        json!({"nodes": [{"commit": {}}]}),
        json!({"nodes": [{"commit": null}]}),
        json!({"nodes": [null]}),
        json!({"nodes": []}),
        json!({"nodes": null}),
        Value::Null,
    ];
    let count = cases.len();
    hub.answers(GH_LIST, &list(cases.into_iter().map(|commits| listed(1, "Cups", json!({"reviewDecision": "APPROVED", "commits": commits}))).collect(), count));
    let answer = hub.json("api/pulls");
    let states: Vec<_> = answer["pulls"].as_array().unwrap().iter().map(|row| row["state"].as_str().unwrap()).collect();
    assert_eq!(states, vec!["Checks unknown, approved"; count]);
    let reviews = [
        json!({"reviewDecision": null, "latestOpinionatedReviews": null}),
        json!({"reviewDecision": null, "latestOpinionatedReviews": {"nodes": [null, {"state": "APPROVED"}]}}),
        json!({"reviewDecision": null, "reviews": null}),
        json!({"reviews": {}}),
    ];
    hub.answers(GH_LIST, &list(reviews.into_iter().map(|more| listed(1, "Cups", more)).collect(), 4));
    let answer = hub.json("api/pulls");
    let states: Vec<_> = answer["pulls"].as_array().unwrap().iter().map(|row| row["state"].as_str().unwrap()).collect();
    assert_eq!(states, ["Review state unknown"; 4]);
    let mut answer = list(vec![], 0);
    answer["data"]["viewer"]["pullRequests"]["totalCount"] = Value::Null;
    hub.answers(GH_LIST, &answer);
    assert_eq!(hub.json("api/pulls")["left"], Value::Null);
}

fn missing_parts_never_say_that_it_can_merge() {
    let hub = Hub::new();
    let build = check("build", "COMPLETED", json!("SUCCESS"));
    let of_checks = [
        rollup(Value::Null),
        rollup(json!({"totalCount": 0, "nodes": null})),
        rollup(json!({"nodes": [build]})),
        rollup(json!({"totalCount": 2, "nodes": [build, null]})),
        rollup(json!({"totalCount": 1, "nodes": [{"name": "build", "status": "COMPLETED"}]})),
        json!({"nodes": [{"commit": {}}]}),
        json!({"nodes": null}),
        Value::Null,
    ];
    let of_reviews = [
        json!({"reviewDecision": null, "latestOpinionatedReviews": null}),
        json!({"reviewDecision": null, "latestOpinionatedReviews": {"nodes": []}, "reviews": null}),
        json!({"reviewDecision": null, "latestOpinionatedReviews": {"nodes": [null]}}),
    ];
    for more in of_checks.into_iter().map(|commits| json!({"commits": commits})).chain(of_reviews).chain([json!({"isDraft": null})]) {
        hub.answers(GH_ONE, &one(more.clone()));
        let pull = hub.json("api/pulls/ada/shop/12");
        assert_eq!(pull["merge"]["title"], json!("It is unknown if it can merge"), "{more}");
        assert!(more.get("isDraft").is_some() || merge_lines(&pull).iter().any(|line| line.starts_with("unknown: ")), "{more}");
    }
    let mut partial = one(json!({"reviewDecision": null, "latestOpinionatedReviews": {"nodes": [{"state": "APPROVED", "author": {"login": "bo"}}]}}));
    hub.answers(GH_ONE, &partial);
    assert_eq!(hub.json("api/pulls/ada/shop/12")["merge"]["title"], json!("Can merge"));
    partial["errors"] = json!([{"type": "FORBIDDEN", "message": "no"}]);
    hub.answers(GH_ONE, &partial);
    assert_eq!(hub.json("api/pulls/ada/shop/12")["merge"]["title"], json!("It is unknown if it can merge"), "the rule of the repository can be the missing part");
}

fn a_diff_of_unknown_length_says_so() {
    let hub = Hub::new();
    hub.answers(GH_ONE, &one(json!({"changedFiles": null})));
    hub.answers(&GhFolder::files_page("1"), &json!([file("a.rs", "added", 1, 0, Some("@@ -0,0 +1 @@\n+one"))]));
    let code = hub.json("api/pulls/ada/shop/12/files");
    assert_eq!((&code["left"], &code["totals"]["files"]), (&Value::Null, &json!(1)));
    hub.answers(&GhFolder::files_page("1"), &json!([{"filename": "a.rs", "status": "modified"}]));
    assert_eq!(hub.get("api/pulls/ada/shop/12/files").status, 502, "a file without its numbers is not an empty file");
}

fn missing_comments_are_not_no_comments() {
    let hub = Hub::new();
    let none = json!({"totalCount": 0, "nodes": []});
    let comment = json!({"author": {"login": "bo"}, "createdAt": "2026-12-02T10:00:00Z", "bodyHTML": "<p>Two</p>"});
    let review = |comments: Value| json!({"totalCount": 1, "nodes": [{"author": {"login": "bo"}, "state": "APPROVED", "submittedAt": "2026-12-02T10:00:00Z", "bodyHTML": "", "comments": comments}]});
    let cases = [
        (json!({}), true, 0),
        (json!({"comments": null}), false, 0),
        (json!({"reviews": null}), false, 0),
        (json!({"comments": {"totalCount": 0, "nodes": null}}), false, 0),
        (json!({"comments": {"nodes": []}}), false, 0),
        (json!({"comments": {"totalCount": 2, "nodes": [null, comment]}}), false, 1),
        (json!({"comments": {"totalCount": 1, "nodes": [{"author": null, "bodyHTML": null}]}}), false, 1),
        (json!({"reviews": review(none)}), true, 1),
        (json!({"reviews": review(Value::Null)}), false, 1),
    ];
    for (more, is_complete, shown) in cases {
        hub.answers(GH_ONE, &one(more.clone()));
        let pull = hub.json("api/pulls/ada/shop/12");
        assert_eq!((&pull["conversationIsComplete"], pull["conversation"].as_array().unwrap().len()), (&json!(is_complete), shown), "{more}");
    }
}

fn an_error_of_gh_shows_one_line_without_secrets() {
    let hub = Hub::with_env(with_gh(Desk::new()), &[("DEBUG", "api"), ("GH_DEBUG", "api")]);
    let secrets = ["ghp_abcdefghijklmnopqrstuvwxyz0123456789", "github_pat_11ABCDEFG_abcdefghijk", "0123456789abcdef0123456789abcdef01234567", "eyJhbGciOi.eyJzdWIiOi.c2lnbmF0dXJl", "hunter2"];
    let said = format!("gh: The cups broke {} {} {} jwt={} https://ada:{}@shop.example.com Authorization: token {}\n* second line\n", secrets[0], secrets[1], secrets[2], secrets[3], secrets[4], secrets[4]);
    hub.fails(GH_ONE, &said);
    let (_, error) = hub.refusal("api/pulls/ada/shop/12");
    assert!(error.starts_with("gh failed: The cups broke (hidden)") && error.contains("shop.example.com") && !error.contains("second line"), "{error}");
    for secret in secrets {
        assert!(!error.contains(secret), "{error}");
    }
    for long in ["cups ".repeat(2000), "é".repeat(400_000)] {
        hub.fails(GH_ONE, &format!("gh: {long}"));
        let (_, error) = hub.refusal("api/pulls/ada/shop/12");
        assert!(error.chars().count() < 260 && error.ends_with('…'), "{error}");
    }
}
