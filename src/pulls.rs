use std::sync::LazyLock;
use std::time::Instant;

use fancy_regex::Regex;

use crate::github::{self, Failure};
use crate::html::{self, DiffLine};
use crate::inbox;
use crate::json::{self, Object, Value};
use crate::pystr::PyStr;
use crate::work_page::Refusal;

type Answer = Result<Object, Refusal>;

const LIST: &str = "query{viewer{pullRequests(states:OPEN,first:100,orderBy:{field:UPDATED_AT,direction:DESC}){totalCount nodes{\
    number title isDraft updatedAt headRefName baseRefName repository{nameWithOwner} reviewDecision reviews{totalCount} latestOpinionatedReviews(first:20){nodes{state}} \
    commits(last:1){nodes{commit{statusCheckRollup{contexts{checkRunCountsByState{state count} statusContextCountsByState{state count}}}}}}}}}}";
const ONE: &str = "query($owner:String!,$name:String!,$number:Int!){repository(owner:$owner,name:$name){pullRequest(number:$number){\
    number title url state isDraft updatedAt changedFiles baseRefName headRefName author{login} mergeable mergeStateStatus reviewDecision bodyHTML \
    latestOpinionatedReviews(first:20){nodes{state author{login}}} \
    comments(last:100){totalCount nodes{author{login} createdAt bodyHTML}} \
    reviews(last:50){totalCount nodes{author{login} state submittedAt bodyHTML comments(first:30){totalCount nodes{path line originalLine bodyHTML}}}} \
    commits(last:1){nodes{commit{statusCheckRollup{contexts(first:100){totalCount nodes{__typename \
    ...on CheckRun{name status conclusion detailsUrl} ...on StatusContext{context state targetUrl}}}}}}}}}}";
const TITLE: &str = "query($owner:String!,$name:String!,$number:Int!){repository(owner:$owner,name:$name){pullRequest(number:$number){title changedFiles}}}";

const FILES_PER_PAGE: usize = 100;
/// GitHub lists no more files than this.
const MAX_FILES: usize = 3000;
const MAX_LINES_IN_ALL_FILES: usize = 100_000;
const MAX_LINE_NUMBER_TO_COLOUR: usize = 100_000;
const MAX_LINES_TO_COLOUR_IN_ALL_FILES: usize = 1_000_000;
const MAX_ERROR_LETTERS: usize = 200;

static KIND_OF_CHANGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_]+(\([A-Za-z0-9_-]+\))?!?: ").expect("the start of a title"));
static SECRET: LazyLock<Regex> = LazyLock::new(|| {
    let shapes = r"gh[a-z]_\w+|github_pat_\w+|\b[0-9a-fA-F]{40}\b|\beyJ[\w-]+\.[\w-]+(\.[\w-]*)?|(?<=://)[^\s/@]+@|(?<=authorization: )(\w+ )?\S+|(?<=bearer )\S+|(?<=token=)\S+";
    Regex::new(&format!("(?i){shapes}")).expect("the shapes of a secret")
});

/// GitHub starts to look for conflicts when somebody asks.
const NOT_KNOWN_YET: &str = "GitHub does not know yet if it can merge";
const NOT_FOUND: &str = "GitHub did not find this pull request, or your login cannot see it. Look at the address, or open the list.";
const UNREADABLE: &str = "gh gave an answer that senpai cannot read. Update gh, then try again. If it stays, open the pull request on GitHub.";

struct Pull<'a> {
    owner: &'a str,
    name: &'a str,
    number: &'a str,
}

impl<'a> Pull<'a> {
    fn new(owner: &'a str, name: &'a str, number: &'a str) -> Result<Self, Refusal> {
        let has_only = |text: &str, more: &[u8]| text.bytes().all(|b| b.is_ascii_alphanumeric() || more.contains(&b));
        let is_owner = (1..=64).contains(&owner.len()) && has_only(owner, b"-_") && !owner.starts_with('-');
        let is_name = (1..=100).contains(&name.len()) && has_only(name, b"-_.") && name != "." && name != "..";
        let is_number = number.bytes().all(|b| b.is_ascii_digit()) && number.parse::<i32>().is_ok_and(|number| number > 0);
        match is_owner && is_name && is_number {
            true => Ok(Self { owner, name, number }),
            false => Err((400, "This is not the address of a pull request. Open the list and pick one.".into())),
        }
    }

