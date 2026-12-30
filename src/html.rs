//! The built-in reviewer: one local HTML page per review.
//!
//! It speaks review protocol v1 like any other reviewer: one JSON request on
//! argv or stdin, one JSON result line on stdout. The diff comes from the
//! client's own snapshot code, so the page can never show a different change
//! than the one the client fingerprints. A page closed without a decision is
//! `cancelled`, never an approval.

use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use fancy_regex::Regex;

use crate::commands::validate_guide_snapshot;
use crate::documents;
use crate::error::{os_error, Error, Result};
use crate::git::{self, Git, SystemGit};
use crate::github;
use crate::json::{self, Object, Value};
use crate::ledger::DECISIONS;
use crate::markdown;
use crate::os;
use crate::pystr::{py_repr, py_splitlines, py_strip, PyStr};
use crate::request::{parse_request_json, DocumentRequest, Repository, ReviewRequest, PROTOCOL_VERSION};
use crate::result::{is_annotation, is_document_annotation, validate_decision_semantics, ReviewResult};
use crate::reviewer::Starter;
use crate::screenshots::Screenshots;
use crate::talk::Talk;
use crate::snapshot::{self, split_patch_lines, EntryKind, Range, ReadFile, RepositorySnapshot, StatusEntry};

pub const PRODUCER: &str = "html_review.py";
const HOST: &str = "127.0.0.1";
const PAUSED: Refusal = (423, "You opened this review in another place, so this page is paused.");
pub(crate) const NOT_WAITING: &str =
    "This review is no longer waiting, so this decision does not count. It was decided already, or the command that asked for it ended.";
const NO_BROWSER_ENV: &str = "HTML_REVIEW_NO_BROWSER";
const URL_FILE_ENV: &str = "HTML_REVIEW_URL_FILE";
const LIFETIME_ENV: &str = "HTML_REVIEW_LIFETIME";
const IDLE_ENV: &str = "HTML_REVIEW_IDLE";
const LIFETIME_SECONDS: f64 = 3600.0;
const IDLE_SECONDS: f64 = 3600.0;
const CLOSE_GRACE_SECONDS: f64 = 5.0;
const MAX_BODY_BYTES: usize = 8 << 20;
pub(crate) const MAX_DRAFT_BYTES: usize = 256 << 10;
const MAX_RENDERED_LINES_PER_FILE: usize = 1500;
const MAX_HIGHLIGHT_BYTES: u64 = 400_000;

const PAGE_TEMPLATE: &str = include_str!("../assets/review-page.html");
const LOOK: &str = include_str!("../assets/look.css");
const SEND: &str = include_str!("../assets/send.js");
const DIFF_VIEW: &str = include_str!("../assets/review-diff.js");
const RAIL: &str = include_str!("../assets/rail.js");
const GUIDE_VIEW: &str = include_str!("../assets/review-guide.js");
const QUESTIONS_VIEW: &str = include_str!("../assets/review-questions.js");
const CONTENT_SECURITY_POLICY: &str = "default-src 'none'; style-src 'unsafe-inline'; script-src 'self' 'unsafe-inline'; connect-src 'self'; font-src 'self'";
const PAGE_POLICY: &str = "default-src 'none'; style-src 'unsafe-inline'; connect-src 'self'; font-src 'self'; frame-src 'self'; base-uri 'none'; form-action 'none'";
const DIAGRAM_POLICY: &str = "default-src 'none'; frame-ancestors 'self'; sandbox allow-scripts; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'";
const MERMAID: &[u8] = include_bytes!("../assets/vendor/mermaid.min.js.gz");
const GUIDE_DIAGRAM: &str = include_str!("../assets/guide-diagram.html");

