//! The on-demand inbox, with reviews and
//! questions from many clients and one service.
//!
//! Every test owns a `Case`, whose private `SENPAI_HOME` lives in its own
//! directory, and every process it starts is a `Proc`. Dropping a `Proc` kills
//! its child; dropping the `Case` stops the service, so nothing is left running
//! even when an assertion fails.

use std::collections::BTreeMap;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::{RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::{Duration, UNIX_EPOCH};

use crate::fakes;
use crate::support::*;

pub const TESTS: &[(&str, fn())] = &[
    ("review_is_decided_through_the_inbox", review_is_decided_through_the_inbox),
    ("screenshots_are_frozen_and_scoped_in_either_html_mode", screenshots_are_frozen_and_scoped_in_either_html_mode),
    ("screenshot_preflight_rejects_invalid_inputs_without_opening_review", screenshot_preflight_rejects_invalid_inputs_without_opening_review),
    ("screenshot_scenarios_serve_each_numbered_pair", screenshot_scenarios_serve_each_numbered_pair),
    ("screenshot_scenarios_preflight_needs_each_numbered_file", screenshot_scenarios_preflight_needs_each_numbered_file),
    ("two_reviews_are_decided_independently", two_reviews_are_decided_independently),
    ("document_review_through_the_inbox", document_review_through_the_inbox),
    ("closing_the_page_keeps_the_review_waiting", closing_the_page_keeps_the_review_waiting),
    (
        "invalid_decision_is_rejected_and_the_review_keeps_waiting",
        invalid_decision_is_rejected_and_the_review_keeps_waiting,
    ),
    ("page_lifetime_still_applies", page_lifetime_still_applies),
    ("unopened_page_is_cancelled_after_the_idle_limit", unopened_page_is_cancelled_after_the_idle_limit),
    ("items_say_how_long_until_a_review_is_cancelled", items_say_how_long_until_a_review_is_cancelled),
    ("review_limits_default_to_an_hour", review_limits_default_to_an_hour),
    ("inbox_json_lists_waiting_reviews_without_starting_a_service", inbox_json_lists_waiting_reviews_without_starting_a_service),
    ("decision_after_the_review_ended_is_refused", decision_after_the_review_ended_is_refused),
    ("a_recorded_approval_reaches_the_page", a_recorded_approval_reaches_the_page),
    ("an_approval_of_changed_code_is_refused_on_the_page", an_approval_of_changed_code_is_refused_on_the_page),
    ("an_approval_of_a_changed_document_is_refused_on_the_page", an_approval_of_a_changed_document_is_refused_on_the_page),
    ("an_approval_that_cannot_be_recorded_is_refused_on_the_page", an_approval_that_cannot_be_recorded_is_refused_on_the_page),
    ("an_approval_whose_client_died_is_never_recorded", an_approval_whose_client_died_is_never_recorded),
    ("a_reviewer_without_a_client_never_says_approved", a_reviewer_without_a_client_never_says_approved),
    ("recorded_changes_reach_the_page", recorded_changes_reach_the_page),
    ("changes_requested_on_changed_code_still_count", changes_requested_on_changed_code_still_count),
    ("changes_that_cannot_be_recorded_are_refused_on_the_page", changes_that_cannot_be_recorded_are_refused_on_the_page),
    ("changes_whose_client_died_are_never_recorded", changes_whose_client_died_are_never_recorded),
    ("a_second_page_is_refused_while_the_first_decision_ends_the_review", a_second_page_is_refused_while_the_first_decision_ends_the_review),
    ("a_recorded_cancellation_does_not_confirm_a_request", a_recorded_cancellation_does_not_confirm_a_request),
    ("an_answer_from_a_replaced_binary_keeps_the_service", an_answer_from_a_replaced_binary_keeps_the_service),
    ("a_stuck_service_does_not_hold_the_command", a_stuck_service_does_not_hold_the_command),
    ("the_page_never_shows_the_output_of_the_reviewer", the_page_never_shows_the_output_of_the_reviewer),
    ("an_approval_after_which_the_time_ran_out_says_so", an_approval_after_which_the_time_ran_out_says_so),
    ("the_answer_never_stops_a_service_of_another_build", the_answer_never_stops_a_service_of_another_build),
    ("home_owned_by_another_user_is_refused", home_owned_by_another_user_is_refused),
    ("waiting_for_a_person_leaves_the_processor_alone", waiting_for_a_person_leaves_the_processor_alone),
    ("a_reviewer_whose_client_died_before_it_started_ends", a_reviewer_whose_client_died_before_it_started_ends),
    ("interrupted_client_withdraws_its_review", interrupted_client_withdraws_its_review),
    ("killed_client_withdraws_its_review", killed_client_withdraws_its_review),
    ("socket_path_too_long_fails_closed", socket_path_too_long_fails_closed),
    ("timed_out_client_withdraws_its_review", timed_out_client_withdraws_its_review),
    ("stopped_service_fails_the_review_closed", stopped_service_fails_the_review_closed),
    ("killed_service_fails_the_review_closed", killed_service_fails_the_review_closed),
    ("concurrent_starts_share_one_service", concurrent_starts_share_one_service),
    ("service_files_are_private", service_files_are_private),
    ("stale_socket_is_replaced", stale_socket_is_replaced),
    ("idle_service_exits", idle_service_exits),
    ("a_service_lives_long_enough_for_the_client_that_started_it", a_service_lives_long_enough_for_the_client_that_started_it),
    ("service_from_another_build_restarts_when_idle", service_from_another_build_restarts_when_idle),
    (
        "service_from_another_build_with_pending_items_is_kept",
        service_from_another_build_with_pending_items_is_kept,
    ),
    ("an_unsent_draft_waits_for_the_next_page_of_the_review", an_unsent_draft_waits_for_the_next_page_of_the_review),
    ("a_malformed_draft_changes_nothing", a_malformed_draft_changes_nothing),
    ("an_overtaken_draft_replaces_no_newer_one", an_overtaken_draft_replaces_no_newer_one),
    ("only_the_page_that_was_opened_last_changes_the_review", only_the_page_that_was_opened_last_changes_the_review),
    ("a_draft_never_changes_the_review_and_ends_with_it", a_draft_never_changes_the_review_and_ends_with_it),
    ("a_one_off_page_keeps_no_draft", a_one_off_page_keeps_no_draft),
    ("inbox_page_is_served", inbox_page_is_served),
    ("question_answered_with_an_option", question_answered_with_an_option),
    ("question_answered_in_free_text", question_answered_in_free_text),
    ("question_dismissed", question_dismissed),
    ("cancelled_question_is_withdrawn", cancelled_question_is_withdrawn),
    ("question_times_out", question_times_out),
    ("question_usage_errors", question_usage_errors),
    ("explicit_rex_block_opens_document_review_without_rex_env", explicit_rex_block_opens_document_review_without_rex_env),
    ("failed_explicit_rex_block_does_not_open_default_browser", failed_explicit_rex_block_does_not_open_default_browser),
    ("failed_split_leaves_the_review_waiting", failed_split_leaves_the_review_waiting),
    ("question_opens_in_rex_and_surface_none_does_not", question_opens_in_rex_and_surface_none_does_not),
    (
        "review_page_opens_beside_the_agent_in_tern_and_closes_after",
        review_page_opens_beside_the_agent_in_tern_and_closes_after,
    ),
    ("tern_wins_over_rex_and_surface_can_choose", tern_wins_over_rex_and_surface_can_choose),
    ("failed_or_phantom_tern_page_leaves_the_review_waiting", failed_or_phantom_tern_page_leaves_the_review_waiting),
    ("killed_client_closes_the_tern_page", killed_client_closes_the_tern_page),
    ("question_shows_the_inbox_in_tern", question_shows_the_inbox_in_tern),
    ("rex_shows_the_real_page_with_terminal_browser", rex_shows_the_real_page_with_terminal_browser),
    (
        "a_page_pane_that_closes_right_away_leaves_the_review_waiting",
        a_page_pane_that_closes_right_away_leaves_the_review_waiting,
    ),
    ("rex_without_terminal_browser_uses_the_browser", rex_without_terminal_browser_uses_the_browser),
    ("a_question_opens_its_own_link_in_the_browser", a_question_opens_its_own_link_in_the_browser),
    ("a_failed_pane_opens_the_question_or_the_inbox_in_the_browser", a_failed_pane_opens_the_question_or_the_inbox_in_the_browser),
    ("killed_client_closes_the_rex_page_pane", killed_client_closes_the_rex_page_pane),
    ("timed_out_review_closes_its_page_pane", timed_out_review_closes_its_page_pane),
    ("interrupted_question_closes_its_tern_page", interrupted_question_closes_its_tern_page),
];

/// Git settings for the repositories these tests build.
const INBOX_GIT_ENV: [(&str, &str); 7] = [
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_CONFIG_SYSTEM", "/dev/null"),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_AUTHOR_NAME", "Inbox"),
    ("GIT_AUTHOR_EMAIL", "inbox@example.com"),
    ("GIT_COMMITTER_NAME", "Inbox"),
    ("GIT_COMMITTER_EMAIL", "inbox@example.com"),
];