    fn ask(&self, query: &str) -> Result<PossiblyPartial, Refusal> {
        let [query, owner, name, number] = [("query", query), ("owner", self.owner), ("name", self.name), ("number", self.number)].map(|(key, value)| format!("{key}={value}"));
        let args = ["graphql", "-f", &query, "-f", &owner, "-f", &name, "-F", &number];
        ask(&args, |data| Some(data.get("repository")?.get("pullRequest")?.clone()))
    }
}

struct PossiblyPartial {
    found: Value,
    came_with_errors: bool,
}

pub(crate) fn list() -> Answer {
    let query = format!("query={LIST}");
    let PossiblyPartial { found, came_with_errors } = ask(&["graphql", "-f", &query], |data| Some(data.get("viewer")?.get("pullRequests")?.clone()))?;
    let nodes = found.get("nodes").and_then(Value::as_array).ok_or_else(unreadable)?;
    let rows: Vec<_> = nodes.iter().filter_map(|node| list_row(node, came_with_errors)).map(Value::Object).collect();
    Ok(Object::new().with("left", left(&found, nodes.len()).map(Value::Int)).with("unread", nodes.len() - rows.len()).with("pulls", rows))
}

pub(crate) fn read(owner: &str, name: &str, number: &str) -> Answer {
    let pull = Pull::new(owner, name, number)?;
    let PossiblyPartial { found, came_with_errors } = pull.ask(ONE)?;
    let state = State::of(&found);
    let conversation = Conversation::of(&found);
    let copied = |key: &str| found.get(key).and_then(Value::as_pystr).cloned().ok_or_else(unreadable);
    let url = Some(copied("url")?).filter(|url| url.starts_with("https://github.com/")).ok_or_else(unreadable)?;
    Ok(Object::new()
        .with("repository", format!("{owner}/{name}"))
        .with("number", found.get("number").and_then(Value::as_int).map(Value::Int))
        .with("title", short_title(&found).ok_or_else(unreadable)?)
        .with("url", url)
        .with("state", state.name())
        .with("base", copied("baseRefName")?)
        .with("head", copied("headRefName")?)
        .with("changed", copied("updatedAt")?)
        .with("files", found.get("changedFiles").and_then(Value::as_int).map(Value::Int))
        .with("html", copied("bodyHTML")?)
        .with("merge", merge(&found, &state, came_with_errors))
        .with("conversation", conversation.entries)
        .with("conversationIsComplete", conversation.is_complete)
        .with("left", Value::Int(conversation.earlier)))
}

pub(crate) fn read_diff(owner: &str, name: &str, number: &str) -> Answer {
    let pull = Pull::new(owner, name, number)?;
    let (about, files) = std::thread::scope(|scope| {
        let about = scope.spawn(|| pull.ask(TITLE));
        let files = read_files(&pull);
        (about.join().unwrap_or_else(|_| Err(unreadable())), files)
    });
    let (PossiblyPartial { found: about, .. }, files) = (about?, files?);
    let root = format!("{owner}/{name}");
    let mut room = DiffRoom { lines: MAX_LINES_IN_ALL_FILES, lines_to_colour: MAX_LINES_TO_COLOUR_IN_ALL_FILES };
    let shown: Vec<_> = files.iter().map(|file| file_value(file, &root, &mut room).ok_or_else(unreadable)).collect::<Result<_, _>>()?;
    let sum = |key: &str| Value::Int(files.iter().map(|file| int(file, key)).sum());
    let (added, removed) = (sum("additions"), sum("deletions"));
    let totals = Object::new().with("files", shown.len()).with("added", added.clone()).with("removed", removed.clone());
    let missing = about.get("changedFiles").and_then(Value::as_int).map(|all| all.saturating_sub(shown.len() as i128).max(0));
    let repository = Object::new()
        .with("root", root)
        .with("paths", Value::Null)
        .with("staged", Value::Null)
        .with("range", Value::Null)
        .with("added", added)
        .with("removed", removed)
        .with("files", shown);
    Ok(Object::new()
        .with("review_id", "")
        .with("criterion", short_title(&about).ok_or_else(unreadable)?)
        .with("repositories", vec![Value::Object(repository)])
        .with("totals", totals)
        .with("guide", Value::Null)
        .with("left", missing.map(Value::Int)))
}