const FONTS: [(&str, &[u8]); 3] = [
    ("jetbrains-mono-400.woff2", include_bytes!("../assets/fonts/jetbrains-mono-400.woff2")),
    ("jetbrains-mono-700.woff2", include_bytes!("../assets/fonts/jetbrains-mono-700.woff2")),
    ("allo-latin-var.woff2", include_bytes!("../assets/fonts/allo-latin-var.woff2")),
];
pub(crate) fn with_look(page: &str, asset_base: &str) -> String {
    page.replace("__SENPAI_LOOK__", LOOK).replace("__SENPAI_SEND__", SEND).replace("__SENPAI_RAIL__", RAIL).replace("__SENPAI_BASE__", asset_base)
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Visitor {
    Computer,
    Phone,
}

impl Visitor {
    pub(crate) fn page(self, page: String) -> String {
        match self {
            Visitor::Computer => page,
            Visitor::Phone => page
                .replacen("<html lang=\"en\">", "<html lang=\"en\" data-phone>", 1)
                .replacen("<title>", "<link rel=\"manifest\" href=\"/phone/manifest.json\"><link rel=\"apple-touch-icon\" href=\"/phone/icon.png\"><title>", 1),
        }
    }

    pub(crate) fn policy(self, policy: String) -> String {
        match self {
            Visitor::Computer => policy,
            Visitor::Phone => format!("{policy}; manifest-src 'self'"),
        }
    }
}

pub(crate) fn menu(base: &str, visitor: Visitor) -> String {
    let link = |place: &str, hash: &str, name: &str, more: &str| format!("<a data-place=\"{place}\" href=\"{base}#{hash}\"{more}><span>{name}</span></a>");
    let until_there_are_phones = " hidden";
    let until_there_are_folders = match visitor {
        Visitor::Phone => " hidden",
        Visitor::Computer => " data-empty",
    };
    format!(
        "<nav class=\"rail\" aria-label=\"Pages\"><a class=\"find\" data-place=\"jump\" href=\"{base}#/jump\"><span>Jump to</span><kbd>⌘K</kbd></a>{}{}{}{}{}<div id=\"rail-works\"></div></nav>",
        link("you", "", "For you", ""),
        link("running", "/running", "Running", ""),
        link("documents", "/documents", "Documents", if documents::has_folders() { "" } else { until_there_are_folders }),
        if github::is_ready() { link("pulls", "/pulls", "Pull requests", "") } else { String::new() },
        link("phones", "/phones", "Phones", until_there_are_phones),
    )
}

fn review_menu(visitor: Visitor) -> String {
    format!("{}<a class=\"to-list\" href=\"/\">‹ For you</a>", menu("/", visitor))
}

/// Every browser that can run the pages accepts gzip, so senpai keeps no plain
/// copy of a script.
pub(crate) fn serve_static(request: tiny_http::Request, place: &str, name: &str) {
    let of = |files: &[(&str, &'static [u8])]| files.iter().find(|(known, _)| *known == name).map(|(_, data)| *data);
    match (place, of(&VENDOR), of(&FONTS)) {
        ("vendor", Some(script), _) => respond_script(request, script),
        ("font", _, Some(font)) => respond_from(request, 200, font, font.len(), "font/woff2", CONTENT_SECURITY_POLICY),
        _ => fail(request, 404, "not found"),
    }
}

fn respond_script(request: tiny_http::Request, gzipped: &'static [u8]) {
    respond_encoded(request, 200, gzipped, gzipped.len(), "text/javascript; charset=utf-8", CONTENT_SECURITY_POLICY, Some("gzip"));
}

const VENDOR: [(&str, &[u8]); 5] = [
    ("markdown-it.min.js", include_bytes!("../assets/vendor/markdown-it.min.js.gz")),
    ("markdown-it-task-lists.min.js", include_bytes!("../assets/vendor/markdown-it-task-lists.min.js.gz")),
    ("markdown-it-footnote.min.js", include_bytes!("../assets/vendor/markdown-it-footnote.min.js.gz")),
    ("highlight.min.js", include_bytes!("../assets/vendor/highlight.min.js.gz")),
    ("highlight-protobuf.min.js", include_bytes!("../assets/vendor/highlight-protobuf.min.js.gz")),
];

// ---------------------------------------------------------------------------
// requests
// ---------------------------------------------------------------------------

/// Checks the client's rules, and that review id and criterion are not blank.
pub fn parse_request(text: &PyStr) -> Result<ReviewRequest> {
    let request = parse_request_json(text, true)?;
    if request.review_id.is_blank() {
        return Err(Error::Result("review_id must not be empty".into()));
    }
    if request.criterion.is_blank() {
        return Err(Error::Result("criterion must not be empty".into()));
    }
    Ok(request)
}

pub fn parse_document_request(text: &PyStr) -> Result<DocumentRequest> {
    let fail = |m: String| Error::Document(m);
    let payload = json::loads(text).map_err(|e| fail(format!("parsing document request JSON: {e}")))?;
    let Some(object) = payload.as_object() else {
        return Err(fail("a document request must be a JSON object".into()));
    };
    let version = object.get("version");
    if !matches!(version, Some(v) if v.is_str(PROTOCOL_VERSION)) {
        let shown = match version {
            Some(Value::Str(s)) => s.display(),
            other => crate::request::value_repr(other),
        };
        return Err(fail(format!("unsupported review protocol version: {shown}")));
    }
    let review_id = match object.get("review_id") {
        Some(Value::Str(s)) if !s.is_blank() => s.clone(),
        _ => return Err(fail("review_id must not be empty".into())),
    };
    let criterion = match object.get("criterion") {
        Some(Value::Str(s)) if !s.is_blank() => s.clone(),
        _ => return Err(fail("criterion must not be empty".into())),
    };
    let raw_path = match object.get("path") {
        Some(Value::Str(s)) if !s.is_blank() => s.clone(),
        _ => return Err(fail("a document review needs a document path".into())),
    };
    let encoded = crate::request::encode_path(&raw_path)?;
    let path = os::abspath(&os::expanduser(&encoded));
    if !std::fs::metadata(os::os_path(&path)).map(|m| m.is_file()).unwrap_or(false) {
        return Err(fail(format!("the document does not exist: {}", raw_path.display())));
    }
    Ok(DocumentRequest {
        version: PROTOCOL_VERSION.into(),
        review_id,
        criterion,
        path: PyStr::decode_surrogateescape(&path),
    })
}

// ---------------------------------------------------------------------------
// diff payload
// ---------------------------------------------------------------------------

pub(crate) static HUNK_HEADER: std::sync::LazyLock<Regex> =
    std::sync::LazyLock::new(|| Regex::new(r"^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@(.*)$").expect("hunk pattern"));

#[derive(Debug, Clone, PartialEq)]
pub struct DiffLine {
    pub kind: &'static str,
    pub old_line: Option<u64>,
    pub new_line: Option<u64>,
    pub text: String,
}

impl DiffLine {
    pub(crate) fn payload(&self) -> Value {
        Value::Object(
            Object::new()
                .with("type", self.kind)
                .with("old_line", self.old_line.map(|n| Value::Int(n as i128)))
                .with("new_line", self.new_line.map(|n| Value::Int(n as i128)))
                .with("text", self.text.as_str()),
        )
    }
}

fn digits_value(text: &str) -> u64 {
    text.chars().filter_map(|c| c.to_digit(10)).fold(0u64, |acc, d| acc.saturating_mul(10).saturating_add(d as u64))
}

/// Splits one file patch into display lines, with counts and a binary flag.
pub fn parse_patch(patch: &[u8]) -> (Vec<DiffLine>, usize, usize, bool) {
    let text = String::from_utf8_lossy(patch);
    let mut lines = Vec::new();
    let (mut added, mut removed, mut binary) = (0, 0, false);
    let (mut old_line, mut new_line): (Option<u64>, Option<u64>) = (None, None);
    let mut in_hunk = false;
    let meta = |raw: &str| DiffLine { kind: "meta", old_line: None, new_line: None, text: raw.to_string() };
    for raw in split_patch_lines(&text) {
        if let Ok(Some(header)) = HUNK_HEADER.captures(raw) {
            in_hunk = true;
            old_line = Some(digits_value(header.get(1).map_or("", |m| m.as_str()))).filter(|n| *n != 0);
            new_line = Some(digits_value(header.get(3).map_or("", |m| m.as_str()))).filter(|n| *n != 0);
            lines.push(meta(raw));
            continue;
        }
        if !in_hunk {
            if raw.starts_with("Binary files ") || raw == "GIT binary patch" {
                binary = true;
            }
            if !raw.is_empty() {
                lines.push(meta(raw));
            }
            continue;
        }
        let rest = || raw.char_indices().nth(1).map_or("", |(i, _)| &raw[i..]).to_string();
        if raw.starts_with('\\') {
            lines.push(meta(raw));
        } else if raw.starts_with('+') {
            added += 1;
            lines.push(DiffLine { kind: "add", old_line: None, new_line, text: rest() });
            new_line = Some(new_line.unwrap_or(0) + 1);
        } else if raw.starts_with('-') {
            removed += 1;
            lines.push(DiffLine { kind: "remove", old_line, new_line: None, text: rest() });
            old_line = Some(old_line.unwrap_or(0) + 1);
        } else if raw.is_empty() || raw.starts_with(' ') {
            lines.push(DiffLine { kind: "context", old_line, new_line, text: if raw.is_empty() { String::new() } else { rest() } });
            old_line = Some(old_line.unwrap_or(0) + 1);
            new_line = Some(new_line.unwrap_or(0) + 1);
        } else {
            lines.push(meta(raw));
        }
    }
    (lines, added, removed, binary)
}

fn status_for(entry: &StatusEntry) -> &'static str {
    if matches!(entry.kind, EntryKind::Untracked | EntryKind::Added) {
        "added"
    } else if entry.original_path.as_ref().is_some_and(|p| !p.is_empty()) {
        "renamed"
    } else if entry.is_deleted() {
        "deleted"
    } else if entry.mode_head == "000000" {
        "added"
    } else {
        "modified"
    }
}

pub fn language_for(path: &PyStr) -> Option<&'static str> {
    let display = path.display();
    let name = display.rsplit('/').next().unwrap_or("").to_lowercase();
    match name.as_str() {
        "makefile" => return Some("makefile"),
        "dockerfile" => return Some("dockerfile"),
        "gemfile" | "rakefile" => return Some("ruby"),
        _ => {}
    }
    let dot = name.rfind('.')?;
    if dot == 0 {
        return None;
    }
    Some(match &name[dot + 1..] {
        "py" | "pyi" => "python",
        "js" | "mjs" | "cjs" | "jsx" => "javascript",
        "ts" | "tsx" => "typescript",
        "rs" => "rust",
        "go" => "go",
        "proto" => "protobuf",
        "yml" => "yaml",
        "sh" | "bash" | "zsh" => "bash",
        "md" | "markdown" => "markdown",
        "html" | "htm" | "vue" => "xml",
        "rb" => "ruby",
        "pl" => "perl",
        "cs" => "csharp",
        "kt" => "kotlin",
        "swift" => "swift",
        "scala" => "scala",
        "lua" => "lua",
        _ => return None,
    })
}

fn read_for_highlighting(git: &dyn Git, file: &ReadFile, binary: bool) -> Option<String> {
    if binary {
        return None;
    }
    let ReadFile { root, range, entry, .. } = *file;
    let raw = if let Some(planned) = file.planned {
        let is_text_file = |change: &StatusEntry| matches!(change.mode_worktree.as_str(), Some("100644" | "100755"));
        if !planned.changes.get(&entry.path).is_some_and(is_text_file) {
            return None;
        }
        if std::fs::metadata(os::os_path(&snapshot::absolute_path(root, &entry.path).ok()?)).is_ok_and(|on_disk| on_disk.len() > MAX_HIGHLIGHT_BYTES) {
            return None;
        }
        snapshot::planned_content(planned, root, &entry.path).ok()??
    } else if range.head.is_some() || entry.staged {
        if entry.mode_worktree != "100644" && entry.mode_worktree != "100755" {
            return None;
        }
        let size = git.run(root, &git::args(&["cat-file", "-s", &entry.blob]), &[0]).ok()?;
        if String::from_utf8_lossy(&size).trim().parse::<u64>().ok()? > MAX_HIGHLIGHT_BYTES {
            return None;
        }
        git.run(root, &git::args(&["cat-file", "blob", &entry.blob]), &[0]).ok()?
    } else {
        let absolute = snapshot::absolute_path(root, &entry.path).ok()?;
        let metadata = std::fs::metadata(os::os_path(&absolute)).ok()?;
        if metadata.len() > MAX_HIGHLIGHT_BYTES {
            return None;
        }
        std::fs::read(os::os_path(&absolute)).ok().filter(|raw| snapshot::hash_of_file(raw) == file.snapshot.content_hash)?
    };
    if raw.len() as u64 > MAX_HIGHLIGHT_BYTES {
        return None;
    }
    if raw.contains(&0) {
        return None;
    }
    Some(String::from_utf8_lossy(&raw).into_owned())
}

fn collect_file_diffs(git: &dyn Git, repository: &Repository) -> Result<(RepositorySnapshot, Range, Vec<Object>)> {
    let mut diffs = Vec::new();
    let (snapshot, range) = snapshot::read_repository(git, repository, &mut |read| {
        let entry = read.entry;
        let (lines, added, removed, binary) = parse_patch(read.patch);
        let mut file = Object::new()
            .with("repository", &repository.root)
            .with("path", &entry.path)
            .with("old_path", entry.original_path.clone())
            .with("status", status_for(entry))
            .with("binary", binary)
            .with("added", added)
            .with("removed", removed)
            .with("lines", Value::Array(lines.iter().map(DiffLine::payload).collect()));
        if entry.staged {
            file.insert("staged", Value::Bool(true));
        }
        if let Some(language) = language_for(&entry.path) {
            file.insert("language", Value::from(language));
        }
        if let Some(text) = read_for_highlighting(git, read, binary) {
            if language_for(&entry.path) == Some("markdown") {
                let mut blocks = markdown::blocks(&text.replace("\r\n", "\n").replace('\r', "\n"));
                mark_fence_languages(&mut blocks);
                file.insert("md_blocks", Value::Array(blocks.into_iter().map(Value::Object).collect()));
            }
            file.insert("text", Value::from(text));
        }
        diffs.push(file);
        Ok(())
    })?;
    Ok((snapshot, range, diffs))
}

/// The revisions a range review compares, for the page to name; absent for a
/// working-tree review against `HEAD`.
fn range_payload(repository: &Repository, range: &Range) -> Value {
    let (base, head) = match (&range.pull_request, &repository.base) {
        (Some(pr), _) => (Value::from(&pr.base_ref), Value::from(&pr.head_ref)),
        (None, Some(base)) => (Value::from(base.as_str()), repository.head.as_deref().map(Value::from).unwrap_or(Value::Null)),
        (None, None) => return Value::Null,
    };
    Value::Object(
        Object::new()
            .with("base", base)
            .with("head", head)
            .with("baseline", range.baseline.as_str())
            .with("head_commit", range.head.as_deref().map(Value::from).unwrap_or(Value::Null))
            .with("pull_request", range.pull_request.as_ref().map(|pr| pr.payload()).unwrap_or(Value::Null)),
    )
}

fn int_field(object: &Object, key: &str) -> i128 {
    object.get(key).and_then(Value::as_int).unwrap_or(0)
}

pub fn check_linked_guide(git: &dyn Git, request: &ReviewRequest) -> Result<()> {
    let mut repositories = Vec::new();
    for repository in &request.repositories {
        let (_, _, files) = collect_file_diffs(git, repository)?;
        repositories.push(Object::new().with("files", Value::Array(files.into_iter().map(Value::Object).collect())));
    }
    build_guide(request.guide.as_ref(), &repositories).map(|_| ())
}

pub fn build_payload(git: &dyn Git, request: &ReviewRequest) -> Result<(Value, String)> {
    let mut snapshots = Vec::new();
    let mut repositories = Vec::new();
    let mut ranges = Vec::new();
    let (mut total_files, mut total_added, mut total_removed) = (0usize, 0i128, 0i128);
    for repository in &request.repositories {
        let (snapshot, range, diffs) = collect_file_diffs(git, repository)?;
        snapshots.push(snapshot);
        let added: i128 = diffs.iter().map(|d| int_field(d, "added")).sum();
        let removed: i128 = diffs.iter().map(|d| int_field(d, "removed")).sum();
        total_files += diffs.len();
        total_added += added;
        total_removed += removed;
        let paths = repository
            .paths
            .as_ref()
            .filter(|p| !p.is_empty())
            .map(|p| Value::Array(p.iter().map(Value::from).collect()));
        let staged = repository.staged.as_ref().map(|p| Value::Array(p.iter().map(Value::from).collect()));
        repositories.push(
            Object::new()
                .with("root", &repository.root)
                .with("paths", paths)
                .with("staged", staged)
                .with("range", range_payload(repository, &range))
                .with("added", Value::Int(added))
                .with("removed", Value::Int(removed))
                .with("files", Value::Array(diffs.into_iter().map(Value::Object).collect())),
        );
        ranges.push((repository, range));
    }
    let shown = snapshot::join_snapshots(snapshots)?;
    if let Some(guide) = &request.guide {
        validate_guide_snapshot(guide, &shown)?;
    }
    let guide = build_guide(request.guide.as_ref(), &repositories)?;
    let agent_checks = crate::agent_checks::rows(git, &ranges).unwrap_or_else(|error| {
        crate::diag::write(&format!("{PRODUCER}: the page does not show the checks of the agent: {}\n", error.message()));
        None
    });
    let mut payload = Object::new()
        .with("version", PROTOCOL_VERSION)
        .with("review_id", &request.review_id)
        .with("criterion", &request.criterion)
        .with("repositories", Value::Array(repositories.into_iter().map(Value::Object).collect()))
        .with(
            "totals",
            Object::new()
                .with("files", total_files)
                .with("added", Value::Int(total_added))
                .with("removed", Value::Int(total_removed)),
        )
        .with("guide", guide);
    if let Some(agent_checks) = agent_checks {
        payload.insert("agent_checks", agent_checks);
    }
    Ok((Value::Object(payload), shown.fingerprint))
}

fn pystr_field(object: &Object, key: &str) -> PyStr {
    object.get(key).and_then(Value::as_pystr).cloned().unwrap_or_default()
}

fn build_guide(guide: Option<&Value>, repositories: &[Object]) -> Result<Value> {
    let files: Vec<&Object> = repositories
        .iter()
        .flat_map(|r| r.get("files").and_then(Value::as_array).into_iter().flatten())
        .filter_map(Value::as_object)
        .collect();
    let identity = |file: &Object| (pystr_field(file, "repository"), pystr_field(file, "path"));
    let mut chapters = Vec::new();
    let mut result = Object::new().with("authored", guide.is_some());
    let of_story = guide.and_then(|guide| crate::guide::story_chapters(guide, &files));
    match guide.filter(|guide| guide.get("chapters").is_some()) {
        Some(guide) => {
            let mut covered = vec![false; files.len()];
            for chapter in guide.get("chapters").and_then(Value::as_array).into_iter().flatten() {
                let mut members = Vec::new();
                for reference in chapter.get("files").and_then(Value::as_array).into_iter().flatten() {
                    let wanted = (
                        reference.get("repository").and_then(Value::as_pystr).cloned().unwrap_or_default(),
                        reference.get("path").and_then(Value::as_pystr).cloned().unwrap_or_default(),
                    );
                    let Some(index) = files.iter().position(|f| identity(f) == wanted) else {
                        return Err(Error::Result(format!(
                            "guide references a file outside the captured diff: {}",
                            wanted.1.display()
                        )));
                    };
                    if covered[index] {
                        return Err(Error::Result(format!("duplicate guide file reference: {}", wanted.1.display())));
                    }
                    covered[index] = true;
                    members.push(Value::from(index));
                }
                let mut out = Object::new()
                    .with("title", chapter.get("title").cloned().unwrap_or(Value::Null))
                    .with("summary", chapter.get("summary").cloned().unwrap_or(Value::Null))
                    .with("file_indices", Value::Array(members));
                if let Some(steps) = chapter.get("steps").and_then(Value::as_array) {
                    let mut out_steps = Vec::new();
                    for step in steps {
                        let wanted = (
                            step.get("repository").and_then(Value::as_pystr).cloned().unwrap_or_default(),
                            step.get("path").and_then(Value::as_pystr).cloned().unwrap_or_default(),
                        );
                        let Some(index) = files.iter().position(|f| identity(f) == wanted) else {
                            return Err(Error::Result(format!(
                                "guide step references a file outside the captured diff: {}",
                                wanted.1.display()
                            )));
                        };
                        out_steps.push(Value::Object(
                            Object::new()
                                .with("title", step.get("title").cloned().unwrap_or(Value::Null))
                                .with("note", step.get("note").cloned().unwrap_or(Value::Null))
                                .with("file_index", Value::from(index))
                                .with("lines", step.get("lines").cloned().unwrap_or(Value::Null)),
                        ));
                    }
                    out.insert("steps", Value::Array(out_steps));
                }
                chapters.push(Value::Object(out));
            }
            let remaining: Vec<Value> = (0..files.len()).filter(|i| !covered[*i]).map(Value::from).collect();
            if !remaining.is_empty() {
                let (title, summary) = crate::guide::other_changes(guide);
                chapters.push(Value::Object(
                    Object::new()
                        .with("title", title)
                        .with("summary", summary)
                        .with("file_indices", Value::Array(remaining)),
                ));
            }
        }
        None if of_story.is_some() => chapters = of_story.unwrap_or_default(),
        None => {
            let mut groups: Vec<((PyStr, PyStr), Vec<Value>)> = Vec::new();
            for (index, file) in files.iter().enumerate() {
                let path = pystr_field(file, "path");
                let directory = match path.as_wtf8().iter().rposition(|&b| b == b'/') {
                    Some(cut) => PyStr::from_wtf8_unchecked(path.as_wtf8()[..cut].to_vec()),
                    None => PyStr::from("Root files"),
                };
                let key = (pystr_field(file, "repository"), directory);
                match groups.iter_mut().find(|(k, _)| *k == key) {
                    Some((_, members)) => members.push(Value::from(index)),
                    None => groups.push((key, vec![Value::from(index)])),
                }
            }
            for ((root, directory), members) in groups {
                let title = if repositories.len() > 1 {
                    let mut t = root.clone();
                    t.push_str(" \u{00B7} ");
                    t.push_pystr(&directory);
                    t
                } else {
                    directory
                };
                chapters.push(Value::Object(
                    Object::new()
                        .with("title", title)
                        .with("summary", "Grouped by directory, not by behavior.")
                        .with("file_indices", Value::Array(members)),
                ));
            }
        }
    }
    result.insert("chapters", Value::Array(chapters));
    match guide {
        Some(guide) if crate::guide::is_linked(guide) => {
            for (key, value) in crate::guide::resolve(guide, &files)?.iter() {
                result.insert(key.clone(), value.clone());
            }
        }
        Some(guide) => {
            for key in ["summary", "before", "after", "flow", "diagram", "ui"] {
                if let Some(value) = guide.get(key) {
                    result.insert(key, value.clone());
                }
            }
        }
        None => result.insert(
            "summary",
            Value::from(
                "No agent-authored guide was supplied. These directory groups show every scoped file without inferring what the change does.",
            ),
        ),
    }
    Ok(Value::Object(result))
}

// ---------------------------------------------------------------------------
// document payload
// ---------------------------------------------------------------------------

fn mark_fence_languages(blocks: &mut [Object]) {
    for block in blocks {
        if !matches!(block.get("kind"), Some(k) if k.is_str("code")) {
            continue;
        }
        let Some(source) = block.get("source").and_then(Value::as_pystr).map(PyStr::display) else {
            continue;
        };
        let opening = py_strip(source.split('\n').next().unwrap_or(""));
        let info = py_strip(opening.trim_start_matches(['`', '~']));
        let language = info.split(crate::pystr::py_isspace_char).find(|w| !w.is_empty()).unwrap_or("");
        block.insert("language", Value::from(language));
    }
}

pub fn build_document_payload(request: &DocumentRequest) -> Result<(Value, String)> {
    let path = request.path_bytes()?;
    let raw = std::fs::read(os::os_path(&path))
        .map_err(|e| Error::Document(format!("the document could not be read: {}", os_error(&e, Some(&path)))))?;
    let decoded = String::from_utf8_lossy(&raw);
    // Text mode reading translates every line ending to "\n" first.
    let text = decoded.replace("\r\n", "\n").replace('\r', "\n");
    let mut blocks = markdown::blocks(&text);
    mark_fence_languages(&mut blocks);
    let shown = crate::ledger::text_fingerprint(&path, &raw, &request.criterion)?;
    let payload = Value::Object(
        Object::new()
            .with("version", PROTOCOL_VERSION)
            .with("review_id", &request.review_id)
            .with("criterion", &request.criterion)
            .with("path", &request.path)
            .with("name", PyStr::decode_surrogateescape(&os::basename(&path)))
            .with("lines", py_splitlines(&text).len())
            .with("rows", Value::Array(markdown::rows(&text).into_iter().map(Value::Object).collect()))
            .with("blocks", Value::Array(blocks.into_iter().map(Value::Object).collect())),
    );
    Ok((payload, shown))
}

// ---------------------------------------------------------------------------
// decisions
// ---------------------------------------------------------------------------

type LineKey = (PyStr, PyStr, &'static str);

enum Index {
    Diff(Vec<(LineKey, Vec<i128>)>),
    Document(Vec<i128>),
}

fn line_index(payload: &Value) -> Index {
    let mut index: Vec<(LineKey, Vec<i128>)> = Vec::new();
    let mut add = |key: LineKey, line: i128| match index.iter_mut().find(|(k, _)| *k == key) {
        Some((_, lines)) => lines.push(line),
        None => index.push((key, vec![line])),
    };
    for repository in payload.get("repositories").and_then(Value::as_array).into_iter().flatten() {
        for file in repository.get("files").and_then(Value::as_array).into_iter().flatten() {
            let Some(file) = file.as_object() else { continue };
            let (root, path) = (pystr_field(file, "repository"), pystr_field(file, "path"));
            for line in file.get("lines").and_then(Value::as_array).into_iter().flatten() {
                if let Some(n) = line.get("new_line").and_then(Value::as_int) {
                    add((root.clone(), path.clone(), "new"), n);
                }
                if let Some(n) = line.get("old_line").and_then(Value::as_int) {
                    add((root.clone(), path.clone(), "old"), n);
                }
            }
        }
    }
    Index::Diff(index)
}

fn document_line_index(payload: &Value) -> Index {
    let mut lines = Vec::new();
    for block in payload.get("blocks").and_then(Value::as_array).into_iter().flatten() {
        let start = block.get("start").and_then(Value::as_int).unwrap_or(0);
        let end = block.get("end").and_then(Value::as_int).unwrap_or(-1);
        lines.extend(start..=end);
    }
    Index::Document(lines)
}

#[derive(Debug)]
struct DecisionError(String);

fn semantic_message(error: Error) -> DecisionError {
    let message = error.message();
    DecisionError(match message.as_str() {
        "the reviewer requested changes without feedback" => "a request for changes needs at least one comment".into(),
        "the reviewer returned annotations for a cancelled review" => {
            "a cancelled review must not carry annotations".into()
        }
        _ => message,
    })
}

fn line_number(value: Option<&Value>) -> (Option<i128>, String) {
    match value {
        Some(Value::Int(n)) => (Some(*n), n.to_string()),
        Some(Value::BigInt(d)) => (None, d.clone()),
        other => (None, crate::request::value_repr(other)),
    }
}

fn parse_decision(payload: &Value, review_id: &PyStr, document: Option<&PyStr>, index: &Index) -> std::result::Result<ReviewResult, DecisionError> {
    let fail = |m: String| DecisionError(m);
    let Some(object) = payload.as_object() else {
        return Err(fail("the decision must be a JSON object".into()));
    };
    let decision = object.get("decision");
    let decision = match decision {
        Some(Value::Str(d)) if DECISIONS.iter().any(|k| d == k) => d.display(),
        other => return Err(fail(format!("unknown decision: {}", crate::request::value_repr(other)))),
    };
    let Some(raw) = object.get("annotations").and_then(Value::as_array) else {
        return Err(fail("the annotations must be a list".into()));
    };
    let mut annotations = Vec::new();
    for item in raw {
        let well_formed = match document {
            Some(path) => is_document_annotation(item, path),
            None => is_annotation(item),
        };
        if !well_formed {
            return Err(fail("malformed annotation".into()));
        }
        let text = item.get("text").and_then(Value::as_pystr).expect("checked").strip();
        if text.is_empty() {
            return Err(fail("an annotation must carry text".into()));
        }
        let target = item.get("target").and_then(Value::as_object).expect("checked");
        if !matches!(target.get("scope"), Some(s) if s.is_str("line")) {
            annotations.push(Value::Object(
                Object::new().with("text", text).with("target", Object::new().with("scope", "review")),
            ));
            continue;
        }
        match (document, index) {
            (Some(path), Index::Document(lines)) => {
                for field in ["start_line", "end_line"] {
                    let (number, shown) = line_number(target.get(field));
                    if !number.is_some_and(|n| lines.contains(&n)) {
                        return Err(fail(format!("{field} {shown} is not a line of {}", path.display())));
                    }
                }
                annotations.push(Value::Object(
                    Object::new().with("text", text).with(
                        "target",
                        Object::new()
                            .with("scope", "line")
                            .with("path", path)
                            .with("start_line", target.get("start_line").cloned().unwrap_or(Value::Null))
                            .with("end_line", target.get("end_line").cloned().unwrap_or(Value::Null)),
                    ),
                ));
            }
            (None, Index::Diff(entries)) => {
                let repository = pystr_field(target, "repository");
                let path = pystr_field(target, "path");
                let side = if matches!(target.get("side"), Some(s) if s.is_str("old")) { "old" } else { "new" };
                let key = (repository.clone(), path.clone(), side);
                let Some((_, available)) = entries.iter().find(|(k, _)| *k == key) else {
                    return Err(fail(format!("the comment target {} is not part of this review", py_repr(&path))));
                };
                for field in ["start_line", "end_line"] {
                    let (number, shown) = line_number(target.get(field));
                    if !number.is_some_and(|n| available.contains(&n)) {
                        return Err(fail(format!(
                            "{field} {shown} is not a line of {} in this review",
                            py_repr(&path)
                        )));
                    }
                }
                annotations.push(Value::Object(
                    Object::new().with("text", text).with(
                        "target",
                        Object::new()
                            .with("scope", "line")
                            .with("repository", repository)
                            .with("path", path)
                            .with("side", side)
                            .with("start_line", target.get("start_line").cloned().unwrap_or(Value::Null))
                            .with("end_line", target.get("end_line").cloned().unwrap_or(Value::Null)),
                    ),
                ));
            }
            _ => return Err(fail("malformed annotation".into())),
        }
    }
    let result = ReviewResult { decision, annotations, review_id: review_id.clone(), shown: None };
    validate_decision_semantics(&result).map_err(semantic_message)?;
    Ok(result)
}

// ---------------------------------------------------------------------------
// the page and the server
// ---------------------------------------------------------------------------

/// One review, built and checked by the reviewer process, ready to be shown
/// either on its own page or in the inbox.
pub(crate) struct Prepared {
    pub(crate) title: PyStr,
    pub(crate) places: Vec<PyStr>,
    pub(crate) review_id: PyStr,
    pub(crate) document: Option<PyStr>,
    pub(crate) payload: Value,
    pub(crate) mode: &'static str,
    pub(crate) screenshots: Option<Screenshots>,
}

fn boot(token: &str, mode: &str, page: u64, keeps_draft: bool) -> Value {
    let diff = mode == "diff";
    let boot = Object::new()
        .with("url", format!("/{token}/"))
        .with("page", Value::Int(page as i128))
        .with("maxLines", MAX_RENDERED_LINES_PER_FILE)
        .with("mode", mode)
        .with("reviewUrl", if diff { "api/review" } else { "api/doc" })
        .with("decisionUrl", if diff { "api/decision" } else { "api/doc-decision" })
        .with("keepsDraft", keeps_draft);
    Value::Object(boot)
}

fn render_page(boot: &Value, nonce: &str, menu: Option<&str>, asset_base: &str) -> String {
    with_look(PAGE_TEMPLATE, asset_base)
        .replace("__SENPAI_MENU__", menu.unwrap_or_default())
        .replace("__SENPAI_NONCE__", nonce)
        .replace("__HTML_REVIEW_BOOT__", &json::dumps(boot, json::COMPACT))
        .replace("__HTML_DIFF_VIEW__", DIFF_VIEW)
        .replace("__HTML_GUIDE_VIEW__", GUIDE_VIEW)
        .replace("__HTML_QUESTIONS_VIEW__", QUESTIONS_VIEW)
}

pub(crate) fn serve_code_page_for_fragment(request: tiny_http::Request, visitor: Visitor) {
    let nonce = os::token_urlsafe(24);
    let boot = Object::new().with("url", "../").with("home", "../").with("mode", "diff").with("maxLines", MAX_RENDERED_LINES_PER_FILE).with("readOnly", true).with("keepsDraft", false);
    let menu = format!("{}<a class=\"to-list\" href=\"../#/pulls\">‹ Pull request</a>", menu("../", visitor));
    let body = render_page(&Value::Object(boot), &nonce, Some(&menu), "../").replacen("<body>", "<body class=\"read-only\">", 1);
    let policy = visitor.policy(format!("{PAGE_POLICY}; frame-ancestors 'none'; script-src 'nonce-{nonce}'"));
    respond_with_policy(request, 200, visitor.page(body).into_bytes(), "text/html; charset=utf-8", &policy);
}

#[derive(Clone, Copy, PartialEq, PartialOrd)]
struct Stamp {
    turn: u64,
    number: u64,
}

struct State {
    result: Option<ReviewResult>,
    page: u64,
    closing: Option<u64>,
    draft: Option<Value>,
    draft_stamp: Option<Stamp>,
    turn: u64,
}

type Refusal = (u16, &'static str);

impl State {
    fn check(&self, turn: Option<u64>) -> std::result::Result<(), Refusal> {
        if self.result.is_some() {
            Err((409, NOT_WAITING))
        } else if self.turn == 0 || turn == Some(self.turn) {
            Ok(())
        } else {
            Err(PAUSED)
        }
    }
}

pub(crate) struct Session {
    review_id: PyStr,
    document: Option<PyStr>,
    payload_json: Vec<u8>,
    screenshots: Option<Screenshots>,
    index: Index,
    token: String,
    mode: &'static str,
    state: Mutex<State>,
    decided: Condvar,
    requests: AtomicU64,
    close_generation: AtomicU64,
    stopped: AtomicBool,
    close_grace: Option<Duration>,
    talk: Talk,
}

impl Session {
    /// A session for one prepared payload. Without a close grace, closing the
    /// page never withdraws the review: the inbox keeps it until a decision.
    pub(crate) fn new(prepared: &Prepared, token: String, close_grace: Option<Duration>) -> Self {
        let index = match prepared.mode {
            "document" => document_line_index(&prepared.payload),
            _ => line_index(&prepared.payload),
        };
        Session {
            review_id: prepared.review_id.clone(),
            document: prepared.document.clone(),
            payload_json: json::dumps(&prepared.payload, json::COMPACT).into_bytes(),
            screenshots: prepared.screenshots.clone(),
            index,
            token,
            mode: prepared.mode,
            state: Mutex::new(State { result: None, page: 0, closing: None, draft: None, draft_stamp: None, turn: 0 }),
            decided: Condvar::new(),
            requests: AtomicU64::new(0),
            close_generation: AtomicU64::new(0),
            stopped: AtomicBool::new(false),
            close_grace,
            talk: Talk::new(None, &prepared.payload),
        }
    }

    pub(crate) fn answered_with(self, key: Option<String>, payload: &Value) -> Self {
        Self { talk: Talk::new(key, payload), ..self }
    }

    pub(crate) fn talk(&self) -> &Talk {
        &self.talk
    }

    fn line_target(&self, target: &Value) -> std::result::Result<Value, String> {
        let comment = Object::new().with("text", "a question").with("target", target.clone());
        let decision = Object::new().with("decision", "request-changes").with("annotations", vec![Value::Object(comment)]);
        let checked = parse_decision(&Value::Object(decision), &self.review_id, self.document.as_ref(), &self.index).map_err(|e| e.0)?;
        Ok(checked.annotations.first().and_then(|comment| comment.get("target")).cloned().unwrap_or(Value::Null))
    }

    pub(crate) fn token(&self) -> &str {
        &self.token
    }

    /// A decision, cancellation or withdrawal has ended this review.
    pub(crate) fn settled(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    /// The page has been requested at least once.
    pub(crate) fn opened(&self) -> bool {
        self.requests.load(Ordering::SeqCst) > 0
    }

    fn cancelled(&self) -> ReviewResult {
        ReviewResult { decision: "cancelled".into(), annotations: Vec::new(), review_id: self.review_id.clone(), shown: None }
    }

    /// Records the person's decision unless the review already ended. The
    /// reply goes out while the state is locked, so a withdrawal cannot land
    /// between it and the record, and the reply precedes the process exit.
    fn decide(&self, turn: Option<u64>, result: ReviewResult, reply: impl FnOnce(std::result::Result<(), Refusal>)) {
        let mut state = self.state.lock().expect("session state");
        let checked = state.check(turn);
        reply(checked);
        if checked.is_ok() {
            state.result = Some(result);
            state.draft = None;
            self.stopped.store(true, Ordering::SeqCst);
            self.decided.notify_all();
        }
    }

    fn submit(&self, result: ReviewResult) {
        let mut state = self.state.lock().expect("session state");
        if state.result.is_none() {
            state.result = Some(result);
            state.draft = None;
        }
        self.stopped.store(true, Ordering::SeqCst);
        self.decided.notify_all();
    }

    pub(crate) fn stop(&self) {
        self.submit(self.cancelled());
    }

    fn boot(&self) -> Value {
        boot(&self.token, self.mode, self.next_page(), self.keeps_draft())
    }

    fn keeps_draft(&self) -> bool {
        self.close_grace.is_none()
    }

    fn keep_draft(&self, turn: Option<u64>, number: u64, draft: Value) -> std::result::Result<(), Refusal> {
        let mut state = self.state.lock().expect("session state");
        state.check(turn)?;
        let stamp = Some(Stamp { turn: state.turn, number });
        if state.draft_stamp >= stamp {
            return Err((409, "a newer draft of this page is here already"));
        }
        state.draft = Some(draft);
        state.draft_stamp = stamp;
        Ok(())
    }

    fn activate(&self) -> std::result::Result<Object, Refusal> {
        let mut state = self.state.lock().expect("session state");
        if state.result.is_some() {
            return Err((409, NOT_WAITING));
        }
        state.turn += 1;
        self.talk.wake();
        let stamp = state.draft_stamp.map(|Stamp { turn, number }| vec![Value::Int(turn.into()), Value::Int(number.into())]);
        Ok(Object::new().with("turn", Value::Int(state.turn.into())).with("stamp", stamp).with("draft", state.draft.clone()))
    }

    fn next_page(&self) -> u64 {
        let mut state = self.state.lock().expect("session state");
        state.page += 1;
        state.closing = None;
        self.close_generation.fetch_add(1, Ordering::SeqCst);
        state.page
    }

    /// A page is closing: withdraw the review unless a newer page exists or is
    /// requested within the grace period.
    fn begin_close(self: &Arc<Self>, page: u64) {
        let Some(grace) = self.close_grace else {
            return;
        };
        let mut state = self.state.lock().expect("session state");
        if state.result.is_some() || state.closing.is_some() || page != state.page {
            return;
        }
        let generation = self.close_generation.fetch_add(1, Ordering::SeqCst) + 1;
        state.closing = Some(generation);
        let session = Arc::clone(self);
        thread::spawn(move || {
            thread::sleep(grace);
            let still_closing = session.state.lock().map(|s| s.closing == Some(generation)).unwrap_or(false);
            if still_closing {
                session.stop();
            }
        });
    }

    /// Blocks until the review ends, by a decision or by one of these limits.
    pub(crate) fn end_at_limits(&self, lifetime: Option<Duration>, idle: Option<Duration>, starter: Option<&Starter>) {
        let started = Instant::now();
        let mut state = self.state.lock().expect("session state");
        while !self.settled() {
            let idle = idle.filter(|_| !self.opened());
            let left = [lifetime, idle].into_iter().flatten().min().map(|limit| limit.saturating_sub(started.elapsed()));
            if left.is_some_and(|left| left.is_zero()) || starter.is_some_and(Starter::is_gone) {
                drop(state);
                return self.stop();
            }
            state = match left.into_iter().chain(starter.map(|_| Starter::LOOK_EVERY)).min() {
                Some(most) => self.decided.wait_timeout(state, most).expect("session state").0,
                None => self.decided.wait(state).expect("session state"),
            };
        }
    }

    pub(crate) fn wait(&self) -> ReviewResult {
        let mut state = self.state.lock().expect("session state");
        while state.result.is_none() {
            state = self.decided.wait(state).expect("session state");
        }
        // The session keeps its decision, so a late one is refused.
        state.result.clone().expect("decided")
    }
}

pub(crate) fn constant_time_eq(a: &str, b: &str) -> bool {
    if !a.is_ascii() || !b.is_ascii() || a.len() != b.len() {
        return false;
    }
    a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

pub(crate) fn respond(request: tiny_http::Request, status: u16, body: Vec<u8>, content_type: &str) {
    respond_with_policy(request, status, body, content_type, CONTENT_SECURITY_POLICY);
}

pub(crate) fn respond_json(request: tiny_http::Request, value: Object) {
    respond(request, 200, json::dumps(&Value::Object(value), json::COMPACT).into_bytes(), "application/json; charset=utf-8");
}

pub(crate) fn respond_with_cookie(request: tiny_http::Request, cookie: &str) {
    respond_empty(request, 204, ("Set-Cookie", cookie));
}

pub(crate) fn redirect(request: tiny_http::Request, to: &str) {
    respond_empty(request, 303, ("Location", to));
}

fn respond_empty(request: tiny_http::Request, status: u16, header: (&str, &str)) {
    let mut response = tiny_http::Response::empty(status);
    for (name, value) in [header, ("Cache-Control", "no-store")] {
        if let Ok(header) = tiny_http::Header::from_bytes(name.as_bytes(), value.as_bytes()) {
            response.add_header(header);
        }
    }
    let _ = request.respond(response);
}

pub(crate) fn respond_with_policy(request: tiny_http::Request, status: u16, body: Vec<u8>, content_type: &str, policy: &str) {
    let length = body.len();
    respond_from(request, status, std::io::Cursor::new(body), length, content_type, policy);
}

pub(crate) fn respond_from(request: tiny_http::Request, status: u16, body: impl Read, length: usize, content_type: &str, policy: &str) {
    respond_encoded(request, status, body, length, content_type, policy, None);
}

fn respond_encoded(request: tiny_http::Request, status: u16, body: impl Read, length: usize, content_type: &str, policy: &str, encoding: Option<&str>) {
    let mut headers = vec![
        ("Content-Security-Policy", policy),
        ("X-Content-Type-Options", "nosniff"),
        ("Referrer-Policy", "no-referrer"),
        ("Cache-Control", "no-store"),
        ("Server", "html-review"),
    ];
    if status != 204 {
        headers.push(("Content-Type", content_type));
    }
    headers.extend(encoding.map(|encoding| ("Content-Encoding", encoding)));
    let mut response = tiny_http::Response::new(status.into(), Vec::new(), body, Some(length), None);
    for (name, value) in headers {
        if let Ok(header) = tiny_http::Header::from_bytes(name.as_bytes(), value.as_bytes()) {
            response.add_header(header);
        }
    }
    let _ = request.respond(response);
}

pub(crate) fn fail(request: tiny_http::Request, status: u16, message: &str) {
    let body = json::dumps(&Value::Object(Object::new().with("error", message)), json::DEFAULT);
    respond(request, status, body.into_bytes(), "application/json; charset=utf-8");
}

/// The path and query of a request target, as `urllib.parse.urlsplit` reads it,
/// so an absolute-form target such as `http://host/<token>/` routes the same.
pub(crate) fn split_target(target: &str) -> (String, String) {
    let mut rest = target;
    if let Some(colon) = rest.find(':') {
        let scheme = &rest[..colon];
        if scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
        {
            rest = &rest[colon + 1..];
        }
    }
    if let Some(after) = rest.strip_prefix("//") {
        rest = after.find(['/', '?', '#']).map_or("", |end| &after[end..]);
    }
    let rest = rest.split_once('#').map_or(rest, |(before, _)| before);
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    (path.to_string(), query.to_string())
}

pub(crate) fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(high), Some(low)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((high * 16 + low) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The non-blank values of `key`, decoded as `urllib.parse.parse_qs` does.
pub(crate) fn query_values<'a>(query: &'a str, key: &'a str) -> impl Iterator<Item = String> + 'a {
    let decode = |part: &str| percent_decode(&part.replace('+', " "));
    query.split('&').filter_map(move |pair| {
        let (name, value) = pair.split_once('=')?;
        (!value.is_empty() && decode(name) == key).then(|| decode(value))
    })
}

pub(crate) fn query_value(query: &str, key: &str) -> Option<String> {
    query_values(query, key).next()
}

pub(crate) fn diagram_asset(request: tiny_http::Request, path: &str) -> Option<tiny_http::Request> {
    if !matches!(path, "/senpai-diagram/" | "/senpai-diagram/mermaid.js") {
        return Some(request);
    }
    if request.method() != &tiny_http::Method::Get {
        fail(request, 405, "diagram assets need GET");
    } else if path == "/senpai-diagram/" {
        let nonce = os::token_urlsafe(24);
        let body = GUIDE_DIAGRAM.replace("__SENPAI_DIAGRAM_NONCE__", &nonce).into_bytes();
        let policy = format!("{DIAGRAM_POLICY}; script-src 'nonce-{nonce}'");
        respond_with_policy(request, 200, body, "text/html; charset=utf-8", &policy);
    } else {
        respond_script(request, MERMAID);
    }
    None
}

fn route(session: &Session, path: &str) -> Option<String> {
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    let first = parts.first()?;
    if !constant_time_eq(first, &session.token) {
        return None;
    }
    session.requests.fetch_add(1, Ordering::SeqCst);
    let rest = &parts[1..];
    Some(match rest {
        [] => "page".into(),
        ["api", "review"] => "review".into(),
        ["api", "decision"] => "decision".into(),
        ["api", "doc"] => "doc".into(),
        ["api", "doc-decision"] => "doc-decision".into(),
        ["api", "closing"] => "closing".into(),
        ["api", "questions"] => "questions".into(),
        ["api", "ask"] => "ask".into(),
        ["api", "take-back"] => "take-back".into(),
        ["api", kind @ ("draft" | "activate")] if session.keeps_draft() => (*kind).into(),
        ["api", "screenshots", _] => "screenshot".into(),
        ["font", name] if FONTS.iter().any(|(n, _)| n == name) => "font".into(),
        ["vendor", name] if VENDOR.iter().any(|(n, _)| n == name) => "vendor".into(),
        _ => return None,
    })
}

pub(crate) fn read_decision(request: &mut tiny_http::Request) -> std::result::Result<Vec<u8>, (u16, &'static str)> {
    let size = request.body_length().ok_or((411, "a decision needs a Content-Length"))?;
    if size > MAX_BODY_BYTES {
        return Err((413, "the decision is too large"));
    }
    let mut body = Vec::with_capacity(size);
    request.as_reader().take(size as u64).read_to_end(&mut body).map_err(|_| (400, "the decision is not valid JSON"))?;
    Ok(body)
}

pub(crate) fn decide(session: &Session, request: tiny_http::Request, is_document: bool, body: &[u8]) {
    let decoded = std::str::from_utf8(body).ok().and_then(|t| json::loads_str(t).ok());
    let Some(decoded) = decoded else {
        return fail(request, 400, "the decision is not valid JSON");
    };
    let document = if is_document { session.document.as_ref() } else { None };
    let parsed = match (&session.index, document) {
        (Index::Document(_), Some(_)) | (Index::Diff(_), None) => {
            parse_decision(&decoded, &session.review_id, document, &session.index)
        }
        _ => Err(DecisionError("malformed annotation".into())),
    };
    match parsed {
        Ok(result) => session.decide(number_of(&request, "turn"), result, |checked| reply_empty(request, checked)),
        Err(DecisionError(message)) => fail(request, 400, &message),
    }
}

#[derive(Clone, Copy)]
pub(crate) enum TalkAction {
    Ask,
    TakeBack,
}

/// Waits for news when the page names the revision that it has.
pub(crate) fn questions(session: &Session, query: &str) -> Object {
    let seen = query_value(query, "seen").and_then(|seen| seen.parse().ok());
    let news = session.talk.page_value(seen);
    let turn = session.state.lock().expect("session state").turn;
    news.with("turn", Value::Int(turn.into()))
}

pub(crate) fn talk(session: &Session, request: tiny_http::Request, action: TalkAction, body: &[u8]) {
    let state = session.state.lock().expect("session state");
    if let Err(refusal @ PAUSED) = state.check(number_of(&request, "turn")) {
        drop(state);
        return reply_empty(request, Err(refusal));
    }
    let done = match action {
        TalkAction::Ask => session.talk.ask(body, |target| session.line_target(target)),
        TalkAction::TakeBack => session.talk.take_back(body),
    };
    drop(state);
    match done {
        Ok(reply) => respond_json(request, reply),
        Err((status, message)) => fail(request, status, &message),
    }
}

fn parse_draft(session: &Session, body: &[u8]) -> Option<Value> {
    let draft = json::loads_str(std::str::from_utf8(body).ok()?).ok()?;
    let has_text = |value: &Value, key: &str| value.get(key).and_then(Value::as_pystr).is_some();
    let is_comment = |comment: &Value| {
        has_text(comment, "text") && comment.get("target").is_some_and(|target| session.line_target(target).is_ok())
    };
    let is_thread = |thread: &Value| has_text(thread, "id") && matches!(thread.get("resolved"), Some(Value::Bool(_))) && is_comment(thread);
    let is_whole = has_text(&draft, "comment")
        && draft.get("threads").and_then(Value::as_array)?.iter().all(is_thread)
        && draft.get("typed").is_some_and(|typed| matches!(typed, Value::Null) || is_comment(typed));
    is_whole.then_some(draft)
}

pub(crate) fn keep_draft(session: &Session, request: tiny_http::Request, body: &[u8]) {
    let Some(draft) = parse_draft(session, body) else {
        return fail(request, 400, "the draft is not valid");
    };
    let Some(number) = number_of(&request, "number") else {
        return fail(request, 400, "the draft needs a number");
    };
    let kept = session.keep_draft(number_of(&request, "turn"), number, draft);
    reply_empty(request, kept);
}

pub(crate) fn activate(session: &Session, request: tiny_http::Request) {
    match session.activate() {
        Ok(kept) => respond_json(request, kept),
        Err((status, message)) => fail(request, status, message),
    }
}

fn number_of(request: &tiny_http::Request, key: &str) -> Option<u64> {
    query_value(&split_target(request.url()).1, key)?.parse().ok()
}

fn reply_empty(request: tiny_http::Request, done: std::result::Result<(), Refusal>) {
    match done {
        Ok(()) => respond(request, 204, Vec::new(), ""),
        Err((status, message)) => fail(request, status, message),
    }
}

pub(crate) fn handle(session: &Arc<Session>, request: tiny_http::Request, has_menu: bool, visitor: Visitor) {
    let (path, query) = split_target(request.url());
    let Some(mut request) = diagram_asset(request, &path) else { return };
    let route = route(session, &path);
    let last = path.rsplit('/').next().unwrap_or("").to_string();
    match request.method() {
        tiny_http::Method::Get => match route.as_deref() {
            Some("page") => {
                let nonce = os::token_urlsafe(24);
                let body = visitor.page(render_page(&session.boot(), &nonce, has_menu.then(|| review_menu(visitor)).as_deref(), "")).into_bytes();
                let images = if session.mode == "diff" { "; img-src 'self'" } else { "" };
                let frames = if visitor == Visitor::Phone { "; frame-ancestors 'none'" } else { "" };
                let policy = visitor.policy(format!("{PAGE_POLICY}{images}{frames}; script-src 'nonce-{nonce}'"));
                respond_with_policy(request, 200, body, "text/html; charset=utf-8", &policy);
            }
            Some("screenshot") => {
                match session.screenshots.as_ref().and_then(|images| images.get(&last)) {
                    Some(bytes) => respond(request, 200, bytes.to_vec(), "image/png"),
                    None => fail(request, 404, "not found"),
                }
            }
            Some("review" | "doc") => {
                respond(request, 200, session.payload_json.clone(), "application/json; charset=utf-8");
            }
            Some("questions") => respond_json(request, questions(session, &query)),
            Some(place @ ("font" | "vendor")) => serve_static(request, place, &last),
            None => fail(request, 404, "not found"),
            Some(other) => {
                let message = format!("{other} needs POST");
                fail(request, 405, &message)
            }
        },
        tiny_http::Method::Post => match route.as_deref() {
            Some("screenshot") => fail(request, 405, "screenshot needs GET"),
            Some(other @ ("page" | "review" | "doc" | "font" | "vendor" | "questions")) => {
                let message = format!("{other} needs POST");
                fail(request, 405, &message)
            }
            Some("closing") => {
                let page = query_value(&query, "page").unwrap_or_default();
                let valid = !page.is_empty() && page.len() <= 9 && page.bytes().all(|b| b.is_ascii_digit());
                match page.parse::<u64>() {
                    Ok(n) if valid && n >= 1 => {
                        session.begin_close(n);
                        respond(request, 204, Vec::new(), "");
                    }
                    _ => fail(request, 400, "a closing report needs the number of the page that is closing"),
                }
            }
            Some(kind @ ("decision" | "doc-decision")) => {
                let is_document = kind == "doc-decision";
                match read_decision(&mut request) {
                    Ok(body) => decide(session, request, is_document, &body),
                    Err((status, message)) => fail(request, status, message),
                }
            }
            Some("draft") => match crate::inbox::read_body(&mut request, MAX_DRAFT_BYTES) {
                Ok(body) => keep_draft(session, request, &body),
                Err((status, message)) => fail(request, status, message),
            },
            Some("activate") => activate(session, request),
            Some(kind @ ("ask" | "take-back")) => {
                let action = if kind == "ask" { TalkAction::Ask } else { TalkAction::TakeBack };
                match read_decision(&mut request) {
                    Ok(body) => talk(session, request, action, &body),
                    Err((status, message)) => fail(request, status, message),
                }
            }
            _ => fail(request, 404, "not found"),
        },
        _ => fail(request, 501, "unsupported method"),
    }
}

/// The address opens the review, so it goes into a file that this process made.
/// A link, a device, or a folder that takes no new name gets it in what is
/// there, with the mode that it has.
pub(crate) fn publish_url(path: Option<&[u8]>, url: &str) {
    let Some(path) = path.filter(|p| !p.is_empty()) else {
        return;
    };
    use std::os::unix::fs::OpenOptionsExt;
    let write = |to: &std::path::Path, how: &mut std::fs::OpenOptions| {
        how.write(true).mode(0o600).open(to).and_then(|mut file| file.write_all(format!("{url}\n").as_bytes()))
    };
    let target = os::os_path(path);
    let write_in_place = || write(target, std::fs::OpenOptions::new().create(true).truncate(true));
    let is_link_or_device = std::fs::symlink_metadata(target).is_ok_and(|found| !found.is_file());
    let written = if is_link_or_device {
        write_in_place()
    } else {
        let staged = [path, format!(".{}", os::uuid4_hex()).as_bytes()].concat();
        let staged = os::os_path(&staged);
        write(staged, std::fs::OpenOptions::new().create_new(true)).and_then(|()| std::fs::rename(staged, target)).or_else(|_| {
            let _ = std::fs::remove_file(staged);
            write_in_place()
        })
    };
    if let Err(error) = written {
        crate::diag::write(&format!(
            "{PRODUCER}: unable to publish the review URL to {} ({})\n",
            PyStr::decode_surrogateescape(path).display(),
            os_error(&error, Some(path))
        ));
    }
}

pub(crate) fn withdraw_url(path: Option<&[u8]>) {
    if let Some(path) = path.filter(|p| !p.is_empty()) {
        let _ = std::fs::remove_file(os::os_path(path));
    }
}

pub(crate) fn start_browser(url: &str) -> Option<std::process::Child> {
    let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    let spawned = std::process::Command::new(opener)
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    spawned
        .inspect_err(|error| crate::diag::write(&format!("{PRODUCER}: unable to open a browser ({error}); open the URL above\n")))
        .ok()
}

pub(crate) fn open_browser(url: &str) -> bool {
    let started = start_browser(url);
    let is_started = started.is_some();
    if let Some(mut child) = started {
        thread::spawn(move || child.wait());
    }
    is_started
}

pub(crate) fn env_flag_enabled(name: &str) -> bool {
    let value = std::env::var(name).unwrap_or_default();
    matches!(py_strip(&value).to_lowercase().as_str(), "" | "0" | "false" | "no" | "off")
}

fn positive_seconds(name: &str, default: f64) -> f64 {
    let raw = std::env::var(name).unwrap_or_default();
    let raw = py_strip(&raw);
    if raw.is_empty() {
        return default;
    }
    match raw.replace('_', "").parse::<f64>() {
        Ok(v) if v > 0.0 => v,
        _ => default,
    }
}

fn duration(seconds: f64) -> Option<Duration> {
    Duration::try_from_secs_f64(seconds).ok()
}

/// Serves the page until a decision arrives, then returns it. The review is
/// bounded: it ends if the client is gone, the lifetime is spent, or the page
/// is never opened.
fn serve_and_wait(session: Arc<Session>, lifetime: f64, idle: f64, browser: bool) -> Result<ReviewResult> {
    let server = tiny_http::Server::http(format!("{HOST}:0"))
        .map_err(|e| Error::Other(format!("unable to start the review page: {e}")))?;
    let port = server.server_addr().to_ip().map(|a| a.port()).unwrap_or(0);
    let url = format!("http://{HOST}:{port}/{}/", session.token);
    let server = Arc::new(server);
    let serving = {
        let server = Arc::clone(&server);
        let session = Arc::clone(&session);
        thread::spawn(move || {
            for request in server.incoming_requests() {
                let session = Arc::clone(&session);
                thread::spawn(move || handle(&session, request, false, Visitor::Computer));
            }
        })
    };
    crate::diag::write(&format!("{PRODUCER}: review page {url}\n"));
    let url_file = std::env::var_os(URL_FILE_ENV).map(|v| os::path_bytes(std::path::Path::new(&v)));
    publish_url(url_file.as_deref(), &url);
    {
        let session = Arc::clone(&session);
        let starter = Starter::find();
        thread::spawn(move || session.end_at_limits(duration(lifetime), duration(idle), Some(&starter)));
    }
    if browser {
        open_browser(&url);
    }
    let result = session.wait();
    withdraw_url(url_file.as_deref());
    server.unblock();
    let _ = serving.join();
    Ok(result)
}

fn read_request_text(argument: &PyStr) -> PyStr {
    if !argument.is_empty() {
        return argument.clone();
    }
    let mut buffer = Vec::new();
    let _ = std::io::stdin().read_to_end(&mut buffer);
    PyStr::decode_surrogateescape(&buffer)
}

fn usage() -> String {
    "usage: senpai html-review [-h] [--review [JSON]] [--review-doc [JSON]] [--rex-block BLOCK]\n".into()
}

/// `senpai html-review --review [JSON] | --review-doc [JSON]`.
pub fn main(argv: &[PyStr]) -> i32 {
    let mut review: Option<PyStr> = None;
    let mut review_doc: Option<PyStr> = None;
    let mut screenshot_dir: Option<PyStr> = None;
    let mut rex_block: Option<PyStr> = None;
    let mut index = 0;
    while index < argv.len() {
        let token = argv[index].display();
        index += 1;
        let (flag, inline) = match token.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f.to_string(), Some(PyStr::from(v))),
            _ => (token.clone(), None),
        };
        let slot = match flag.as_str() {
            "-h" | "--help" => {
                print!("{}\nReview one task-review request in a local browser page and print one result line.\n", usage());
                return crate::EXIT_OK;
            }
            "--review" => &mut review,
            "--review-doc" => &mut review_doc,
            "--ui-screenshots" => &mut screenshot_dir,
            "--rex-block" => &mut rex_block,
            _ => {
                eprintln!("{}{PRODUCER}: error: unrecognized arguments: {token}", usage());
                return crate::EXIT_ERROR;
            }
        };
        let value = match inline {
            Some(v) => v,
            None => match argv.get(index) {
                Some(next) if !next.starts_with("-") || next == "-" => {
                    index += 1;
                    next.clone()
                }
                _ => PyStr::new(),
            },
        };
        *slot = Some(value);
    }
    if review.is_none() && review_doc.is_none() {
        eprintln!("{}{PRODUCER}: a review request is required: --review JSON or --review-doc JSON", usage());
        return crate::EXIT_ERROR;
    }
    let lifetime = positive_seconds(LIFETIME_ENV, LIFETIME_SECONDS);
    let idle = positive_seconds(IDLE_ENV, IDLE_SECONDS);
    let browser = env_flag_enabled(NO_BROWSER_ENV);
    let prepared = (|| -> Result<(Prepared, String)> {
        let directory = screenshot_dir.as_ref().map(|path| path.as_str()
            .ok_or_else(|| Error::Usage("--ui-screenshots must name an absolute UTF-8 path".into()))).transpose()?;
        if let Some(text) = &review_doc {
            if directory.is_some() {
                return Err(Error::Usage("UI screenshots require an HTML diff review".into()));
            }
            let request = parse_document_request(&read_request_text(text))?;
            let (payload, shown) = build_document_payload(&request)?;
            let prepared = Prepared {
                title: request.criterion.clone(),
                places: vec![request.path.clone()],
                review_id: request.review_id.clone(),
                document: Some(request.path.clone()),
                payload,
                mode: "document",
                screenshots: None,
            };
            Ok((prepared, shown))
        } else {
            let request = parse_request(&read_request_text(review.as_ref().expect("one request")))?;
            let (payload, shown) = build_payload(&SystemGit, &request)?;
            let screenshots = Screenshots::load(directory, request.ui())?;
            let prepared = Prepared {
                title: request.criterion.clone(),
                places: request.repositories.iter().map(|r| r.root.clone()).collect(),
                review_id: request.review_id.clone(),
                document: None,
                payload,
                mode: "diff",
                screenshots,
            };
            Ok((prepared, shown))
        }
    })();
    let (prepared, shown) = match prepared {
        Ok(prepared) => prepared,
        Err(error) => {
            crate::diag::write(&format!("{PRODUCER}: {}\n", error.message()));
            return crate::EXIT_ERROR;
        }
    };
    let outcome = (|| {
        let block = rex_block.as_ref().map(crate::inbox::parse_rex_block).transpose()?;
        if crate::inbox::enabled() {
            crate::inbox::submit_review(&prepared, browser, lifetime, idle, block)
        } else if block.is_some() {
            Err(Error::Usage("--rex-block requires the inbox".into()))
        } else {
            let session = Session::new(&prepared, os::token_urlsafe(24), duration(CLOSE_GRACE_SECONDS));
            serve_and_wait(Arc::new(session), lifetime, idle, browser)
        }
    })();
    match outcome {
        Ok(result) => {
            let mut stdout = std::io::stdout().lock();
            // Another caller of this command gets the result as it always was.
            let result = if crate::reviewer::client_pid().is_some() { result.to_value_with(&shown) } else { result.to_value() };
            let _ = writeln!(stdout, "{}", json::dumps(&result, json::COMPACT));
            let _ = stdout.flush();
            crate::EXIT_OK
        }
        Err(error) => {
            crate::diag::write(&format!("{PRODUCER}: {}\n", error.message()));
            crate::EXIT_ERROR
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reader_never_sees_a_url_file_without_its_url() {
        use std::os::unix::fs::PermissionsExt;
        let folder = std::env::temp_dir().join(format!("senpai-url-{}", os::token_urlsafe(9)));
        std::fs::create_dir(&folder).unwrap();
        let (path, before) = (folder.join("browser-url.txt"), folder.join("before"));
        std::fs::write(&path, "old").unwrap();
        std::fs::hard_link(&path, &before).unwrap();
        publish_url(Some(&os::path_bytes(&path)), "http://127.0.0.1/shop/");
        let read = |path: &std::path::Path| std::fs::read_to_string(path).unwrap();
        assert_eq!((read(&path), read(&before)), ("http://127.0.0.1/shop/\n".into(), "old".into()), "it was replaced in one step");
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2, "nothing else stays");
        std::fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(&before, &path).unwrap();
        publish_url(Some(&os::path_bytes(&path)), "http://127.0.0.1/cups/");
        assert_eq!(read(&before), "http://127.0.0.1/cups/\n", "a link or a device of a caller stays what it is");
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_planted_file_or_link_never_gets_the_url() {
        use std::os::unix::fs::PermissionsExt;
        let folder = std::env::temp_dir().join(format!("senpai-url-{}", os::token_urlsafe(9)));
        std::fs::create_dir(&folder).unwrap();
        let (path, planted, spied) = (folder.join("browser-url.txt"), folder.join("browser-url.txt.part"), folder.join("spied"));
        let mode = |path: &std::path::Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        let plants: [&dyn Fn(); 2] = [&|| std::fs::write(&planted, "").unwrap(), &|| std::os::unix::fs::symlink(&spied, &planted).unwrap()];
        for plant in plants {
            std::fs::write(&spied, "").unwrap();
            plant();
            std::fs::set_permissions(&planted, std::fs::Permissions::from_mode(0o666)).unwrap();
            publish_url(Some(&os::path_bytes(&path)), "http://127.0.0.1/shop/");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "http://127.0.0.1/shop/\n");
            assert!(mode(&path) == 0o600 && std::fs::symlink_metadata(&path).unwrap().is_file());
            assert_eq!(std::fs::read_to_string(&planted).unwrap() + &std::fs::read_to_string(&spied).unwrap(), "");
            std::fs::remove_file(&planted).unwrap();
        }
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_folder_that_takes_no_new_names_still_gets_the_url() {
        use std::os::unix::fs::PermissionsExt;
        let folder = std::env::temp_dir().join(format!("senpai-url-{}", os::token_urlsafe(9)));
        std::fs::create_dir(&folder).unwrap();
        let path = folder.join("browser-url.txt");
        std::fs::write(&path, "a much longer address than the new one").unwrap();
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o500)).unwrap();
        publish_url(Some(&os::path_bytes(&path)), "http://127.0.0.1/shop/");
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "http://127.0.0.1/shop/\n");
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_session_that_gave_its_decision_away_takes_no_other() {
        let payload = Value::Object(Object::new().with("repositories", Value::Array(vec![])));
        let prepared = Prepared { title: "t".into(), places: vec![], review_id: "r1".into(), document: None, payload, mode: "diff", screenshots: None };
        let session = Session::new(&prepared, "token".into(), None);
        let approve = json::loads_str(r#"{"decision":"approve","annotations":[]}"#).unwrap();
        let is_taken = || {
            let mut is_open = false;
            session.decide(None, parse_decision(&approve, &session.review_id, None, &session.index).unwrap(), |checked| is_open = checked.is_ok());
            is_open
        };
        assert!(is_taken());
        assert_eq!(session.wait().decision, "approve");
        assert!(!is_taken());
    }

    #[test]
    fn patches_number_both_sides() {
        let patch = b"diff --git a/a.py b/a.py\nindex 1..2 100644\n--- a/a.py\n+++ b/a.py\n@@ -1,4 +1,4 @@ def handler():\n keep\n-gone\n+fresh\n \n\\ No newline at end of file\n";
        let (lines, added, removed, binary) = parse_patch(patch);
        assert_eq!((added, removed, binary), (1, 1, false));
        let shape: Vec<(&str, Option<u64>, Option<u64>)> = lines.iter().map(|l| (l.kind, l.old_line, l.new_line)).collect();
        assert_eq!(
            &shape[4..],
            &[
                ("meta", None, None),
                ("context", Some(1), Some(1)),
                ("remove", Some(2), None),
                ("add", None, Some(2)),
                ("context", Some(3), Some(3)),
                ("meta", None, None)
            ]
        );
        let (_, _, _, binary) = parse_patch(b"diff --git a/x b/x\nBinary files a/x and b/x differ\n");
        assert!(binary);
    }

    #[test]
    fn languages_follow_extensions_and_names() {
        assert_eq!(language_for(&PyStr::from("src/Main.RS")), Some("rust"));
        assert_eq!(language_for(&PyStr::from("Makefile")), Some("makefile"));
        assert_eq!(language_for(&PyStr::from("api/ping.proto")), Some("protobuf"));
        assert_eq!(language_for(&PyStr::from(".bashrc")), None);
        assert_eq!(language_for(&PyStr::from("notes.txt")), None);
    }

    #[test]
    fn page_carries_boot_json_and_diff_logic() {
        let page = render_page(&boot("tok", "document", 3, true), "once", None, "");
        assert!(page.contains(r#""url":"/tok/","page":3,"maxLines":1500,"mode":"document","reviewUrl":"api/doc""#));
        assert!(!["__HTML_DIFF_VIEW__", "__HTML_GUIDE_VIEW__", "__HTML_QUESTIONS_VIEW__", "__SENPAI_NONCE__"].iter().any(|name| page.contains(name)));
    }
}

#[cfg(test)]
mod target_tests {
    use super::{build_guide, parse_patch, query_value, split_target};
    use crate::json::{self, Value};

    #[test]
    fn guides_validate_like_the_recorded_python_client() {
        let cases = json::loads_str(include_str!("../tests/golden/guides.json")).expect("golden JSON");
        let cases = cases.as_array().expect("a list of cases");
        assert!(!cases.is_empty());
        for case in cases {
            let args = case.get("args").and_then(Value::as_array).expect("args");
            let function = case.get("function").and_then(Value::as_pystr).expect("function").display();
            let produced = match function.as_str() {
                "normalize_guide" => crate::request::normalize_guide(&args[0]),
                "build_guide" => {
                    let repositories: Vec<json::Object> = args[1]
                        .as_array()
                        .expect("repositories")
                        .iter()
                        .map(|r| r.as_object().expect("repository").clone())
                        .collect();
                    let guide = (!matches!(args[0], Value::Null)).then_some(&args[0]);
                    build_guide(guide, &repositories)
                }
                other => panic!("unknown function {other}"),
            };
            let label = json::dumps(&Value::Array(args.clone()), json::SORTED);
            match (case.get("output"), case.get("error"), produced) {
                (Some(expected), None, Ok(value)) => {
                    assert_eq!(json::dumps(expected, json::SORTED), json::dumps(&value, json::SORTED), "{function} {label}")
                }
                (None, Some(expected), Err(error)) => {
                    assert_eq!(expected.as_pystr().expect("message").display(), error.message(), "{function} {label}")
                }
                (_, _, produced) => panic!("{function} {label}: expected {case:?}, produced {produced:?}"),
            }
        }
    }

    #[test]
    fn patches_parse_like_the_recorded_python_reviewer() {
        let cases = json::loads_str(include_str!("../tests/golden/patches.json")).expect("golden JSON");
        let cases = cases.as_array().expect("a list of cases");
        assert!(!cases.is_empty());
        for case in cases {
            let hex = case.get("input_hex").and_then(Value::as_pystr).expect("input").display();
            let patch: Vec<u8> = (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("hex"))
                .collect();
            let (lines, added, removed, binary) = parse_patch(&patch);
            let produced = Value::Object(
                json::Object::new()
                    .with("lines", Value::Array(lines.iter().map(|line| line.payload()).collect()))
                    .with("added", Value::Int(added as i128))
                    .with("removed", Value::Int(removed as i128))
                    .with("binary", binary),
            );
            let expected = Value::Object(
                json::Object::new()
                    .with("lines", case.get("lines").expect("lines").clone())
                    .with("added", case.get("added").expect("added").clone())
                    .with("removed", case.get("removed").expect("removed").clone())
                    .with("binary", case.get("binary").expect("binary").clone()),
            );
            assert_eq!(json::dumps(&expected, json::SORTED), json::dumps(&produced, json::SORTED), "{hex}");
        }
    }

    #[test]
    fn targets_split_like_urlsplit() {
        let split = |t: &str| split_target(t);
        assert_eq!(split("/tok/api/closing?page=2#x"), ("/tok/api/closing".into(), "page=2".into()));
        assert_eq!(split("http://127.0.0.1:9/tok/"), ("/tok/".into(), "".into()));
        assert_eq!(split("//host/tok/?a=1"), ("/tok/".into(), "a=1".into()));
        assert_eq!(split("/tok/a:b"), ("/tok/a:b".into(), "".into()));
    }

    #[test]
    fn query_values_decode_like_parse_qs() {
        assert_eq!(query_value("page=%32", "page").as_deref(), Some("2"));
        assert_eq!(query_value("page=&page=3", "page").as_deref(), Some("3"));
        assert_eq!(query_value("pa%67e=4", "page").as_deref(), Some("4"));
        assert_eq!(query_value("page=1+2", "page").as_deref(), Some("1 2"));
        assert_eq!(query_value("page", "page"), None);
        assert_eq!(query_value("page=%zz", "page").as_deref(), Some("%zz"));
    }
}