fn sleep(seconds: f64) {
    std::thread::sleep(Duration::from_secs_f64(seconds));
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

/// A GET whose JSON body is returned; a non-success status fails the test.
fn get_json(url: &str) -> Value {
    let response = get(url);
    assert!((200..300).contains(&response.status), "GET {url}: {} {}", response.status, response.text());
    response.json()
}

/// The status of a JSON POST.
fn post_status(url: &str, payload: &Value) -> u16 {
    post(url, payload).status
}

/// A started process, killed and reaped when dropped.
struct Proc {
    child: Option<Child>,
}

impl Proc {
    fn child(&mut self) -> &mut Child {
        self.child.as_mut().expect("the process is still owned")
    }

    fn pid(&mut self) -> i32 {
        self.child().id() as i32
    }

    /// `process.poll() is None`.
    fn running(&mut self) -> bool {
        self.child().try_wait().expect("poll").is_none()
    }

    fn signal(&mut self, signal: i32) {
        let pid = self.pid();
        // SAFETY: kill(2) with a pid this test owns and has not reaped.
        unsafe {
            libc::kill(pid, signal);
        }
    }

    fn kill(&mut self) {
        let _ = self.child().kill();
    }

    /// Waits up to 30 seconds and collects the output.
    fn communicate(&mut self) -> Run {
        finish(self.child.take().expect("the process is still owned"), 30)
    }

    /// The exit code, the JSON on stdout if any, and stderr.
    fn finish(&mut self) -> (i32, Option<Value>, String) {
        let run = self.communicate();
        let result = if run.stdout.trim().is_empty() { None } else { Some(run.json()) };
        (run.code, result, run.stderr)
    }
}

impl Drop for Proc {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// A private directory and home, and the environment every command gets.
struct Case {
    home: PathBuf,
    env: BTreeMap<String, String>,
    stop_with: Vec<PathBuf>,
    temp: TempDir,
    _slot: Slot,
}

/// A test whose few-second timeout must outlast the surface opening runs
/// alone among these tests, so the load of the others running in parallel
/// cannot make it miss that window.
static SCHEDULE: RwLock<()> = RwLock::new(());

enum Slot {
    Shared(#[allow(dead_code)] RwLockReadGuard<'static, ()>),
    Alone(#[allow(dead_code)] RwLockWriteGuard<'static, ()>),
}

impl Case {
    fn new() -> Self {
        Self::with_slot(Slot::Shared(SCHEDULE.read().unwrap_or_else(|e| e.into_inner())))
    }

    fn alone() -> Self {
        Self::with_slot(Slot::Alone(SCHEDULE.write().unwrap_or_else(|e| e.into_inner())))
    }

    fn with_slot(slot: Slot) -> Self {
        let temp = TempDir::new();
        let home = temp.path().join("h");
        let mut env = BTreeMap::new();
        for (name, value) in INBOX_GIT_ENV {
            env.insert(name.to_string(), value.to_string());
        }
        env.insert(INBOX_ENV.into(), "1".into());
        env.insert(HOME_ENV.into(), home.to_string_lossy().into_owned());
        env.insert(NO_BROWSER_ENV.into(), "1".into());
        env.insert(TIMEOUT_ENV.into(), "60".into());
        Case { home, env, stop_with: Vec::new(), temp, _slot: slot }
    }

    fn temp(&self) -> &Path {
        self.temp.path()
    }

    fn set(&mut self, name: &str, value: impl Into<String>) {
        self.env.insert(name.to_string(), value.into());
    }

    fn command(&self, binary: &Path, args: &[&str]) -> Command {
        let mut command = Command::new(binary);
        command.args(args);
        isolate(&mut command);
        command.envs(&self.env);
        command
    }

    fn run_bounded(&self, binary: &Path, args: &[&str], timeout: u64) -> Run {
        run_with(&mut self.command(binary, args), None, timeout)
    }

    fn stop_service(&self, binary: &Path) {
        let _ = self.run_bounded(binary, &["serve", "--stop"], 20);
    }

    fn git(&self, root: &Path, args: &[&str]) {
        let mut command = Command::new("git");
        command.args(args).current_dir(root);
        isolate(&mut command);
        command.envs(&self.env);
        let run = run_with(&mut command, None, 60);
        assert_eq!(run.code, 0, "git {args:?}: {}", run.stderr);
    }

    fn repo(&self, name: &str) -> PathBuf {
        let root = self.temp().join(name);
        std::fs::create_dir(&root).expect("create the repository");
        self.git(&root, &["init", "-q"]);
        std::fs::write(root.join("notes.txt"), "one\n").expect("write");
        self.git(&root, &["add", "."]);
        self.git(&root, &["commit", "-qm", "init"]);
        std::fs::write(root.join("notes.txt"), "one\ntwo\n").expect("write");
        root
    }

    fn start_with(&self, args: &[&str], url_file: Option<&Path>, binary: &Path) -> Proc {
        let mut command = self.command(binary, args);
        if let Some(url_file) = url_file {
            command.env(URL_FILE_ENV, url_file);
        }
        Proc { child: Some(spawn(&mut command)) }
    }

    fn start(&self, args: &[&str], url_file: Option<&Path>) -> Proc {
        self.start_with(args, url_file, &binary())
    }

    fn review(&self, root: &Path) -> (Proc, String) {
        self.review_with(root, "ship it")
    }

    fn review_with(&self, root: &Path, criterion: &str) -> (Proc, String) {
        let name = root.file_name().expect("a name").to_string_lossy().into_owned();
        let url_file = self.temp().join(format!("{name}.url"));
        let repo = root.to_string_lossy().into_owned();
        let mut process = self.start(&["review", "--criterion", criterion, "--repo", &repo], Some(&url_file));
        let url = wait_for(10.0, "the review URL", || {
            if !process.running() {
                panic!("{}", process.communicate().stderr);
            }
            std::fs::read_to_string(&url_file).ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
        });
        (process, url)
    }

    fn inbox(&self) -> Value {
        self.inbox_with(&binary())
    }

    fn inbox_with(&self, binary: &Path) -> Value {
        let result = self.run_bounded(binary, &["inbox"], 30);
        assert_eq!(result.code, 0, "{}", result.stderr);
        result.json()
    }

    fn inbox_url(&self) -> String {
        self.inbox()["inbox"].as_str().expect("an inbox URL").to_string()
    }

    fn items(&self, inbox: &str) -> Vec<Value> {
        get_json(&format!("{inbox}api/items"))["items"].as_array().expect("items").clone()
    }

    fn verify(&self, root: &Path) -> i32 {
        let repo = root.to_string_lossy().into_owned();
        self.run_bounded(&binary(), &["verify", "--repo", &repo], 30).code
    }

    fn ask(&self, args: &[&str]) -> (Proc, String, Value) {
        let mut all = vec!["ask"];
        all.extend_from_slice(args);
        let process = self.start(&all, None);
        let socket = self.home.join("senpai.sock");
        let inbox = wait_for(10.0, "the service", || {
            if !socket.exists() {
                return None;
            }
            self.inbox()["inbox"].as_str().filter(|s| !s.is_empty()).map(str::to_string)
        });
        let item = wait_for(10.0, "the question", || self.items(&inbox).first().cloned());
        (process, inbox, item)
    }

    fn call(&self, message: Value) -> Value {
        socket_call(&self.home, message)
    }

    fn prepend_path(&mut self, dir: &Path) {
        let current = self.env.get("PATH").cloned().unwrap_or_else(|| std::env::var("PATH").unwrap_or_default());
        self.set("PATH", format!("{}:{current}", dir.display()));
    }

    fn bin_dir(&self) -> PathBuf {
        let dir = self.temp().join("bin");
        std::fs::create_dir_all(&dir).expect("create bin");
        dir
    }

    /// A `rex` that records its arguments; `split --json` makes block:page.
    fn fake_rex(&mut self, exit_code: i32, pane_stays: bool) -> PathBuf {
        let bin_dir = self.bin_dir();
        let record = self.temp().join("rex-calls");
        let stays = if pane_stays { "1" } else { "0" };
        fakes::install(
            &bin_dir,
            "rex",
            "rex",
            &[
                ("FAKE_RECORD", record.to_string_lossy().into_owned()),
                ("FAKE_EXIT", exit_code.to_string()),
                ("FAKE_PANE_STAYS", stays.to_string()),
            ],
        );
        self.prepend_path(&bin_dir);
        self.set("REX_SESSION", "session:test");
        self.set("REX_BLOCK", "block:agent");
        record
    }

    /// A `tern` that records each browser op and answers like Tern does.
    fn fake_tern(&mut self, mode: &str) -> PathBuf {
        let bin_dir = self.bin_dir();
        let record = self.temp().join("tern-ops");
        fakes::install(
            &bin_dir,
            "tern",
            "tern",
            &[("FAKE_RECORD", record.to_string_lossy().into_owned()), ("FAKE_MODE", mode.to_string())],
        );
        self.prepend_path(&bin_dir);
        self.set(TERN_ENV, "1234");
        record
    }

    fn fake_terminal_browser(&mut self) -> PathBuf {
        let program = script(&self.bin_dir().join("terminal-browser"), "#!/bin/sh\nexit 0\n");
        self.set(TERMINAL_BROWSER_ENV, program.to_string_lossy().into_owned());
        program
    }
}

impl Drop for Case {
    fn drop(&mut self) {
        for binary in &self.stop_with {
            self.stop_service(binary);
        }
        self.stop_service(&binary());
    }
}

fn approve() -> Value {
    json!({"decision": "approve", "annotations": []})
}

// -- reviews -----------------------------------------------------------------

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x01\0\0\0\x01\x08\x02\0\0\0\x90wS\xde\0\0\0\x0cIDATx\x9cc\x60\xe7\xe0\x04\0\x002\0\x19\x8f\xe4\x1d\x06\0\0\0\0IEND\xaeB\x60\x82";

fn screenshot_inputs(case: &Case, root: &Path) -> (PathBuf, PathBuf, Value) {
    let images = case.temp().join("screens");
    std::fs::DirBuilder::new().mode(0o700).create(&images).expect("private screenshot directory");
    for name in ["before.png", "after.png"] {
        std::fs::write(images.join(name), PNG).expect("write PNG");
    }
    let preflight = case.run_bounded(&binary(), &["preflight", "--criterion", "ship it", "--repo", root.to_str().unwrap()], 30);
    assert_eq!(0, preflight.code, "{}", preflight.stderr);
    let guide = case.temp().join("guide.json");
    let value = json!({"version": 1, "fingerprint": preflight.json()["fingerprint"], "summary": "Show a result", "before": "Before", "after": "After", "chapters": [], "ui": {"scenario": "Open the import preview"}});
    write(&guide, &value.to_string());
    (images, guide, value)
}

fn screenshots_are_frozen_and_scoped_in_either_html_mode() {
    for inbox in [false, true] {
        let mut case = Case::new();
        case.set(INBOX_ENV, if inbox { "1" } else { "0" });
        let root = case.repo("visual");
        let (images, guide, mut value) = screenshot_inputs(&case, &root);
        if inbox {
            value["ui"]["before_unavailable"] = json!("The screen is new");
            write(&guide, &value.to_string());
            std::fs::remove_file(images.join("before.png")).unwrap();
        }
        let recovery = case.temp().join("recovery");
        let url_file = recovery.join("browser-url.txt");
        let args = ["review", "--criterion", "ship it", "--repo", root.to_str().unwrap(), "--guide", guide.to_str().unwrap(),
            "--ui-screenshots", images.to_str().unwrap(), "--recovery-dir", recovery.to_str().unwrap()];
        let mut process = case.start(&args, None);
        let url = wait_for(10.0, "the review URL", || {
            if !process.running() { panic!("{}", process.communicate().stderr); }
            std::fs::read_to_string(&url_file).ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
        });
        let (address, _) = split_url(&url);
        let page = get(&url);
        assert!(page.header("Content-Security-Policy").unwrap().contains("img-src 'self'"));
        let payload = get_json(&format!("{url}api/review"));
        assert_eq!(value["ui"], payload["guide"]["ui"]);
        assert!(payload.get("screenshots").is_none());
        std::fs::write(images.join("after.png"), b"replaced").unwrap();
        let after = get(&format!("{url}api/screenshots/after.png"));
        assert_eq!(200, after.status);
        assert_eq!(Some("image/png"), after.header("content-type"));
        assert_eq!(Some("no-store"), after.header("cache-control"));
        assert_eq!(Some("nosniff"), after.header("x-content-type-options"));
        assert_eq!(PNG, after.body);
        assert_eq!(404, get(&format!("http://{address}/wrong-token/api/screenshots/after.png")).status);
        assert_eq!(404, get(&format!("{url}api/screenshots/other.png")).status);
        let before = get(&format!("{url}api/screenshots/before.png"));
        assert_eq!(if inbox { 404 } else { 200 }, before.status);
        if !inbox { assert_eq!(PNG, before.body); }
        assert_eq!(204, post_status(&format!("{url}api/decision"), &approve()));
        let (code, result, stderr) = process.finish();
        assert_eq!(0, code, "{stderr}");
        assert_eq!(result.unwrap()["decision"], "approve");
        let status = case.run_bounded(&binary(), &["status", "--repo", root.to_str().unwrap()], 30);
        assert_eq!(0, status.code, "{}", status.stderr);
        assert_eq!(value["fingerprint"], status.json()["fingerprint"]);
        for name in ["request.json", "process.json", "result.json"] {
            assert!(!read(&recovery.join(name)).contains("89504e470d0a1a0a"), "PNG bytes in {name}");
        }
    }
}

fn screenshot_preflight_rejects_invalid_inputs_without_opening_review() {
    use std::os::unix::fs::symlink;

    let case = Case::new();
    let root = case.repo("visual");
    let (images, guide, _) = screenshot_inputs(&case, &root);
    let args = ["preflight", "--criterion", "ship it", "--repo", root.to_str().unwrap(), "--guide", guide.to_str().unwrap(),
        "--ui-screenshots", images.to_str().unwrap()];
    let preflight = || case.run_bounded(&binary(), &args, 30);
    assert_eq!(0, preflight().code);
    let after = images.join("after.png");
    let wider = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x02\0\0\0\x01\x08\x02\0\0\0\x7b\x40\xe8\xdd\0\0\0\x0dIDATx\x9cc\xe0\xe2\xe6\x01\x22\0\0\xea\0\x43\xc3\xcd\xbc\x98\0\0\0\0IEND\xae\x42\x60\x82";
    std::fs::write(&after, wider).unwrap();
    let mismatch = preflight();
    assert_eq!(2, mismatch.code);
    assert!(mismatch.stderr.contains("matching dimensions"), "{}", mismatch.stderr);
    let mut corrupt = PNG.to_vec();
    corrupt[45] ^= 1;
    std::fs::write(&after, corrupt).unwrap();
    let malformed = preflight();
    assert_eq!(2, malformed.code);
    assert!(malformed.stderr.contains("must be a static PNG"), "{}", malformed.stderr);
    std::fs::remove_file(&after).unwrap();
    symlink(images.join("before.png"), &after).unwrap();
    assert_eq!(2, preflight().code, "a file symlink is not a captured image");
    let no_directory = case.run_bounded(&binary(), &args[..args.len() - 2], 30);
    assert_eq!(2, no_directory.code);
    assert!(!case.home.join("senpai.sock").exists());
}

fn scenario_inputs(case: &Case, root: &Path) -> (PathBuf, PathBuf, Value) {
    let (images, guide, mut value) = screenshot_inputs(case, root);
    for name in ["before.png", "after.png"] {
        std::fs::remove_file(images.join(name)).unwrap();
    }
    for name in ["1-before.png", "1-after.png", "2-before.png", "2-after.png", "3-after.png"] {
        std::fs::write(images.join(name), PNG).expect("write PNG");
    }
    value["ui"] = json!([{"scenario": "Empty state"}, {"scenario": "Row 2 invalid"},
        {"scenario": "New export dialog", "before_unavailable": "The dialog is new"}]);
    write(&guide, &value.to_string());
    (images, guide, value)
}

fn screenshot_scenarios_serve_each_numbered_pair() {
    for inbox in [false, true] {
        let mut case = Case::new();
        case.set(INBOX_ENV, if inbox { "1" } else { "0" });
        let root = case.repo("visual");
        let (images, guide, value) = scenario_inputs(&case, &root);
        let recovery = case.temp().join("recovery");
        let url_file = recovery.join("browser-url.txt");
        let args = ["review", "--criterion", "ship it", "--repo", root.to_str().unwrap(), "--guide", guide.to_str().unwrap(),
            "--ui-screenshots", images.to_str().unwrap(), "--recovery-dir", recovery.to_str().unwrap()];
        let mut process = case.start(&args, None);
        let url = wait_for(10.0, "the review URL", || {
            if !process.running() { panic!("{}", process.communicate().stderr); }
            std::fs::read_to_string(&url_file).ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
        });
        assert_eq!(value["ui"], get_json(&format!("{url}api/review"))["guide"]["ui"]);
        for name in ["1-before.png", "1-after.png", "2-before.png", "2-after.png", "3-after.png"] {
            let image = get(&format!("{url}api/screenshots/{name}"));
            assert_eq!((200, PNG), (image.status, image.body.as_slice()), "{name}");
        }
        for name in ["3-before.png", "4-after.png", "0-after.png", "before.png", "after.png", "01-after.png"] {
            assert_eq!(404, get(&format!("{url}api/screenshots/{name}")).status, "{name}");
        }
        assert_eq!(204, post_status(&format!("{url}api/decision"), &approve()));
        let (code, _, stderr) = process.finish();
        assert_eq!(0, code, "{stderr}");
    }
}

fn screenshot_scenarios_preflight_needs_each_numbered_file() {
    let case = Case::new();
    let root = case.repo("visual");
    let (images, guide, _) = scenario_inputs(&case, &root);
    let args = ["preflight", "--criterion", "ship it", "--repo", root.to_str().unwrap(), "--guide", guide.to_str().unwrap(),
        "--ui-screenshots", images.to_str().unwrap()];
    let preflight = || case.run_bounded(&binary(), &args, 30);
    assert_eq!(0, preflight().code, "{}", preflight().stderr);
    std::fs::remove_file(images.join("2-after.png")).unwrap();
    let missing = preflight();
    assert_eq!(2, missing.code);
    assert!(missing.stderr.contains("2-after.png"), "{}", missing.stderr);
    std::fs::write(images.join("2-after.png"), PNG).unwrap();
    std::fs::write(images.join("3-before.png"), PNG).unwrap();
    assert_eq!(0, preflight().code, "a before for a scenario without a baseline is ignored");
}

fn review_is_decided_through_the_inbox() {
    let case = Case::new();
    let root = case.repo("one");
    let (mut process, url) = case.review(&root);
    let inbox = case.inbox_url();
    let items = case.items(&inbox);
    assert_eq!(items.len(), 1, "{items:?}");
    let item = &items[0];
    assert_eq!(item["kind"], "diff");
    assert_eq!(item["title"], "ship it");
    assert_eq!(item["places"], json!([root.to_string_lossy()]));
    assert!(url.ends_with(item["url"].as_str().expect("a url")), "{url} {item}");
    let payload = get_json(&format!("{url}api/review"));
    assert_eq!(payload["repositories"][0]["files"][0]["path"], "notes.txt");
    assert_eq!(post_status(&format!("{url}api/decision"), &approve()), 204);
    let (code, result, err) = process.finish();
    assert_eq!(code, EXIT_OK, "{err}");
    assert_eq!(result.expect("a result")["decision"], "approve");
    assert_eq!(case.verify(&root), EXIT_OK);
    assert_eq!(case.items(&inbox), Vec::<Value>::new());
}

fn two_reviews_are_decided_independently() {
    let case = Case::new();
    let (first, second) = (case.repo("first"), case.repo("second"));
    let (mut first_process, first_url) = case.review_with(&first, "first change");
    let (mut second_process, second_url) = case.review_with(&second, "second change");
    let inbox = case.inbox_url();
    assert_eq!(first_url.split('/').nth(2), second_url.split('/').nth(2), "one service hosts both");
    let mut titles: Vec<String> = case.items(&inbox).iter().map(|i| i["title"].as_str().unwrap_or("").to_string()).collect();
    titles.sort();
    assert_eq!(titles, strings(&["first change", "second change"]));
    let feedback = json!({"decision": "request-changes",
                          "annotations": [{"text": "split this", "target": {"scope": "review"}}]});
    assert_eq!(post_status(&format!("{second_url}api/decision"), &feedback), 204);
    let (code, result, _) = second_process.finish();
    assert_eq!((code, result.expect("a result")["decision"].clone()), (EXIT_NOT_APPROVED, json!("request-changes")));
    let titles: Vec<Value> = case.items(&inbox).iter().map(|i| i["title"].clone()).collect();
    assert_eq!(titles, vec![json!("first change")]);
    assert_eq!(post_status(&format!("{first_url}api/decision"), &approve()), 204);
    let (code, result, _) = first_process.finish();
    assert_eq!((code, result.expect("a result")["decision"].clone()), (EXIT_OK, json!("approve")));
    assert_eq!(case.verify(&first), EXIT_OK);
    assert_ne!(case.verify(&second), EXIT_OK);
}

fn document_review_through_the_inbox() {
    let case = Case::new();
    let document = case.temp().join("plan.md");
    write(&document, "# Plan\n\nDo the thing.\n");
    let url_file = case.temp().join("doc.url");
    let doc = document.to_string_lossy().into_owned();
    let mut process =
        case.start(&["review-doc", "--doc", &doc, "--criterion", "approve the plan"], Some(&url_file));
    let url = wait_for(10.0, "the document URL", || {
        std::fs::read_to_string(&url_file).ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
    });
    let inbox = case.inbox_url();
    let items = case.items(&inbox);
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!((items[0]["kind"].clone(), items[0]["places"].clone()), (json!("document"), json!([doc])));
    let comment = json!({"text": "say which thing", "target": {"scope": "line", "path": doc,
                                                               "start_line": 3, "end_line": 3}});
    assert_eq!(
        post_status(&format!("{url}api/doc-decision"), &json!({"decision": "request-changes", "annotations": [comment]})),
        204
    );
    let (code, result, err) = process.finish();
    assert_eq!(code, EXIT_NOT_APPROVED, "{err}");
    assert_eq!(result.expect("a result")["annotations"][0]["target"]["start_line"], 3);
}

fn closing_the_page_keeps_the_review_waiting() {
    let case = Case::new();
    let (mut process, url) = case.review(&case.repo("one"));
    let page = get(&url);
    assert_eq!(page.status, 200, "{}", page.text());
    assert_eq!(post_status(&format!("{url}api/closing?page=1"), &json!({})), 204);
    sleep(6.0);
    assert!(process.running());
    assert_eq!(case.items(&case.inbox_url()).len(), 1);
}

fn draft(root: &Path, line: i64, text: &str) -> Value {
    let target = json!({"scope": "line", "repository": root.canonicalize().unwrap(), "path": "notes.txt", "side": "new", "start_line": line, "end_line": line});
    let thread = json!({"id": "one", "resolved": false, "text": text, "target": target});
    json!({"threads": [thread], "comment": "Almost there", "typed": {"text": "Half a sent", "target": target}})
}

fn activate(url: &str) -> Value {
    let made = post(&format!("{url}api/activate"), &json!({}));
    assert_eq!(made.status, 200, "{}", made.text());
    assert_eq!(made.header("cache-control"), Some("no-store"));
    made.json()
}

fn an_unsent_draft_waits_for_the_next_page_of_the_review() {
    let case = Case::new();
    let root = case.repo("one");
    let (mut process, url) = case.review(&root);
    assert_eq!(activate(&url), json!({"turn": 1, "stamp": null, "draft": null}));
    let written = draft(&root, 2, "Rename </script> this");
    assert_eq!(post_status(&format!("{url}api/draft?turn=1&number=1"), &written), 204);
    assert_eq!(post_status(&format!("{url}api/closing?page=1"), &json!({})), 204);
    assert!(!get(&url).text().contains("Rename"), "the draft is data, never a part of the page");
    assert_eq!(activate(&url), json!({"turn": 2, "stamp": [1, 1], "draft": written}));
    let (_other, other_url) = case.review(&case.repo("two"));
    assert_eq!(activate(&other_url)["draft"], json!(null), "each review has its own draft");
    assert!(process.running());
}

fn an_overtaken_draft_replaces_no_newer_one() {
    let case = Case::new();
    let root = case.repo("one");
    let (_process, url) = case.review(&root);
    activate(&url);
    let send = |turn: u64, number: u64, text: &str| post_status(&format!("{url}api/draft?turn={turn}&number={number}"), &draft(&root, 2, text));
    assert_eq!([send(1, 2, "Newest"), send(1, 1, "Overtaken"), send(1, 2, "Twice")], [204, 409, 409]);
    assert_eq!(activate(&url), json!({"turn": 2, "stamp": [1, 2], "draft": draft(&root, 2, "Newest")}));
    assert_eq!(send(1, 3, "From the turn before"), 423);
    assert_eq!(send(2, 1, "A new turn starts again at one"), 204);
}

fn a_malformed_draft_changes_nothing() {
    let case = Case::new();
    let root = case.repo("one");
    let (_process, url) = case.review(&root);
    let address = format!("{url}api/draft?turn=1&number=2");
    let kept = draft(&root, 2, "Rename this");
    activate(&url);
    assert_eq!(post_status(&address.replace("=2", "=1"), &kept), 204);
    let changed = |change: &dyn Fn(&mut Value)| {
        let mut value = draft(&root, 2, "Something else");
        change(&mut value);
        value
    };
    for wrong in [
        json!(null),
        json!([]),
        changed(&|d| d["comment"] = json!(3)),
        changed(&|d| d["threads"] = json!("none")),
        changed(&|d| d["threads"][0]["id"] = json!(1)),
        changed(&|d| d["threads"][0]["resolved"] = json!("no")),
        changed(&|d| d["threads"][0]["target"]["path"] = json!("other.txt")),
        changed(&|d| d["threads"][0]["target"]["end_line"] = json!(99)),
        changed(&|d| d["typed"]["target"]["end_line"] = json!(99)),
        changed(&|d| d["typed"] = json!("Half")),
    ] {
        assert_eq!(post_status(&address, &wrong), 400, "{wrong}");
    }
    assert_eq!(post_bytes(&address, b"{\"threads\": [").status, 400);
    assert_eq!(post_status(&address, &changed(&|d| d["comment"] = json!("x".repeat(300_000)))), 413);
    assert_eq!(post_status(&address.replace("/api/", "x/api/"), &changed(&|_| ())), 404, "only the address of the review takes a draft");
    for unnumbered in ["", "&number=", "&number=-1", "&number=two"] {
        assert_eq!(post_status(&format!("{url}api/draft?turn=1{unnumbered}"), &changed(&|_| ())), 400, "{unnumbered}");
    }
    assert_eq!(activate(&url)["draft"], kept);
}

fn only_the_page_that_was_opened_last_changes_the_review() {
    let case = Case::new();
    let root = case.repo("one");
    let (mut process, url) = case.review(&root);
    let to = |action: &str, turn: &str| format!("{url}api/{action}?turn={turn}&number=9");
    let (first, second) = (draft(&root, 2, "Of the first page"), draft(&root, 2, "Of the second page"));
    activate(&url);
    assert_eq!(post_status(&to("draft", "1"), &first), 204);
    assert_eq!(activate(&url)["draft"], first);
    let feedback = json!({"decision": "request-changes", "annotations": [{"text": "Split this", "target": {"scope": "review"}}]});
    let cancel = json!({"decision": "cancelled", "annotations": []});
    let ask = json!({"id": "a", "text": "Why?", "about": {"scope": "review"}});
    for turn in ["1", "", "0", "3", "two"] {
        assert_eq!(post_status(&to("draft", turn), &second), 423, "{turn}");
        for decision in [&approve(), &feedback, &cancel] {
            assert_eq!(post_status(&to("decision", turn), decision), 423, "{turn} {decision}");
        }
        assert_eq!(post_status(&to("ask", turn), &ask), 423);
        assert_eq!(post_status(&to("take-back", turn), &json!({"number": 1})), 423);
    }
    assert_eq!(post_status(&format!("{url}api/decision"), &approve()), 423, "a caller without a turn is not the active page");
    sleep(0.4);
    assert!(process.running(), "a paused page decides nothing");
    assert_eq!(case.verify(&root), EXIT_NOT_APPROVED);
    assert_eq!(get(&format!("{url}api/questions")).json()["turn"], 2);

    get(&url);
    assert_eq!(post_status(&to("draft", "2"), &second), 204, "a preload takes the review from nobody");
    assert_eq!(activate(&url)["draft"], second);
    assert_eq!(post_status(&to("decision", "1"), &approve()), 423, "a decision from before the pause never counts, also when its page continues");
    assert_eq!(post_status(&to("draft", "2"), &second), 423);
    assert_eq!(post_status(&to("decision", "3"), &approve()), 204);
    assert_eq!(process.finish().0, EXIT_OK);
}

fn a_draft_never_changes_the_review_and_ends_with_it() {
    let case = Case::new();
    let root = case.repo("one");
    let (mut process, url) = case.review(&root);
    activate(&url);
    let address = format!("{url}api/draft?turn=1&number=1");
    let mut sly = draft(&root, 2, "A secret remark");
    sly["decision"] = json!("approve");
    let before = get(&format!("{url}api/review")).body;
    assert_eq!(post_status(&address, &sly), 204);
    assert_eq!(get(&format!("{url}api/review")).body, before);
    sleep(0.4);
    assert!(process.running(), "a draft decides nothing");
    assert_eq!(case.verify(&root), EXIT_NOT_APPROVED);
    let files = run(Command::new("grep").args(["-rl", "A secret remark"]).arg(case.temp()));
    assert_eq!(files.stdout, "", "a draft is only in memory");

    assert_eq!(post_status(&format!("{url}api/decision?turn=1"), &approve()), 204);
    let (code, result, err) = process.finish();
    assert_eq!(code, EXIT_OK, "{err}");
    assert_eq!(result.unwrap()["annotations"], json!([]));
    let after = post(&format!("{url}api/activate"), &json!({}));
    assert!(after.status >= 400 && !after.text().contains("A secret remark"), "{}", after.text());
    assert!(post_status(&address, &sly) >= 400, "a decided review takes no draft");
}

fn a_one_off_page_keeps_no_draft() {
    let mut case = Case::new();
    case.set(INBOX_ENV, "0");
    let root = case.repo("one");
    let (_process, url) = case.review(&root);
    assert!(get(&url).text().contains("\"keepsDraft\":false"));
    assert_eq!(post_status(&format!("{url}api/activate"), &json!({})), 404);
    assert_eq!(post_status(&format!("{url}api/draft?turn=1&number=1"), &draft(&root, 2, "Rename this")), 404);
}

fn invalid_decision_is_rejected_and_the_review_keeps_waiting() {
    let case = Case::new();
    let (mut process, url) = case.review(&case.repo("one"));
    assert_eq!(
        post_status(&format!("{url}api/decision"), &json!({"decision": "request-changes", "annotations": []})),
        400
    );
    assert!(process.running());
}

fn page_lifetime_still_applies() {
    let mut case = Case::new();
    case.set(TIMEOUT_ENV, "0");
    case.set(LIFETIME_ENV, "1");
    let (mut process, url) = case.review(&case.repo("one"));
    let page = get(&url);
    assert_eq!(page.status, 200, "{}", page.text());
    let (code, result, _) = process.finish();
    assert_eq!((code, result.expect("a result")["decision"].clone()), (EXIT_NOT_APPROVED, json!("cancelled")));
}

fn unopened_page_is_cancelled_after_the_idle_limit() {
    let mut case = Case::new();
    case.set(TIMEOUT_ENV, "0");
    case.set(IDLE_ENV, "1");
    let (mut process, _) = case.review(&case.repo("one"));
    let (code, result, _) = process.finish();
    assert_eq!((code, result.expect("a result")["decision"].clone()), (EXIT_NOT_APPROVED, json!("cancelled")));
}

fn left_seconds(case: &Case) -> f64 {
    let items = case.call(json!({"op": "items"}));
    items["items"][0]["left"].as_f64().unwrap_or_else(|| panic!("no left in {items}"))
}

fn items_say_how_long_until_a_review_is_cancelled() {
    let mut case = Case::new();
    case.set(LIFETIME_ENV, "600");
    case.set(IDLE_ENV, "120");
    let (mut process, url) = case.review(&case.repo("one"));
    let unopened = left_seconds(&case);
    assert!((100.0..=120.0).contains(&unopened), "{unopened}");
    assert_eq!(get(&url).status, 200);
    let opened = left_seconds(&case);
    assert!((580.0..=600.0).contains(&opened), "{opened}");
    process.kill();
}

fn review_limits_default_to_an_hour() {
    let case = Case::new();
    let (mut process, _) = case.review(&case.repo("one"));
    let left = left_seconds(&case);
    assert!((3580.0..=3600.0).contains(&left), "{left}");
    process.kill();
}

fn inbox_json_lists_waiting_reviews_without_starting_a_service() {
    let case = Case::new();
    let empty = case.run_bounded(&binary(), &["inbox", "--json"], 10);
    assert_eq!((empty.code, empty.stdout.trim()), (EXIT_OK, r#"{"items":[]}"#), "{}", empty.stderr);
    assert!(!case.home.join("senpai.sock").exists(), "inbox --json started a service");

    let (mut process, url) = case.review(&case.repo("one"));
    let listed = case.run_bounded(&binary(), &["inbox", "--json"], 10);
    assert_eq!(listed.code, EXIT_OK, "{}", listed.stderr);
    let value: Value = serde_json::from_str(&listed.stdout).expect("JSON");
    let items = value["items"].as_array().expect("items");
    assert_eq!(items.len(), 1, "{value}");
    assert_eq!(items[0]["url"], json!(url), "{value}");
    assert!(items[0]["left"].as_i64().is_some(), "{value}");
    assert_eq!(value["inbox"], json!(case.inbox_url()), "{value}");
    process.kill();
}

fn decision_after_the_review_ended_is_refused() {
    let case = Case::new();
    let (mut process, url) = case.review(&case.repo("one"));
    assert_eq!(post_status(&format!("{url}api/decision"), &approve()), 204);
    process.finish();
    let refused = post(&format!("{url}api/decision"), &approve());
    assert_eq!(refused.status, 409);
    assert!(refused.text().contains("no longer waiting"), "{}", refused.text());
}

fn answer_to_approval(url: &str, place: &str) -> Value {
    assert_eq!(post_status(&format!("{url}api/{place}"), &approve()), 204);
    get_json(&format!("{url}api/outcome"))
}

fn a_recorded_approval_reaches_the_page() {
    let case = Case::new();
    let root = case.repo("one");
    let (mut process, url) = case.review(&root);
    assert_eq!(answer_to_approval(&url, "decision"), json!({"state": "recorded"}));
    let newest = ledger(&root).last().cloned().expect("an entry");
    assert_eq!((newest["state"].clone(), newest["decision"].clone()), (json!("approved"), json!("approve")));
    assert_eq!(process.finish().0, EXIT_OK);
    assert_eq!(get_json(&format!("{url}api/outcome")), json!({"state": "recorded"}), "a second look says the same");
}

fn an_approval_of_changed_code_is_refused_on_the_page() {
    let case = Case::new();
    let root = case.repo("one");
    let (mut process, url) = case.review(&root);
    write(&root.join("notes.txt"), "one\nthree\n");
    assert_eq!(answer_to_approval(&url, "decision"), json!({"state": "refused", "reason": "The code changed while the review was open."}));
    let (code, result, err) = process.finish();
    assert_eq!((code, result), (EXIT_ERROR, None));
    assert!(err.contains("changed while the human was deciding; run the review again"), "{err}");
    assert_eq!(ledger(&root).last().expect("an entry")["state"], "error");
}

fn an_approval_of_a_changed_document_is_refused_on_the_page() {
    let case = Case::new();
    let (plan, url_file) = (case.temp().join("plan.md"), case.temp().join("plan.url"));
    write(&plan, "# Plan\n");
    let args = ["review-doc", "--criterion", "approve the plan", "--doc", plan.to_str().unwrap()];
    let mut process = case.start(&args, Some(&url_file));
    let url = wait_for_line(&url_file, 10.0);
    write(&plan, "# Another plan\n");
    assert_eq!(answer_to_approval(&url, "doc-decision"), json!({"state": "refused", "reason": "The document changed while the review was open."}));
    assert_eq!(process.finish().0, EXIT_ERROR);
}

fn an_approval_that_cannot_be_recorded_is_refused_on_the_page() {
    let case = Case::new();
    let root = case.repo("one");
    let (mut process, url) = case.review(&root);
    let ledger = git_common_dir(&root).join(LEDGER_NAME);
    std::fs::remove_file(&ledger).unwrap();
    std::fs::create_dir(&ledger).unwrap();
    let answer = answer_to_approval(&url, "decision");
    assert_eq!(answer["state"], "refused");
    assert_eq!(answer["reason"], "The approval ledger could not be written. The details are in the terminal of your agent.");
    let (code, _, err) = process.finish();
    assert_eq!(code, EXIT_ERROR);
    assert!(err.contains("unable to append to the approval ledger"), "{err}");
}

fn has_no_outcome_yet(url: &str) -> bool {
    use std::io::{Read, Write};
    let (address, path) = split_url(url);
    let mut stream = std::net::TcpStream::connect(&address).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
    stream.write_all(format!("GET {path}api/outcome HTTP/1.1\r\nHost: {address}\r\n\r\n").as_bytes()).unwrap();
    stream.read(&mut [0; 1]).is_err_and(|e| matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut))
}

fn an_approval_whose_client_died_is_never_recorded() {
    let case = Case::new();
    let (mut process, url) = case.review(&case.repo("one"));
    process.signal(libc::SIGSTOP);
    assert_eq!(post_status(&format!("{url}api/decision"), &approve()), 204);
    process.kill();
    process.communicate();
    assert!(has_no_outcome_yet(&url));
}

fn request_changes() -> Value {
    json!({"decision": "request-changes", "annotations": [{"text": "Sell mugs instead", "target": {"scope": "review"}}]})
}

fn answer_to_changes(url: &str, place: &str) -> Value {
    assert_eq!(post_status(&format!("{url}api/{place}"), &request_changes()), 204);
    get_json(&format!("{url}api/outcome"))
}

fn recorded_changes_reach_the_page() {
    let case = Case::new();
    let root = case.repo("one");
    let (mut process, url) = case.review(&root);
    assert_eq!(answer_to_changes(&url, "decision"), json!({"state": "recorded"}));
    assert_eq!(ledger(&root).last().expect("an entry")["annotations"][0]["text"], "Sell mugs instead");
    assert_eq!(process.finish().0, EXIT_NOT_APPROVED);
}

fn changes_requested_on_changed_code_still_count() {
    let case = Case::new();
    let root = case.repo("one");
    let (mut process, url) = case.review(&root);
    write(&root.join("notes.txt"), "one\nthree\n");
    assert_eq!(answer_to_changes(&url, "decision"), json!({"state": "recorded"}));
    let (code, result, _) = process.finish();
    assert_eq!(code, EXIT_NOT_APPROVED);
    assert_eq!(result.expect("a result")["annotations"][0]["text"], "Sell mugs instead");
}

fn changes_that_cannot_be_recorded_are_refused_on_the_page() {
    let case = Case::new();
    let plan = case.temp().join("plan.md");
    write(&plan, "# Plan\n");
    let url_file = case.temp().join("plan.url");
    let mut process = case.start(&["review-doc", "--criterion", "approve the plan", "--doc", plan.to_str().unwrap()], Some(&url_file));
    let url = wait_for_line(&url_file, 10.0);
    let ledger = case.temp().join(LEDGER_NAME);
    std::fs::remove_file(&ledger).unwrap();
    std::fs::create_dir(&ledger).unwrap();
    let answer = answer_to_changes(&url, "doc-decision");
    assert_eq!(answer, json!({"state": "refused", "reason": "The approval ledger could not be written. The details are in the terminal of your agent."}));
    assert_eq!(process.finish().0, EXIT_ERROR);
}

fn changes_whose_client_died_are_never_recorded() {
    let case = Case::new();
    let (mut process, url) = case.review(&case.repo("one"));
    process.signal(libc::SIGSTOP);
    assert_eq!(post_status(&format!("{url}api/decision"), &request_changes()), 204);
    process.kill();
    process.communicate();
    assert!(has_no_outcome_yet(&url));
}

fn a_reviewer_without_a_client_never_says_approved() {
    let case = Case::new();
    let root = case.repo("one");
    let url_file = case.temp().join("one.url");
    let request = json!({"version": "1", "review_id": "r1", "criterion": "ship it", "repositories": [{"root": root}]}).to_string();
    let mut process = case.start(&["html-review", "--review", &request], Some(&url_file));
    let url = wait_for_line(&url_file, 10.0);
    assert_eq!(answer_to_approval(&url, "decision"), json!({"state": "unknown"}));
    assert_eq!(process.finish().0, EXIT_OK);
}

fn an_answer_from_a_replaced_binary_keeps_the_service() {
    use std::io::{Read, Write};
    let case = Case::new();
    let inbox = case.inbox_url();
    let mut stream = std::os::unix::net::UnixStream::connect(case.home.join("senpai.sock")).unwrap();
    stream.write_all(b"[\"review-ended\",{\"state\":\"recorded\"}]\n").unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    assert_eq!((answer.as_str(), case.inbox_url()), ("", inbox));
}

fn a_stuck_service_does_not_hold_the_command() {
    let mut case = Case::new();
    let root = case.repo("one");
    let mut service = case.start(&["serve"], None);
    wait_for(10.0, "the service", || case.home.join("senpai.sock").exists().then_some(()));
    service.signal(libc::SIGSTOP);
    let fails = script(&case.temp().join("fails"), "#!/bin/sh\nexit 1\n");
    case.set(REVIEWER_ENV, shell_quote(fails.to_str().unwrap()));
    let request = json!({"version": "1", "review_id": "r".repeat(40_000), "criterion": "ship it", "repositories": [{"root": root}]}).to_string();
    let result = case.run_bounded(&binary(), &["review", "--json", &request], 15);
    assert_eq!(result.code, EXIT_ERROR, "{}", result.stderr);
}

fn reviewer_then(case: &mut Case, after: &str) {
    let path = script(&case.temp().join("wrapped"), &format!("#!/bin/sh\n{} \"$@\"\n{after}\n", reviewer_launcher()));
    case.set(REVIEWER_ENV, shell_quote(path.to_str().unwrap()));
}

fn a_second_page_is_refused_while_the_first_decision_ends_the_review() {
    let notes = json!([{"text": "Sell mugs instead. ".repeat(300), "target": {"scope": "review"}}]);
    let [approve_late, request_late] = ["approve", "request-changes"].map(|decision| json!({"decision": decision, "annotations": notes}));
    let mut answers = vec![];
    for (first, second) in [(request_changes(), &approve_late), (request_changes(), &request_late), (approve(), &request_late)] {
        let mut case = Case::new();
        case.fake_rex(0, true);
        case.fake_terminal_browser();
        let bin = case.bin_dir();
        std::fs::rename(bin.join("rex"), bin.join("quick-rex")).unwrap();
        script(&bin.join("rex"), "#!/bin/sh\n[ \"$5\" = block.close ] && sleep 2\nexec quick-rex \"$@\"\n");
        let (mut process, url) = case.review(&case.repo("one"));
        let (address, path) = split_url(&url);
        let body = second.to_string();
        let head = format!("POST {path}api/decision HTTP/1.1\r\nHost: {address}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
        let (sent, rest) = body.split_at(2000);
        let decide_first = || {
            sleep(0.3);
            assert_eq!(post_status(&format!("{url}api/decision"), &first), 204);
            sleep(0.3);
        };
        let answer = http_in_parts(&address, format!("{head}{sent}").as_bytes(), decide_first, rest.as_bytes());
        answers.push(answer.status);
        process.finish();
    }
    assert_eq!(answers, [409, 409, 409]);
}

fn a_recorded_cancellation_does_not_confirm_a_request() {
    let mut case = Case::new();
    let cancels = r#"#!/bin/sh
SENPAI html-review "$@" >/dev/null
id=$(printf '%s' "$2" | sed 's/.*"review_id": *"\([^"]*\)".*/\1/')
printf '{"version":"1","review_id":"%s","decision":"cancelled","annotations":[]}\n' "$id"
"#;
    let path = script(&case.temp().join("cancels"), &cancels.replace("SENPAI", &shell_quote(&binary().to_string_lossy())));
    case.set(REVIEWER_ENV, shell_quote(path.to_str().unwrap()));
    let root = case.repo("one");
    let (mut process, url) = case.review(&root);
    assert_eq!(answer_to_changes(&url, "decision"), json!({"state": "unknown"}));
    assert_eq!(process.finish().0, EXIT_NOT_APPROVED);
    assert_eq!(ledger(&root).last().expect("an entry")["state"], "cancelled");
}

fn the_page_never_shows_the_output_of_the_reviewer() {
    let mut case = Case::new();
    reviewer_then(&mut case, "echo 'inbox at http://127.0.0.1:1/token/' >&2; exit 3");
    let (mut process, url) = case.review(&case.repo("one"));
    let answer = answer_to_approval(&url, "decision");
    assert_eq!(answer, json!({"state": "refused", "reason": "The reviewer program failed. The details are in the terminal of your agent."}));
    let (code, _, err) = process.finish();
    assert_eq!(code, EXIT_ERROR);
    assert!(err.contains("inbox at http://127.0.0.1:1/token/"), "{err}");
}

fn an_approval_after_which_the_time_ran_out_says_so() {
    let mut case = Case::new();
    case.set(TIMEOUT_ENV, "4");
    reviewer_then(&mut case, "sleep 20");
    let (mut process, url) = case.review(&case.repo("one"));
    let answer = answer_to_approval(&url, "decision");
    assert_eq!(answer, json!({"state": "refused", "reason": "The time limit of the review ended before the command could finish."}));
    let (code, _, err) = process.finish();
    assert_eq!(code, EXIT_ERROR);
    assert!(err.contains("the review timed out before a human decided"), "{err}");
}

/// Every build stops its idle service for an object of another build, and
/// drops a line that is no object.
fn the_answer_never_stops_a_service_of_another_build() {
    use std::io::BufRead;
    let mut case = Case::new();
    let root = case.repo("one");
    std::fs::DirBuilder::new().mode(0o700).create(&case.home).unwrap();
    let listener = UnixListener::bind(case.home.join("senpai.sock")).unwrap();
    case.set(REVIEWER_ENV, "false");
    let result = case.run_bounded(&binary(), &["review", "--criterion", "ship it", "--repo", root.to_str().unwrap()], 15);
    assert_eq!(result.code, EXIT_ERROR);
    let mut line = String::new();
    std::io::BufReader::new(listener.accept().unwrap().0).read_line(&mut line).unwrap();
    let message: Value = serde_json::from_str(&line).unwrap();
    assert_eq!((&message[0], &message[1]["state"]), (&json!("review-ended"), &json!("refused")), "{line}");
}

fn home_owned_by_another_user_is_refused() {
    let mut case = Case::new();
    case.set(HOME_ENV, "/usr");
    let result = case.run_bounded(&binary(), &["inbox"], 10);
    assert_eq!(result.code, EXIT_ERROR);
    assert!(result.stderr.contains("belongs to another user"), "{}", result.stderr);
    let stop = case.run_bounded(&binary(), &["serve", "--stop"], 10);
    assert_eq!(stop.code, EXIT_ERROR);
    assert!(stop.stderr.contains("belongs to another user"), "{}", stop.stderr);
}

fn interrupted_client_withdraws_its_review() {
    let case = Case::new();
    let (mut process, _) = case.review(&case.repo("one"));
    let inbox = case.inbox_url();
    assert_eq!(case.items(&inbox).len(), 1);
    process.signal(libc::SIGINT);
    let (code, result, _) = process.finish();
    assert_eq!((code, result), (EXIT_ERROR, None));
    wait_for(10.0, "the review to be withdrawn", || case.items(&inbox).is_empty().then_some(()));
}

fn killed_client_withdraws_its_review() {
    let case = Case::new();
    let (mut process, _) = case.review(&case.repo("one"));
    let inbox = case.inbox_url();
    process.kill();
    process.communicate();
    wait_for(10.0, "the review to be withdrawn", || case.items(&inbox).is_empty().then_some(()));
}

fn socket_path_too_long_fails_closed() {
    let mut case = Case::new();
    let home = case.temp().join("d".repeat(120));
    case.set(HOME_ENV, home.to_string_lossy().into_owned());
    let result = case.run_bounded(&binary(), &["inbox"], 10);
    assert_eq!(result.code, EXIT_ERROR);
    assert!(result.stderr.contains("too long"), "{}", result.stderr);
}

fn timed_out_client_withdraws_its_review() {
    let mut case = Case::new();
    case.set(TIMEOUT_ENV, "2");
    let (mut process, _) = case.review(&case.repo("one"));
    let inbox = case.inbox_url();
    let (code, _, err) = process.finish();
    assert_eq!(code, EXIT_ERROR);
    assert!(err.contains("timed out"), "{err}");
    wait_for(10.0, "the review to be withdrawn", || case.items(&inbox).is_empty().then_some(()));
}

fn stopped_service_fails_the_review_closed() {
    let case = Case::new();
    let root = case.repo("one");
    let (mut process, _) = case.review(&root);
    let stopped = case.run_bounded(&binary(), &["serve", "--stop"], 20);
    assert_eq!(stopped.json(), json!({"stopped": true}));
    let (code, result, err) = process.finish();
    assert_eq!((code, result), (EXIT_ERROR, None));
    assert!(err.contains("stopped before a decision"), "{err}");
    assert_ne!(case.verify(&root), EXIT_OK);
}

fn killed_service_fails_the_review_closed() {
    let case = Case::new();
    let root = case.repo("one");
    let (mut process, url) = case.review(&root);
    let port: u16 = url.split(':').nth(2).and_then(|r| r.split('/').next()).and_then(|p| p.parse().ok()).expect("a port");
    let lsof = run(Command::new("lsof").args(["-t", "-sTCP:LISTEN", &format!("-iTCP:{port}")]));
    let pid: i32 = lsof.stdout.split_whitespace().next().and_then(|p| p.parse().ok()).expect("the service pid");
    // SAFETY: kill(2) on the service this test started.
    unsafe {
        libc::kill(pid, libc::SIGKILL);
    }
    let (code, result, _) = process.finish();
    assert_eq!((code, result), (EXIT_ERROR, None));
    assert_ne!(case.verify(&root), EXIT_OK);
    assert_eq!(case.inbox()["pending"], 0, "a new service starts over the stale socket");
}

// -- waiting -----------------------------------------------------------------

/// A thread that sleeps has none, however busy the machine is, so this does
/// not depend on the load as CPU time does. Linux counts only the voluntary ones.
#[cfg(target_os = "macos")]
pub fn context_switches(pid: i32) -> i64 {
    // SAFETY: proc_taskinfo is plain data, and the call writes at most `size` bytes to it.
    unsafe {
        let mut info: libc::proc_taskinfo = std::mem::zeroed();
        let size = std::mem::size_of::<libc::proc_taskinfo>() as i32;
        let got = libc::proc_pidinfo(pid, libc::PROC_PIDTASKINFO, 0, (&mut info as *mut libc::proc_taskinfo).cast(), size);
        assert_eq!(got, size, "process {pid} has ended");
        i64::from(info.pti_csw)
    }
}

#[cfg(not(target_os = "macos"))]
pub fn context_switches(pid: i32) -> i64 {
    let threads = std::fs::read_dir(format!("/proc/{pid}/task")).unwrap_or_else(|e| panic!("process {pid} has ended: {e}"));
    let status = threads.filter_map(|thread| std::fs::read_to_string(thread.ok()?.path().join("status")).ok());
    let count = |text: String| text.lines().find_map(|l| l.strip_prefix("voluntary_ctxt_switches:")?.trim().parse::<i64>().ok());
    status.filter_map(count).sum()
}

fn children(pid: i32) -> Vec<i32> {
    let found = run(Command::new("pgrep").args(["-P", &pid.to_string()]));
    found.stdout.split_whitespace().filter_map(|pid| pid.parse().ok()).collect()
}

fn waiting_for_a_person_leaves_the_processor_alone() {
    const SECONDS: i64 = 5;
    const MOST: i64 = 3 * SECONDS;
    let mut case = Case::new();
    case.set(INBOX_ENV, "0");
    let (mut alone, _) = case.review(&case.repo("one"));
    case.set(INBOX_ENV, "1");
    let (mut queued, _) = case.review(&case.repo("two"));
    let mut asking = case.start(&["ask", "--question", "Open on Sunday?"], None);
    let inbox = case.inbox_url();
    wait_for(10.0, "the review and the question", || (case.items(&inbox).len() == 2).then_some(()));

    let log = read(&case.home.join("serve.log"));
    let service = log.split("(pid ").nth(1).and_then(|rest| rest.split(')').next()?.parse().ok()).expect("the service pid");
    let mut waiting = vec![("the service", service), ("the question", asking.pid())];
    for (client, reviewer, process) in
        [("the client", "the reviewer", &mut alone), ("the inbox client", "the inbox reviewer", &mut queued)]
    {
        waiting.push((client, process.pid()));
        let started = children(process.pid());
        assert_eq!(started.len(), 1, "{client} has one reviewer");
        waiting.push((reviewer, started[0]));
    }
    sleep(1.0);
    let before: Vec<i64> = waiting.iter().map(|(_, pid)| context_switches(*pid)).collect();
    sleep(SECONDS as f64);
    let woken: Vec<_> = waiting.iter().zip(before).map(|((name, pid), before)| (*name, context_switches(*pid) - before)).collect();
    assert!(woken.iter().all(|(_, count)| *count <= MOST), "more than {MOST} times in {SECONDS} s: {woken:?}");
}

fn a_reviewer_whose_client_died_before_it_started_ends() {
    let mut case = Case::new();
    let mut gone = Command::new("true").spawn().expect("start a process");
    gone.wait().expect("reap it");
    case.set("SENPAI_CLIENT_PID", gone.id().to_string());
    let plan = case.temp().join("plan.md");
    write(&plan, "# Plan\n");
    let request = json!({"version": "1", "review_id": "doc-1", "criterion": "clear", "kind": "document", "path": plan}).to_string();
    let review = |inbox: &str| {
        let mut command = case.command(&binary(), &["html-review", "--review-doc", &request]);
        run_with(command.env(INBOX_ENV, inbox), None, 20)
    };
    let alone = review("0");
    assert_eq!((alone.code, alone.json()["decision"].as_str()), (EXIT_OK, Some("cancelled")), "{}", alone.stderr);
    let queued = review("1");
    assert_eq!((queued.code, queued.stdout.as_str()), (EXIT_ERROR, ""), "{}", queued.stderr);
    let inbox = case.inbox_url();
    wait_for(10.0, "the review to be withdrawn", || case.items(&inbox).is_empty().then_some(()));
}

// -- the service -------------------------------------------------------------

fn concurrent_starts_share_one_service() {
    let case = Case::new();
    let mut processes: Vec<Proc> = (0..5).map(|_| case.start(&["inbox"], None)).collect();
    let urls: std::collections::BTreeSet<String> = processes
        .iter_mut()
        .map(|p| p.communicate().json()["inbox"].as_str().expect("an inbox URL").to_string())
        .collect();
    assert_eq!(urls.len(), 1, "{urls:?}");
}

fn service_files_are_private() {
    let case = Case::new();
    case.inbox();
    let mode = |p: &Path| std::fs::metadata(p).expect("stat").permissions().mode();
    assert_eq!(mode(&case.home) & 0o777, 0o700);
    assert_eq!(mode(&case.home.join("senpai.sock")) & 0o077, 0);
}

fn stale_socket_is_replaced() {
    let case = Case::new();
    std::fs::DirBuilder::new().mode(0o700).create(&case.home).expect("create home");
    let stale = UnixListener::bind(case.home.join("senpai.sock")).expect("bind");
    drop(stale);
    assert_eq!(case.inbox()["pending"], 0);
}

fn idle_service_exits() {
    let mut case = Case::new();
    case.set(SERVE_IDLE_ENV, "1");
    case.inbox();
    let socket = case.home.join("senpai.sock");
    wait_for(10.0, "the idle service to exit", || (!socket.exists()).then_some(()));
}

fn a_service_lives_long_enough_for_the_client_that_started_it() {
    let mut case = Case::new();
    case.set(SERVE_IDLE_ENV, "0.001");
    case.inbox();
}

/// `shutil.copy2`: the binary with its permissions and modification time.
fn copy_binary(target: &Path) {
    std::fs::copy(binary(), target).expect("copy the binary");
    let modified = std::fs::metadata(binary()).and_then(|m| m.modified()).expect("binary mtime");
    set_mtime(target, modified);
}

fn set_mtime(path: &Path, time: std::time::SystemTime) {
    let file = std::fs::File::options().write(true).open(path).expect("open the copy");
    file.set_modified(time).expect("set the mtime");
}

fn old_time() -> std::time::SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_000_000_000)
}

fn service_from_another_build_restarts_when_idle() {
    let mut case = Case::new();
    let old = case.temp().join("old-senpai");
    let new = case.temp().join("new-senpai");
    copy_binary(&old);
    copy_binary(&new);
    set_mtime(&old, old_time());
    case.stop_with = vec![old.clone(), new.clone()];
    let first = case.inbox_with(&old)["inbox"].clone();
    let second = case.inbox_with(&new)["inbox"].clone();
    assert_ne!(first, second);
}

fn service_from_another_build_with_pending_items_is_kept() {
    let mut case = Case::new();
    let old = case.temp().join("old-senpai");
    copy_binary(&old);
    set_mtime(&old, old_time());
    case.stop_with = vec![old.clone()];
    let mut asking = case.start_with(&["ask", "--question", "keep me?"], None, &old);
    let socket = case.home.join("senpai.sock");
    let inbox = wait_for(10.0, "the old service", || {
        if !(case.home.exists() && socket.exists()) {
            return None;
        }
        case.inbox_with(&old)["inbox"].as_str().filter(|s| !s.is_empty()).map(str::to_string)
    });
    wait_for(10.0, "the question", || (!case.items(&inbox).is_empty()).then_some(()));
    let result = case.run_bounded(&binary(), &["inbox"], 30);
    assert_eq!(result.code, EXIT_ERROR);
    assert!(result.stderr.contains("another build"), "{}", result.stderr);
    asking.kill();
    asking.communicate();
    case.stop_service(&old);
}

fn inbox_page_is_served() {
    let case = Case::new();
    let inbox = case.inbox_url();
    let response = get(&inbox);
    assert_eq!(response.status, 200);
    let page = response.text();
    assert!(page.contains("<title>senpai</title>") && !page.contains("__SENPAI_"), "{page}");
    let base_path = format!("/{}/", inbox.trim_end_matches('/').rsplit('/').next().expect("a token"));
    for (name, path) in [("For you", "#"), ("Running", "#/running")] {
        assert!(page.contains(&format!("href=\"{path}\"><span>{name}</span></a>")), "the menu opens {name}");
    }
    assert!(page.contains(&format!("const BASE = \"{base_path}\"")), "{page}");
    let without_nonces = |page: &str| page.split("nonce=\"").map(|part| part.split_once('"').map_or(part, |(_, rest)| rest).to_string()).collect::<Vec<_>>();
    assert_eq!(without_nonces(&page)[1..], without_nonces(&get(&format!("{inbox}work/")).text())[1..], "both addresses give one page");
    let policy = response.header("Content-Security-Policy").expect("a Content-Security-Policy");
    assert!(policy.contains("default-src 'none'"), "{policy}");
    let base = inbox.rsplitn(3, '/').nth(2).expect("a base URL");
    for path in ["/", "/wrong-token/", "/wrong-token/api/items", "/wrong-token/font/allo-latin-var.woff2"] {
        assert_eq!(get(&format!("{base}{path}")).status, 404, "{path}");
    }
    assert!(page.contains(&format!("src:url(\"{base_path}font/allo-latin-var.woff2\")")), "the inbox loads the bundled font");
    let font = get(&format!("{inbox}font/allo-latin-var.woff2"));
    assert_eq!(font.status, 200);
    assert_eq!(font.header("Content-Type"), Some("font/woff2"));
    let bundled = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/fonts/allo-latin-var.woff2")).expect("the bundled font");
    assert_eq!(font.body, bundled, "the inbox serves the bundled font unchanged");
    assert_eq!(get(&format!("{inbox}font/missing.woff2")).status, 404);
}

// -- questions ---------------------------------------------------------------

fn question_answered_with_an_option() {
    let case = Case::new();
    let (mut process, inbox, item) =
        case.ask(&["--question", "Which port?", "--option", "8080", "--option", "9090", "--context", "/srv/app"]);
    assert_eq!(
        (item["kind"].clone(), item["title"].clone(), item["options"].clone(), item["places"].clone()),
        (json!("question"), json!("Which port?"), json!(["8080", "9090"]), json!(["/srv/app"]))
    );
    let answer = format!("{inbox}api/answer");
    let id = item["id"].clone();
    assert_eq!(post_status(&answer, &json!({"id": id, "option": "7070", "text": ""})), 400);
    assert_eq!(post_status(&answer, &json!({"id": id, "option": null, "text": "  "})), 400);
    assert_eq!(post_status(&answer, &json!({"id": id, "option": "9090", "text": " free one "})), 204);
    assert_eq!(post_status(&answer, &json!({"id": id, "option": "9090", "text": ""})), 400);
    let (code, result, err) = process.finish();
    assert_eq!(code, EXIT_OK, "{err}");
    assert_eq!(result, Some(json!({"version": "1", "question_id": id, "option": "9090", "text": "free one"})));
}

fn question_answered_in_free_text() {
    let case = Case::new();
    let (mut process, inbox, item) = case.ask(&["--question", "Name for the flag?"]);
    assert_eq!(post_status(&format!("{inbox}api/answer"), &json!({"id": item["id"], "text": "dry-run"})), 204);
    let (code, result, _) = process.finish();
    let result = result.expect("a result");
    assert_eq!((code, result["option"].clone(), result["text"].clone()), (EXIT_OK, Value::Null, json!("dry-run")));
}

fn question_dismissed() {
    let case = Case::new();
    let (mut process, inbox, item) = case.ask(&["--question", "Delete the cache?"]);
    assert_eq!(post_status(&format!("{inbox}api/answer"), &json!({"id": item["id"], "dismissed": true})), 204);
    let (code, result, _) = process.finish();
    assert_eq!((code, result.expect("a result")["dismissed"].clone()), (EXIT_NOT_APPROVED, json!(true)));
}

fn cancelled_question_is_withdrawn() {
    let case = Case::new();
    let (mut process, inbox, _) = case.ask(&["--question", "Still there?"]);
    process.signal(libc::SIGINT);
    let run = process.communicate();
    assert_eq!(run.code, EXIT_ERROR, "SIGINT ends the question: {run:?}");
    wait_for(10.0, "the question to be withdrawn", || case.items(&inbox).is_empty().then_some(()));
}

fn question_times_out() {
    let mut case = Case::new();
    case.set(TIMEOUT_ENV, "1");
    let (mut process, inbox, _) = case.ask(&["--question", "Anyone?"]);
    let (code, result, err) = process.finish();
    assert_eq!((code, result), (EXIT_ERROR, None));
    assert!(err.contains("timed out"), "{err}");
    wait_for(10.0, "the question to be withdrawn", || case.items(&inbox).is_empty().then_some(()));
}

fn question_usage_errors() {
    let case = Case::new();
    let cases: [&[&str]; 4] = [&[], &["--question", "  "], &["--question"], &["--bogus", "x"]];
    for args in cases {
        let mut all = vec!["ask"];
        all.extend_from_slice(args);
        let result = case.run_bounded(&binary(), &all, 10);
        assert_eq!(result.code, EXIT_ERROR, "{args:?}");
        assert!(result.stderr.contains("usage: senpai ask"), "{args:?}: {}", result.stderr);
    }
    assert!(!case.home.exists(), "usage errors start no service");
}

fn explicit_rex_block_opens_document_review_without_rex_env() {
    let mut case = Case::new();
    let record = case.fake_rex(0, true);
    case.fake_terminal_browser();
    for name in REX_ENV { case.env.remove(name); }
    let doc = case.temp().join("plan.md");
    write(&doc, "# Plan\n");
    let url_file = case.temp().join("doc.url");
    let block = "block:00000000-0000-0000-0000-000000000001";
    let mut process = case.start(&["review-doc", "--doc", doc.to_str().unwrap(), "--criterion", "check the plan",
        "--rex-block", block], Some(&url_file));
    let url = wait_for(10.0, "the document URL", || {
        if !process.running() { panic!("{}", process.communicate().stderr); }
        std::fs::read_to_string(&url_file).ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
    });
    let calls = wait_for(10.0, "the targeted split", || Some(fakes::rex_calls(&record)).filter(|c| !c.is_empty()));
    assert_eq!(calls[0][..5], strings(&["split", "-s", block, "-b", block]));
    assert_eq!(post_status(&format!("{url}api/doc-decision"), &approve()), 204);
    assert_eq!(process.finish().0, EXIT_OK);
}

fn failed_explicit_rex_block_does_not_open_default_browser() {
    let mut case = Case::new();
    let record = case.fake_rex(3, true);
    case.fake_terminal_browser();
    for name in REX_ENV { case.env.remove(name); }
    let browser = case.temp().join("browser-opener");
    for opener in ["open", "xdg-open"] {
        script(&case.bin_dir().join(opener), "#!/bin/sh\nprintf opened >> \"$FAKE_BROWSER_RECORD\"\n");
    }
    case.set("FAKE_BROWSER_RECORD", browser.to_string_lossy());
    case.set(NO_BROWSER_ENV, "0");
    let root = case.repo("one");
    let url_file = case.temp().join("one.url");
    let block = "block:00000000-0000-0000-0000-000000000002";
    let mut process = case.start(&["review", "--criterion", "ship it", "--repo", root.to_str().unwrap(),
        "--rex-block", block], Some(&url_file));
    let url = wait_for(10.0, "the review URL", || {
        if !process.running() { panic!("{}", process.communicate().stderr); }
        std::fs::read_to_string(&url_file).ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
    });
    let calls = wait_for(10.0, "the failed split", || Some(fakes::rex_calls(&record)).filter(|c| !c.is_empty()));
    assert_eq!(calls[0][..5], strings(&["split", "-s", block, "-b", block]));
    assert_eq!(post_status(&format!("{url}api/decision"), &approve()), 204, "the review still waits for a decision");
    let (code, _, err) = process.finish();
    assert_eq!(code, EXIT_OK, "{err}");
    assert!(err.contains("unable to open the review in Rex"), "{err}");
    assert!(!browser.exists(), "an explicit Rex target must not fall back to the browser");
}

fn failed_split_leaves_the_review_waiting() {
    let mut case = Case::new();
    let record = case.fake_rex(3, true);
    case.fake_terminal_browser();
    let url_file = case.temp().join("one.url");
    let repo = case.repo("one").to_string_lossy().into_owned();
    let mut process = case.start(&["review", "--criterion", "ship it", "--repo", &repo], Some(&url_file));
    wait_for(10.0, "the rex split", || (!fakes::rex_calls(&record).is_empty()).then_some(()));
    sleep(0.5);
    assert!(process.running());
    assert_eq!(case.items(&case.inbox_url()).len(), 1);
    process.kill();
    let err = process.communicate().stderr;
    assert!(err.contains("unable to open the review in Rex"), "{err}");
}

fn question_opens_in_rex_and_surface_none_does_not() {
    let mut case = Case::new();
    let record = case.fake_rex(0, true);
    case.fake_terminal_browser();
    let (mut process, inbox, item) = case.ask(&["--question", "Ready?"]);
    let splits = || fakes::rex_calls(&record).into_iter().filter(|call| call[0] == "split").collect::<Vec<_>>();
    let shown = wait_for(10.0, "the rex split", || splits().pop());
    let (_, port_and_path) = inbox.split_once("127.0.0.1").unwrap();
    assert!(shown.last().unwrap().ends_with(&format!(".localhost{port_and_path}#/item/{}", item["id"])), "{shown:?}");
    process.kill();
    process.communicate();
    case.set(SURFACE_ENV, "none");
    let (mut process, _, _) = case.ask(&["--question", "Quiet?"]);
    sleep(0.5);
    assert_eq!(splits().len(), 1);
    process.kill();
}

fn review_page_opens_beside_the_agent_in_tern_and_closes_after() {
    let mut case = Case::new();
    let record = case.fake_tern("ok");
    let (mut process, url) = case.review(&case.repo("one"));
    let ops = wait_for(10.0, "the tern page", || Some(fakes::tern_ops(&record)).filter(|o| o.len() >= 2));
    assert_eq!(ops[0], json!({"op": "open", "owner": 1234, "url": url, "how": "beside"}));
    assert_eq!(ops[1], json!({"op": "blocks"}));
    assert_eq!(post_status(&format!("{url}api/decision"), &approve()), 204);
    let (code, _, err) = process.finish();
    assert_eq!(code, EXIT_OK, "{err}");
    assert_eq!(fakes::tern_ops(&record).last(), Some(&json!({"op": "close", "block": 42})));
}

fn tern_wins_over_rex_and_surface_can_choose() {
    let mut case = Case::new();
    let tern = case.fake_tern("ok");
    let rex = case.fake_rex(0, true);
    case.fake_terminal_browser();
    let (mut process, _) = case.review(&case.repo("one"));
    wait_for(10.0, "the tern page", || (!fakes::tern_ops(&tern).is_empty()).then_some(()));
    assert_eq!(fakes::rex_calls(&rex), Vec::<Vec<String>>::new());
    process.kill();
    process.communicate();
    case.set(SURFACE_ENV, "rex");
    let (mut process, _) = case.review(&case.repo("two"));
    wait_for(10.0, "the rex split", || (!fakes::rex_calls(&rex).is_empty()).then_some(()));
    assert_eq!(fakes::tern_ops(&tern).iter().filter(|op| op["op"] == "open").count(), 1);
    process.kill();
    process.communicate();
}

fn failed_or_phantom_tern_page_leaves_the_review_waiting() {
    let mut case = Case::new();
    for (mode, reason) in [("error", "no Tern window is open"), ("phantom", "tern answered without opening the page")] {
        let record = case.fake_tern(mode);
        let _ = std::fs::remove_file(&record);
        let url_file = case.temp().join(format!("{mode}.url"));
        let repo = case.repo(mode).to_string_lossy().into_owned();
        let mut process = case.start(&["review", "--criterion", "ship it", "--repo", &repo], Some(&url_file));
        wait_for(10.0, &format!("the tern call (mode={mode})"), || (!fakes::tern_ops(&record).is_empty()).then_some(()));
        sleep(0.5);
        assert!(process.running(), "mode={mode}");
        process.kill();
        let err = process.communicate().stderr;
        assert!(err.contains(&format!("unable to open the review in Tern ({reason}")), "mode={mode}: {err}");
        let closes: Vec<Value> = fakes::tern_ops(&record).into_iter().filter(|op| op["op"] == "close").collect();
        let expected = if mode == "error" { vec![] } else { vec![json!({"op": "close", "block": 42})] };
        assert_eq!(closes, expected, "mode={mode}: a page that failed the check is closed");
    }
}

fn killed_client_closes_the_tern_page() {
    let mut case = Case::new();
    let record = case.fake_tern("ok");
    let (mut process, _) = case.review(&case.repo("one"));
    wait_for(10.0, "the tern page", || (fakes::tern_ops(&record).len() >= 2).then_some(()));
    process.kill();
    process.communicate();
    wait_for(10.0, "the page to close", || {
        (fakes::tern_ops(&record).last() == Some(&json!({"op": "close", "block": 42}))).then_some(())
    });
}

fn question_shows_the_inbox_in_tern() {
    let mut case = Case::new();
    let record = case.fake_tern("ok");
    let (mut process, inbox, item) = case.ask(&["--question", "Ready?"]);
    let ops = wait_for(10.0, "the tern page", || Some(fakes::tern_ops(&record)).filter(|o| !o.is_empty()));
    assert_eq!(ops[0]["url"], json!(format!("{inbox}#/item/{}", item["id"])));
    assert_eq!(post_status(&format!("{inbox}api/answer"), &json!({"id": item["id"], "text": "yes"})), 204);
    assert_eq!(process.finish().0, EXIT_OK);
    assert_eq!(fakes::tern_ops(&record).last(), Some(&json!({"op": "close", "block": 42})));
}

fn rex_shows_the_real_page_with_terminal_browser() {
    let mut case = Case::new();
    let record = case.fake_rex(0, true);
    let program = case.fake_terminal_browser();
    case.env.remove("REX_SESSION");
    let (mut process, url) = case.review(&case.repo("one"));
    let calls = wait_for(10.0, "the page pane", || Some(fakes::rex_calls(&record)).filter(|c| c.len() >= 2));
    let expected = strings(&["split", "-s", "block:agent", "-b", "block:agent", "--split=right", "--focus=false",
                                 "--label", "senpai", "--shell=none", "--json", "--", "/bin/sh", "-c"]);
    assert_eq!(calls[0][..expected.len()], expected[..]);
    assert_eq!(calls[0][calls[0].len() - 3..calls[0].len() - 1], [String::from("sh"), program.to_string_lossy().into_owned()]);
    let opened = calls[0].last().unwrap();
    let (host, rest) = opened.strip_prefix("http://r").and_then(|o| o.split_once(".localhost:")).unwrap();
    assert!(host.len() == 16 && host.bytes().all(|b| b.is_ascii_hexdigit()), "{opened}");
    assert_eq!(Some(rest), url.strip_prefix("http://127.0.0.1:"));
    let received = case.temp().join("browser-args");
    let recorder = script(&case.bin_dir().join("record-args"), &format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\n", received.display()));
    let ran = std::process::Command::new("/bin/sh").args(["-c", &calls[0][expected.len()], "sh"]).arg(&recorder).arg(opened)
        .stdin(std::process::Stdio::null()).status().expect("run the pane's script");
    assert!(ran.success());
    assert_eq!(std::fs::read_to_string(&received).unwrap(), format!("open\n{opened}\n"));
    assert_eq!(calls[1], strings(&["block", "ls", "-s", "block:page", "--json"]));
    assert_eq!(post_status(&format!("{url}api/decision"), &approve()), 204);
    assert_eq!(process.finish().0, EXIT_OK);
    assert_eq!(
        fakes::rex_calls(&record).last().cloned(),
        Some(strings(&["api", "call", "-s", "block:page", "block.close", r#"{"block_id":"block:page"}"#]))
    );
}

fn a_page_pane_that_closes_right_away_leaves_the_review_waiting() {
    let mut case = Case::new();
    let record = case.fake_rex(0, false);
    case.fake_terminal_browser();
    let (mut process, url) = case.review(&case.repo("one"));
    let calls = wait_for(10.0, "the dead pane to be closed", || Some(fakes::rex_calls(&record)).filter(|c| c.len() >= 3));
    assert_eq!(calls[2][..3].to_vec(), strings(&["api", "call", "-s"]));
    assert_eq!(post_status(&format!("{url}api/decision"), &approve()), 204);
    let (code, _, err) = process.finish();
    assert_eq!(code, EXIT_OK, "{err}");
    assert!(err.contains("unable to open the review in Rex (the browser pane closed right away)"), "{err}");
}

fn rex_without_terminal_browser_uses_the_browser() {
    let mut case = Case::new();
    let record = case.fake_rex(0, true);
    let opened = case.temp().join("opened");
    for opener in ["open", "xdg-open"] {
        script(&case.bin_dir().join(opener), &format!("#!/bin/sh\nprintf '%s\\n' \"$1\" >> '{}'\n", opened.display()));
    }
    case.set(NO_BROWSER_ENV, "0");
    let (mut process, url) = case.review(&case.repo("one"));
    assert_eq!(wait_for_line(&opened, 10.0), case.inbox_url());
    assert_eq!(post_status(&format!("{url}api/decision"), &approve()), 204);
    let (code, _, err) = process.finish();
    assert_eq!(code, EXIT_OK, "{err}");
    assert!(!err.contains("Rex"), "{err}");
    assert_eq!(fakes::rex_calls(&record), Vec::<Vec<String>>::new());
}

fn a_question_opens_its_own_link_in_the_browser() {
    let mut case = Case::new();
    let opened = case.temp().join("opened");
    for opener in ["open", "xdg-open"] {
        script(&case.bin_dir().join(opener), &format!("#!/bin/sh\nprintf '%s\\n' \"$1\" >> '{}'\n", opened.display()));
    }
    case.prepend_path(&case.bin_dir());
    case.set(NO_BROWSER_ENV, "0");
    let _process = case.start(&["ask", "--question", "Ready?"], None);
    let opened = wait_for_line(&opened, 10.0);
    let inbox = case.inbox_url();
    assert_eq!(opened, format!("{inbox}#/item/{}", case.items(&inbox)[0]["id"]));
}

fn a_failed_pane_opens_the_question_or_the_inbox_in_the_browser() {
    let mut case = Case::new();
    case.fake_tern("error");
    let opened = case.temp().join("opened");
    for opener in ["open", "xdg-open"] {
        script(&case.bin_dir().join(opener), &format!("#!/bin/sh\nprintf '%s\\n' \"$1\" > '{}'\n", opened.display()));
    }
    case.set(NO_BROWSER_ENV, "0");
    let mut question = case.start(&["ask", "--question", "Ready?"], None);
    let page = wait_for_line(&opened, 10.0);
    case.set(NO_BROWSER_ENV, "1");
    let inbox = case.inbox_url();
    assert_eq!(page, format!("{inbox}#/item/{}", case.items(&inbox)[0]["id"]));
    question.kill();
    question.communicate();
    std::fs::remove_file(&opened).unwrap();
    case.set(NO_BROWSER_ENV, "0");
    let (mut review, _) = case.review(&case.repo("one"));
    assert_eq!(wait_for_line(&opened, 10.0), inbox);
    review.kill();
}

fn killed_client_closes_the_rex_page_pane() {
    let mut case = Case::new();
    let record = case.fake_rex(0, true);
    case.fake_terminal_browser();
    let (mut process, _) = case.review(&case.repo("one"));
    wait_for(10.0, "the page pane", || (fakes::rex_calls(&record).len() >= 2).then_some(()));
    process.kill();
    process.communicate();
    let close = strings(&["api", "call", "-s", "block:page", "block.close"]);
    wait_for(10.0, "the pane to close", || {
        fakes::rex_calls(&record).last().is_some_and(|c| c.len() >= 5 && c[..5] == close[..]).then_some(())
    });
}

fn timed_out_review_closes_its_page_pane() {
    let mut case = Case::alone();
    case.set(TIMEOUT_ENV, "3");
    let record = case.fake_rex(0, true);
    case.fake_terminal_browser();
    let (mut process, _) = case.review(&case.repo("one"));
    let (code, _, err) = process.finish();
    assert_eq!(code, EXIT_ERROR, "{err}");
    let calls = fakes::rex_calls(&record);
    let last = calls.last().unwrap_or_else(|| panic!("a rex call; stderr: {err}"));
    assert_eq!(last[..5.min(last.len())].to_vec(), strings(&["api", "call", "-s", "block:page", "block.close"]));
}

fn interrupted_question_closes_its_tern_page() {
    let mut case = Case::new();
    let record = case.fake_tern("ok");
    let (mut process, _, _) = case.ask(&["--question", "Still there?"]);
    wait_for(10.0, "the tern page", || (fakes::tern_ops(&record).len() >= 2).then_some(()));
    process.signal(libc::SIGINT);
    let run = process.communicate();
    assert_eq!(run.code, EXIT_ERROR);
    assert_eq!(fakes::tern_ops(&record).last(), Some(&json!({"op": "close", "block": 42})));
}