fn unreadable() -> Refusal {
    (502, UNREADABLE.into())
}

fn ask(args: &[&str], find: impl Fn(&Value) -> Option<Value>) -> Result<PossiblyPartial, Refusal> {
    let (output, failure) = match github::api(args, github::API_LIMIT) {
        Ok(output) => (output, None),
        Err(Failure::Said { output, errors }) => (output, Some(Failure::Said { output: Vec::new(), errors })),
        Err(failure) => return Err(refusal(&failure)),
    };
    let answer = std::str::from_utf8(&output).ok().and_then(|text| json::loads_str(text).ok());
    let found = answer.as_ref().and_then(|answer| find(answer.get("data")?)).filter(|found| found.as_object().is_some());
    match (found, failure) {
        (Some(found), failure) => Ok(PossiblyPartial { found, came_with_errors: failure.is_some() || answer.is_some_and(|answer| answer.get("errors").is_some()) }),
        (None, Some(failure)) => Err(refusal(&failure)),
        (None, None) => Err(unreadable()),
    }
}

fn refusal(failure: &Failure) -> Refusal {
    let text = match failure {
        Failure::NoProgram => "senpai did not find gh, the GitHub CLI. Install it from https://cli.github.com, run `gh auth login`, then reload this page.".into(),
        Failure::NoLogin => "gh is not logged in to github.com. Run `gh auth login` in a terminal, then reload this page.".into(),
        Failure::TooSlow => return (504, format!("GitHub did not answer in {} seconds. Try again, and look at your connection if it stays.", github::API_LIMIT.as_secs())),
        Failure::TooLong => format!("GitHub sent more than {} MB, and senpai reads no more than that. Open it on GitHub.", inbox::MOST_OUTPUT / 1_000_000),
        Failure::TooManyCalls => return (503, "senpai already waits for other answers of GitHub. Try again in some seconds.".into()),
        Failure::Said { errors, .. } => {
            let has = |words: &[&str]| words.iter().any(|word| errors.contains(word));
            if has(&["Could not resolve to a", "HTTP 404"]) {
                return (404, NOT_FOUND.into());
            }
            if has(&["HTTP 401", "Bad credentials", "gh auth login"]) {
                "Your login to GitHub does not work any more. Run `gh auth login` in a terminal, then try again.".into()
            } else if has(&["SAML", "SSO"]) {
                "An organization asks for single sign-on first. Run `gh auth refresh` in a terminal, allow the organization in the browser, then try again.".into()
            } else if has(&["rate limit"]) {
                "GitHub got too many requests from your login and refuses more for now. Try again in some minutes.".into()
            } else if has(&["error connecting to", "dial tcp", "no such host", "connection refused", "network is unreachable", "i/o timeout", "TLS handshake", "connection reset"]) {
                "GitHub cannot be reached. Look at your internet connection, then try again.".into()
            } else if errors.is_empty() {
                "gh failed and said nothing. Run `gh auth status` in a terminal to see why.".into()
            } else {
                format!("gh failed: {}", safe_line(errors.strip_prefix("gh: ").unwrap_or(errors)))
            }
        }
    };
    (502, text)
}

fn safe_line(errors: &str) -> String {
    let start: String = errors.lines().next().unwrap_or_default().chars().take(MAX_ERROR_LETTERS * 20).collect();
    let line = SECRET.replace_all(&start, "(hidden)");
    match line.char_indices().nth(MAX_ERROR_LETTERS) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line.into_owned(),
    }
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key)?.as_pystr()?.as_str().filter(|text| !text.is_empty())
}

fn int(value: &Value, key: &str) -> i128 {
    value.get(key).and_then(Value::as_int).unwrap_or(0)
}

fn nodes<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value.get(key).and_then(|list| list.get("nodes")).and_then(Value::as_array).map_or(&[], |nodes| nodes)
}

fn complete_nodes<'a>(value: &'a Value, key: &str) -> Option<&'a [Value]> {
    let nodes = value.get(key)?.get("nodes")?.as_array()?;
    nodes.iter().all(|node| node.as_object().is_some()).then_some(nodes)
}

fn left(list: &Value, shown: usize) -> Option<i128> {
    Some((list.get("totalCount")?.as_int()? - shown as i128).max(0))
}

fn login(value: &Value) -> &str {
    value.get("author").and_then(|author| text(author, "login")).unwrap_or("A deleted user")
}

fn short_title(pull: &Value) -> Option<String> {
    let title = pull.get("title")?.as_pystr()?.display();
    let start = KIND_OF_CHANGE.find(&title).ok().flatten().map_or(0, |found| found.end());
    Some(title[start..].to_string())
}

fn count(number: usize, name: &str) -> String {
    format!("{number} {name}{}", if number == 1 { "" } else { "s" })
}

#[derive(Clone, Copy, PartialEq)]
enum CheckResult {
    Failed(&'static str),
    Running,
    Passed,
    Skipped,
    Unknown,
}

fn result_of(state: &str) -> CheckResult {
    match state {
        "FAILURE" | "ERROR" => CheckResult::Failed("failed"),
        "TIMED_OUT" => CheckResult::Failed("took too long"),
        "CANCELLED" => CheckResult::Failed("was cancelled"),
        "STARTUP_FAILURE" => CheckResult::Failed("did not start"),
        "ACTION_REQUIRED" => CheckResult::Failed("needs an action on GitHub"),
        "IN_PROGRESS" | "PENDING" | "QUEUED" | "WAITING" | "REQUESTED" | "EXPECTED" => CheckResult::Running,
        "SUCCESS" => CheckResult::Passed,
        "SKIPPED" | "NEUTRAL" => CheckResult::Skipped,
        _ => CheckResult::Unknown,
    }
}

enum LastChecks<'a> {
    None,
    Unknown,
    Found(&'a Value),
}

impl<'a> LastChecks<'a> {
    fn of(pull: &'a Value, came_with_errors: bool) -> Self {
        let rollup = nodes(pull, "commits").first().and_then(|node| node.get("commit")?.get("statusCheckRollup"));
        match rollup {
            Some(Value::Null) if !came_with_errors => Self::None,
            Some(rollup) => rollup.get("contexts").filter(|contexts| contexts.as_object().is_some()).map_or(Self::Unknown, Self::Found),
            None => Self::Unknown,
        }
    }
}

struct CheckCounts {
    failed: usize,
    running: usize,
    unknown: usize,
    is_complete: bool,
}

impl CheckCounts {
    fn of(checks: &LastChecks) -> Self {
        let mut counts = Self { failed: 0, running: 0, unknown: 0, is_complete: !matches!(checks, LastChecks::Unknown) };
        let LastChecks::Found(contexts) = checks else { return counts };
        for key in ["checkRunCountsByState", "statusContextCountsByState"] {
            let Some(states) = contexts.get(key).and_then(Value::as_array) else {
                counts.is_complete = false;
                continue;
            };
            for state in states {
                let number = state.get("count").and_then(Value::as_int).and_then(|number| usize::try_from(number).ok());
                let (Some(name), Some(number)) = (text(state, "state"), number) else {
                    counts.is_complete = false;
                    continue;
                };
                match result_of(name) {
                    CheckResult::Failed(_) => counts.failed += number,
                    CheckResult::Running => counts.running += number,
                    CheckResult::Unknown => counts.unknown += number,
                    CheckResult::Passed | CheckResult::Skipped => {}
                }
            }
        }
        counts
    }
}

fn list_row(node: &Value, came_with_errors: bool) -> Option<Object> {
    let mut parts: Vec<String> = Vec::new();
    let CheckCounts { failed, running, unknown, is_complete } = CheckCounts::of(&LastChecks::of(node, came_with_errors));
    let review = Review::of(node, came_with_errors);
    if node.get("isDraft") == Some(&Value::Bool(true)) {
        parts.push("draft".into());
    }
    if review == Review::ChangesRequested {
        parts.push("changes requested".into());
    }
    if failed > 0 {
        parts.push(format!("{} failed", count(failed, "check")));
    }
    if running > 0 {
        parts.push(format!("{} still run{}", count(running, "check"), if running == 1 { "s" } else { "" }));
    }
    if unknown > 0 {
        parts.push(format!("{} unknown", count(unknown, "check")));
    }
    if !is_complete {
        parts.push("checks unknown".into());
    }
    match review {
        Review::ChangesRequested => {}
        Review::Approved => parts.push("approved".into()),
        Review::NeedsAnother => parts.push("needs another approval".into()),
        Review::OnlyComments => parts.push("no approval yet".into()),
        Review::Nobody => parts.push("no review yet".into()),
        Review::Unknown => parts.push("review state unknown".into()),
    }
    let mut state = parts.join(", ");
    state[..1].make_ascii_uppercase();
    Some(
        Object::new()
            .with("repository", text(node.get("repository")?, "nameWithOwner")?)
            .with("number", Value::Int(node.get("number")?.as_int()?))
            .with("title", short_title(node)?)
            .with("head", text(node, "headRefName")?)
            .with("base", text(node, "baseRefName")?)
            .with("state", state)
            .with("bad", failed > 0 || review == Review::ChangesRequested)
            .with("changed", text(node, "updatedAt")?),
    )
}

#[derive(PartialEq)]
enum Review {
    ChangesRequested,
    Approved,
    NeedsAnother,
    OnlyComments,
    Nobody,
    Unknown,
}

impl Review {
    fn of(pull: &Value, came_with_errors: bool) -> Self {
        let is_required = match pull.get("reviewDecision") {
            Some(Value::Null) if !came_with_errors => false,
            Some(decision) if decision.is_str("REVIEW_REQUIRED") => true,
            Some(decision) if decision.is_str("CHANGES_REQUESTED") => return Review::ChangesRequested,
            Some(decision) if decision.is_str("APPROVED") => return Review::Approved,
            _ => return Review::Unknown,
        };
        let Some(opinions) = complete_nodes(pull, "latestOpinionatedReviews") else { return Review::Unknown };
        let has = |state: &str| opinions.iter().any(|review| text(review, "state") == Some(state));
        if !is_required && has("CHANGES_REQUESTED") {
            return Review::ChangesRequested;
        }
        if has("APPROVED") {
            return if is_required { Review::NeedsAnother } else { Review::Approved };
        }
        let others = match pull.get("author") {
            Some(_) => complete_nodes(pull, "reviews").map(|reviews| reviews.iter().any(|review| login(review) != login(pull))),
            None => pull.get("reviews").and_then(|reviews| reviews.get("totalCount")?.as_int()).map(|count| count > 0),
        };
        match others {
            Some(true) => Review::OnlyComments,
            Some(false) => Review::Nobody,
            None => Review::Unknown,
        }
    }
}

enum State {
    Open,
    Draft,
    Merged,
    Closed,
    Unknown,
}

impl State {
    fn of(pull: &Value) -> Self {
        match (text(pull, "state"), pull.get("isDraft")) {
            (Some("OPEN"), Some(Value::Bool(true))) => State::Draft,
            (Some("OPEN"), Some(Value::Bool(false))) => State::Open,
            (Some("MERGED"), _) => State::Merged,
            (Some("CLOSED"), _) => State::Closed,
            _ => State::Unknown,
        }
    }

    fn name(&self) -> &'static str {
        match self {
            State::Open => "Open",
            State::Draft => "Draft",
            State::Merged => "Merged",
            State::Closed => "Closed",
            State::Unknown => "State unknown",
        }
    }
}

fn line(mark: &str, name: &str, words: impl Into<String>) -> Object {
    Object::new().with("mark", mark).with("name", name).with("text", words.into())
}

fn merge(pull: &Value, state: &State, came_with_errors: bool) -> Object {
    let checks = Checks::of(pull, came_with_errors);
    let status = text(pull, "mergeStateStatus").unwrap_or_default();
    let mergeable = text(pull, "mergeable").unwrap_or_default();
    let base = text(pull, "baseRefName").unwrap_or("the base branch");
    let mut blocks = Vec::new();
    if mergeable == "CONFLICTING" || status == "DIRTY" {
        blocks.push(line("bad", "", format!("It has conflicts with {base}")));
    }
    if matches!(state, State::Draft) {
        blocks.push(line("wait", "", "It is still a draft"));
    }
    if status == "BEHIND" {
        blocks.push(line("wait", "", format!("{base} has newer commits, so update this branch first")));
    }
    let review_state = Review::of(pull, came_with_errors);
    let review = review_lines(pull, &review_state);
    let is_explained = !checks.failed.is_empty() || !checks.running.is_empty() || !checks.unknown.is_empty() || !blocks.is_empty() || review.iter().any(|line| !line.get("mark").is_some_and(|mark| mark.is_str("ok")));
    if status == "BLOCKED" && !is_explained {
        blocks.push(line("wait", "", "A rule of the repository blocks the merge, and GitHub does not say which one"));
    }
    let title = match (state, status) {
        (State::Merged, _) => "Merged",
        (State::Closed, _) => "Closed without a merge",
        (State::Unknown, _) => "It is unknown if it can merge",
        _ if !blocks.is_empty() || status == "BLOCKED" || status == "DRAFT" => "Cannot merge yet",
        _ if !checks.is_complete || review_state == Review::Unknown => "It is unknown if it can merge",
        _ if status == "UNKNOWN" || mergeable == "UNKNOWN" => NOT_KNOWN_YET,
        (_, "CLEAN" | "HAS_HOOKS") if mergeable == "MERGEABLE" => "Can merge",
        (_, "UNSTABLE") if mergeable == "MERGEABLE" => "Can merge, but not every check passed",
        _ => "It is unknown if it can merge",
    };
    let is_over = matches!(state, State::Merged | State::Closed);
    let about_merge = if is_over { Vec::new() } else { [review, blocks].concat() };
    let lines = [checks.failed, about_merge, checks.running, checks.unknown, checks.passed].concat();
    Object::new().with("title", title).with("again", title == NOT_KNOWN_YET).with("lines", lines.into_iter().map(Value::Object).collect::<Vec<_>>())
}

fn review_lines(pull: &Value, state: &Review) -> Vec<Object> {
    let by = |state: &str| nodes(pull, "latestOpinionatedReviews").iter().filter(|review| text(review, "state") == Some(state)).map(login).collect::<Vec<_>>();
    let (against, approved) = (by("CHANGES_REQUESTED"), by("APPROVED"));
    match state {
        Review::ChangesRequested if against.is_empty() => vec![line("bad", "", "A reviewer asked for changes")],
        Review::ChangesRequested => against.into_iter().map(|name| line("bad", name, "asked for changes")).collect(),
        Review::Approved if approved.is_empty() => vec![line("ok", "", "Approved")],
        Review::Approved => vec![line("ok", "", format!("Approved by {}", approved.join(", ")))],
        Review::NeedsAnother => vec![line("wait", "", "It needs another approval")],
        Review::OnlyComments => vec![line("wait", "", "Nobody has approved it yet")],
        Review::Nobody => vec![line("wait", "", "Nobody has reviewed it")],
        Review::Unknown => vec![line("unknown", "", "The state of the review is unknown")],
    }
}

struct Checks {
    is_complete: bool,
    failed: Vec<Object>,
    running: Vec<Object>,
    unknown: Vec<Object>,
    passed: Vec<Object>,
}

impl Checks {
    fn of(pull: &Value, came_with_errors: bool) -> Self {
        let mut checks = Checks { is_complete: true, failed: Vec::new(), running: Vec::new(), unknown: Vec::new(), passed: Vec::new() };
        let found = match LastChecks::of(pull, came_with_errors) {
            LastChecks::None => return checks,
            LastChecks::Unknown => &Value::Null,
            LastChecks::Found(found) => found,
        };
        let (nodes, total) = (found.get("nodes").and_then(Value::as_array), found.get("totalCount").and_then(Value::as_int));
        if nodes.is_none() || total.is_none() {
            checks.is_complete = false;
            checks.unknown.push(line("unknown", "", "GitHub did not show all the checks"));
        }
        let nodes = nodes.map_or(&[][..], |nodes| nodes);
        let (mut passed, mut skipped) = (Vec::new(), Vec::new());
        for node in nodes {
            let name = text(node, "name").or_else(|| text(node, "context")).unwrap_or("A check");
            let state = match text(node, "status") {
                Some("COMPLETED") => text(node, "conclusion"),
                Some(status) => Some(status),
                None => text(node, "state"),
            };
            let with_url = |mark: &str, words: &str| line(mark, name, words).with("url", text(node, "detailsUrl").or_else(|| text(node, "targetUrl")));
            match result_of(state.unwrap_or_default()) {
                CheckResult::Failed(words) => checks.failed.push(with_url("bad", words)),
                CheckResult::Running => checks.running.push(with_url("wait", "still runs")),
                CheckResult::Unknown => {
                    checks.is_complete = false;
                    checks.unknown.push(with_url("unknown", "has an unknown result"));
                }
                CheckResult::Passed => passed.push(name.to_string()),
                CheckResult::Skipped => skipped.push(format!("{name} (skipped)")),
            }
        }
        let hidden = usize::try_from(total.unwrap_or(0)).unwrap_or(0).saturating_sub(nodes.len());
        if hidden > 0 {
            let words = format!("{} not in this list, and one of them can have failed", if hidden == 1 { "1 more check is".into() } else { format!("{hidden} more checks are") });
            checks.unknown.push(line("unknown", "", words));
        }
        if !passed.is_empty() || !skipped.is_empty() {
            let words = if passed.is_empty() { format!("{} skipped", count(skipped.len(), "check")) } else { format!("{} passed", count(passed.len(), "check")) };
            let names = passed.into_iter().chain(skipped).map(Value::from).collect::<Vec<_>>();
            checks.passed.push(line("ok", "", words).with("names", names));
        }
        checks
    }
}

struct Texts<'a> {
    shown: Vec<&'a Value>,
    left: i128,
    is_complete: bool,
}

impl<'a> Texts<'a> {
    fn of(value: &'a Value, key: &str) -> Self {
        let sent = nodes(value, key);
        let shown: Vec<_> = sent.iter().filter(|node| node.as_object().is_some()).collect();
        let left = value.get(key).and_then(|list| left(list, sent.len()));
        let have_text = shown.iter().all(|node| node.get("bodyHTML").and_then(Value::as_pystr).is_some());
        Self { is_complete: left.is_some() && complete_nodes(value, key).is_some() && have_text, shown, left: left.unwrap_or(0) }
    }
}

struct Conversation {
    entries: Vec<Value>,
    earlier: i128,
    is_complete: bool,
}

impl Conversation {
    fn of(pull: &Value) -> Self {
        let said = |node: &Value, did: &str, at: &str| Object::new().with("author", login(node)).with("did", did).with("at", text(node, at)).with("html", text(node, "bodyHTML").unwrap_or_default());
        let (comments, reviews) = (Texts::of(pull, "comments"), Texts::of(pull, "reviews"));
        let mut is_complete = comments.is_complete && reviews.is_complete;
        let mut entries: Vec<Object> = comments.shown.iter().map(|comment| said(comment, "commented", "createdAt")).collect();
        for review in &reviews.shown {
            let did = match text(review, "state").unwrap_or_default() {
                "APPROVED" => "approved",
                "CHANGES_REQUESTED" => "asked for changes",
                "COMMENTED" => "reviewed",
                "DISMISSED" => "reviewed, and the review was dismissed",
                "PENDING" => "started a review that is not sent yet",
                _ => "gave a review of an unknown kind",
            };
            let notes = Texts::of(review, "comments");
            is_complete &= notes.is_complete;
            let left = notes.left;
            let notes = notes.shown.iter().map(|note| {
                let path = text(note, "path").unwrap_or("A file");
                let line = note.get("line").and_then(Value::as_int).or_else(|| note.get("originalLine")?.as_int());
                let place = line.map_or(path.to_string(), |line| format!("{path}:{line}"));
                Value::Object(Object::new().with("place", place).with("html", text(note, "bodyHTML").unwrap_or_default()))
            });
            entries.push(said(review, did, "submittedAt").with("notes", notes.collect::<Vec<_>>()).with("left", Value::Int(left)));
        }
        entries.sort_by_key(|entry| entry.get("at").and_then(Value::as_pystr).map(PyStr::display));
        Self { entries: entries.into_iter().map(Value::Object).collect(), earlier: comments.left + reviews.left, is_complete }
    }
}

fn read_files(pull: &Pull) -> Result<Vec<Value>, Refusal> {
    let started = Instant::now();
    let (mut files, mut size) = (Vec::new(), 0);
    for page in 1..=MAX_FILES / FILES_PER_PAGE {
        let path = format!("repos/{}/{}/pulls/{}/files?per_page={FILES_PER_PAGE}&page={page}", pull.owner, pull.name, pull.number);
        let rest = github::API_LIMIT.checked_sub(started.elapsed()).ok_or_else(|| refusal(&Failure::TooSlow))?;
        let output = github::api(&[&path], rest).map_err(|failure| refusal(&failure))?;
        size += output.len();
        if size > inbox::MOST_OUTPUT {
            return Err(refusal(&Failure::TooLong));
        }
        let Some(Value::Array(found)) = std::str::from_utf8(&output).ok().and_then(|text| json::loads_str(text).ok()) else { return Err(unreadable()) };
        let is_last = found.len() < FILES_PER_PAGE;
        files.extend(found);
        if is_last {
            break;
        }
    }
    Ok(files)
}

struct DiffRoom {
    lines: usize,
    lines_to_colour: usize,
}

fn file_value(file: &Value, root: &str, room: &mut DiffRoom) -> Option<Value> {
    let path = file.get("filename")?.as_pystr()?;
    let status = match text(file, "status")? {
        "added" => "added",
        "removed" => "deleted",
        "modified" | "changed" => "modified",
        "renamed" => "renamed",
        "copied" => "copied",
        _ => "unknown",
    };
    let (added, removed) = (file.get("additions")?.as_int()?, file.get("deletions")?.as_int()?);
    let patch = file.get("patch").and_then(Value::as_pystr).map(PyStr::display);
    let length = patch.as_deref().map_or(0, |patch| patch.split('\n').count());
    let is_too_long = length > room.lines;
    let patch = patch.filter(|_| !is_too_long);
    room.lines -= if is_too_long { 0 } else { length };
    let (mut lines, found_added, found_removed, _) = html::parse_patch(patch.as_deref().unwrap_or_default().as_bytes());
    let note = match (patch.is_some(), added + removed) {
        _ if is_too_long => Some("senpai does not show this file, because the whole change is too long. Open it on GitHub."),
        (true, _) if (found_added as i128, found_removed as i128) == (added, removed) => None,
        (true, _) => Some("GitHub sent only a part of this file. Open it on GitHub for the rest."),
        (false, 0) if status == "renamed" => Some("The file has a new name and the same content."),
        (false, 0) => Some("There are no lines to show: the file is empty or is not text, or only its mode changed."),
        (false, _) => Some("GitHub does not send the lines of this file, because the change is large. Open it on GitHub."),
    };
    let new_side = text_to_colour(&lines, room);
    lines.extend(note.map(|note| DiffLine { kind: "meta", old_line: None, new_line: None, text: note.into() }));
    let mut value = Object::new()
        .with("repository", root)
        .with("path", path)
        .with("old_path", file.get("previous_filename").cloned().unwrap_or(Value::Null))
        .with("status", status)
        .with("binary", false)
        .with("added", Value::Int(added))
        .with("removed", Value::Int(removed))
        .with("lines", lines.iter().map(DiffLine::payload).collect::<Vec<_>>());
    if let (Some(language), Some(text)) = (html::language_for(path), new_side) {
        value.insert("language", language.into());
        value.insert("text", text.into());
    }
    Some(Value::Object(value))
}

/// The page colours a line from the whole file, and GitHub sends only the
/// changed parts, so the lines between them are empty here.
fn text_to_colour(lines: &[DiffLine], room: &mut DiffRoom) -> Option<String> {
    let mut whole: Vec<&str> = Vec::new();
    for line in lines {
        let Some(at) = line.new_line.and_then(|number| usize::try_from(number).ok()?.checked_sub(1)) else { continue };
        if at >= MAX_LINE_NUMBER_TO_COLOUR {
            return None;
        }
        if whole.len() <= at {
            whole.resize(at + 1, "");
        }
        whole[at] = &line.text;
    }
    room.lines_to_colour = room.lines_to_colour.checked_sub(whole.len())?;
    (!whole.is_empty()).then(|| whole.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_success_counts_as_passed() {
        let known = ["FAILURE", "ERROR", "TIMED_OUT", "CANCELLED", "STARTUP_FAILURE", "ACTION_REQUIRED", "IN_PROGRESS", "PENDING", "QUEUED", "WAITING", "REQUESTED", "EXPECTED", "SKIPPED", "NEUTRAL"];
        assert!(result_of("SUCCESS") == CheckResult::Passed);
        assert!(known.iter().all(|state| !matches!(result_of(state), CheckResult::Passed | CheckResult::Unknown)));
        assert!(["", "STALE", "COMPLETED", "success", "SUCCESS ", "A_NEW_STATE"].iter().all(|state| result_of(state) == CheckResult::Unknown));
    }
}
