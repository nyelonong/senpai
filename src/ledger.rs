//! The approval ledger: one JSON object per line in the repository's git
//! directory, shared with approvals the Python client recorded.

use std::fs;
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::error::{os_error, Error, Result};
use crate::git::{self, Git};
use crate::json::{self, Object, Value};
use crate::os;
use crate::pystr::{py_splitlines, py_strip, PyStr};
use crate::request::{value_repr, Repository};
use crate::rule::{decide, Question, Refusal, Word};
use crate::snapshot::{hex, sha256_hex};

pub const LEDGER_NAME: &str = "task-review-approval.jsonl";
/// The producer every ledger entry names. It stays the Python client's name so
/// approvals recorded by either implementation verify under the other.
pub const PRODUCER: &str = "task_review.py";
pub const APPROVING_DECISION: &str = "approve";
pub const DECISIONS: [&str; 4] = ["approve", "request-changes", "return-to-planning", "cancelled"];

pub fn decision_state(decision: &str) -> &'static str {
    match decision {
        "approve" => "approved",
        "cancelled" => "cancelled",
        _ => "rejected",
    }
}

fn decode_trimmed(output: &[u8]) -> String {
    py_strip(&String::from_utf8_lossy(output)).to_string()
}

pub fn resolve_common_git_dir(git: &dyn Git, root: &[u8]) -> Result<Vec<u8>> {
    let output = git::run(git, root, &["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
    let directory = decode_trimmed(&output);
    if directory.is_empty() {
        return Err(Error::Git(format!(
            "unable to resolve the git directory for {}",
            PyStr::decode_surrogateescape(root).display()
        )));
    }
    Ok(directory.into_bytes())
}

fn join(directory: &[u8], name: &str) -> Vec<u8> {
    let mut out = directory.to_vec();
    if !out.is_empty() && !out.ends_with(b"/") {
        out.push(b'/');
    }
    out.extend_from_slice(name.as_bytes());
    out
}

pub fn ledger_path(git: &dyn Git, root: &[u8]) -> Result<Vec<u8>> {
    Ok(join(&resolve_common_git_dir(git, root)?, LEDGER_NAME))
}

pub fn is_git_worktree(git: &dyn Git, directory: &[u8]) -> bool {
    match git::run(git, directory, &["rev-parse", "--is-inside-work-tree"]) {
        Ok(output) => decode_trimmed(&output) == "true",
        Err(_) => false,
    }
}

/// Confirms the root is a Git worktree, in the launcher's own wording.
pub fn check_worktree(git: &dyn Git, root: &PyStr) -> Result<()> {
    let bytes = crate::request::encode_path(root)?;
    let fail = || Error::Result(format!("repository is not open or is not a Git worktree: {}", root.display()));
    let output = git::run(git, &bytes, &["rev-parse", "--is-inside-work-tree"]).map_err(|_| fail())?;
    if decode_trimmed(&output) != "true" {
        return Err(fail());
    }
    Ok(())
}

/// A document's ledger lives in the git directory of the repository that
/// contains it, or beside the document when it is in no repository.
pub fn document_ledger_path(git: &dyn Git, path: &[u8]) -> Result<Vec<u8>> {
    let mut directory = os::dirname(&os::abspath(path));
    if directory.is_empty() {
        directory = b".".to_vec();
    }
    if !is_git_worktree(git, &directory) {
        return Ok(join(&directory, LEDGER_NAME));
    }
    ledger_path(git, &directory)
}

/// Binds an approval to the exact bytes of the document and the criterion.
pub fn document_fingerprint(path: &[u8], criterion: &PyStr) -> Result<String> {
    let body = fs::read(os::os_path(path))
        .map_err(|e| Error::Document(format!("the document could not be read: {}", os_error(&e, Some(path)))))?;
    text_fingerprint(path, &body, criterion)
}

pub fn text_fingerprint(path: &[u8], body: &[u8], criterion: &PyStr) -> Result<String> {
    let absolute = PyStr::decode_surrogateescape(&os::abspath(path));
    let strict = |value: &PyStr| {
        value
            .encode_strict()
            .map(<[u8]>::to_vec)
            .ok_or_else(|| Error::Other(format!("'utf-8' codec can't encode {}", value.display())))
    };
    let mut digest = Sha256::new();
    digest.update(b"document\0");
    digest.update(strict(&absolute)?);
    digest.update(b"\0");
    digest.update(sha256_hex(body).as_bytes());
    digest.update(b"\0");
    digest.update(strict(criterion)?);
    Ok(hex(&digest.finalize()))
}

pub struct Entry {
    pub state: String,
    pub decision: Value,
    pub fingerprint: Value,
    pub criterion: Value,
    pub repositories: Vec<Repository>,
    pub annotations: Value,
    pub error: Option<String>,
    pub document: Option<PyStr>,
    pub used: Option<Used>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Used {
    pub run: String,
    pub root: PyStr,
    pub commit: String,
}

impl Used {
    fn of(entry: &Object) -> Option<Used> {
        let commit = entry.get("commit")?;
        let text = |value: Option<&Value>| value.and_then(Value::as_pystr).cloned();
        Some(Used { run: text(entry.get("run"))?.display(), root: text(commit.get("root"))?, commit: text(commit.get("id"))?.display() })
    }
}

impl Entry {
    pub fn new(state: &str, decision: Value, fingerprint: Value, criterion: Value, repositories: &[Repository]) -> Self {
        Entry {
            state: state.into(),
            decision,
            fingerprint,
            criterion,
            repositories: repositories.to_vec(),
            annotations: Value::Array(Vec::new()),
            error: None,
            document: None,
            used: None,
        }
    }

    pub fn to_value(&self) -> Value {
        let mut object = Object::new()
            .with("ts", os::utc_timestamp())
            .with("producer", PRODUCER)
            .with("state", self.state.as_str())
            .with("decision", self.decision.clone())
            .with("fingerprint", self.fingerprint.clone())
            .with("criterion", self.criterion.clone())
            .with("repositories", Value::Array(self.repositories.iter().map(Repository::payload).collect()))
            .with("annotations", self.annotations.clone());
        if let Some(document) = &self.document {
            object.insert("document", Value::from(document));
        }
        if let Some(used) = &self.used {
            object.insert("run", Value::from(used.run.as_str()));
            object.insert("commit", Value::Object(Object::new().with("root", &used.root).with("id", used.commit.as_str())));
        }
        if let Some(error) = &self.error {
            object.insert("error", Value::from(error.as_str()));
        }
        Value::Object(object)
    }
}

pub(crate) const CANNOT_APPEND: &str = "unable to append to the approval ledger";

const LOCK_WAIT: Duration = Duration::from_secs(10);

/// Ledgers that no other senpai writes to until this is dropped. One `flock` of
/// a process keeps out another one of the same process, so never open two.
pub struct Locked(Vec<(Vec<u8>, fs::File)>);

impl Locked {
    pub fn open(paths: &[Vec<u8>]) -> Result<Self> {
        // The same order in each process, so two of them never wait for each other.
        let mut paths = paths.to_vec();
        paths.sort();
        paths.dedup();
        let lock = |path: Vec<u8>| {
            let file = fs::OpenOptions::new().read(true).append(true).create(true).mode(0o600).open(os::os_path(&path));
            let file = file.map_err(|e| cannot_append(&path, &os_error(&e, Some(&path))))?;
            match os::hold(&file, LOCK_WAIT) {
                Ok(true) => Ok((path, file)),
                Ok(false) => Err(cannot_append(&path, "another senpai command has held it for 10 seconds")),
                Err(e) => Err(cannot_append(&path, &os_error(&e, Some(&path)))),
            }
        };
        paths.into_iter().map(lock).collect::<Result<_>>().map(Locked)
    }

    pub fn append(&mut self, entry: &Entry) -> Result<()> {
        let line = json::dumps(&entry.to_value(), json::SORTED) + "\n";
        for (path, file) in &mut self.0 {
            append_line(file, &line).map_err(|e| cannot_append(path, &os_error(&e, Some(path))))?;
        }
        Ok(())
    }
}

fn cannot_append(path: &[u8], detail: &str) -> Error {
    Error::Other(format!("{CANNOT_APPEND} {}: {detail}", PyStr::decode_surrogateescape(path).display()))
}

fn append_line(file: &mut fs::File, line: &str) -> std::io::Result<()> {
    let length = file.seek(SeekFrom::End(0))?;
    let mut last = *b"\n";
    if length > 0 {
        file.seek(SeekFrom::End(-1))?;
        file.read_exact(&mut last)?;
    }
    // Something that was killed can leave half a line, which must not take this one with it.
    let start = if &last == b"\n" { "" } else { "\n" };
    let written = file.write_all(format!("{start}{line}").as_bytes()).and_then(|()| file.sync_data());
    if written.is_err() {
        let _ = file.set_len(length);
    }
    written?;
    file.set_permissions(fs::Permissions::from_mode(0o600))
}

pub fn append_ledger(paths: &[Vec<u8>], entry: &Entry) -> Result<()> {
    Locked::open(paths)?.append(entry)
}

/// Every well-formed ledger line; a malformed line is skipped.
pub fn read_entries(path: &[u8]) -> Result<Vec<Object>> {
    let raw = match fs::read(os::os_path(path)) {
        Ok(raw) => raw,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => {
            return Err(Error::Other(format!(
                "unable to read the approval ledger {}: {}",
                PyStr::decode_surrogateescape(path).display(),
                os_error(&e, Some(path))
            )))
        }
    };
    let text = String::from_utf8_lossy(&raw);
    let mut entries = Vec::new();
    for line in py_splitlines(&text) {
        let stripped = py_strip(line);
        if stripped.is_empty() {
            continue;
        }
        if let Ok(Value::Object(object)) = json::loads_str(stripped) {
            entries.push(object);
        }
    }
    Ok(entries)
}

pub fn newest_entry(path: &[u8]) -> Result<Option<Object>> {
    Ok(read_entries(path)?.pop())
}

fn names(entry: &Object, root: &PyStr) -> bool {
    entry.get("repositories").and_then(Value::as_array).into_iter().flatten().any(|repository| {
        repository.get("root").and_then(Value::as_pystr).is_some_and(|named| named == root)
    })
}

/// Worktrees of one repository share a ledger, so the newest line can be about
/// another one.
pub fn newest_for(path: &[u8], root: &PyStr) -> Result<Option<Object>> {
    let mut entries = read_entries(path)?;
    Ok(newest_place(&entries, root).map(|place| entries.swap_remove(place)))
}

fn newest_place(entries: &[Object], root: &PyStr) -> Option<usize> {
    entries.iter().rposition(|entry| names(entry, root))
}

pub fn commit_of_run(path: &[u8], root: &PyStr, run: &str) -> Result<Option<String>> {
    let used = read_entries(path)?.iter().rev().filter_map(Used::of).find(|used| used.run == run && used.root == *root);
    Ok(used.map(|used| used.commit))
}

pub fn used_by(entry: Option<&Object>) -> Option<Used> {
    entry.filter(|entry| entry.get("state").is_some_and(|state| state.is_str("consumed"))).and_then(Used::of)
}

/// The producer check comes first: another tool's bookkeeping never
/// validates this decision.
pub fn word_of(entry: Option<&Object>, run: Option<&str>) -> Word {
    let Some(entry) = entry else { return Word::Missing };
    let is = |key: &str, text: &str| entry.get(key).is_some_and(|value| value.is_str(text));
    if !is("producer", PRODUCER) {
        Word::OtherProducer
    } else if run.is_some() && used_by(Some(entry)).map(|used| used.run).as_deref() == run {
        Word::UsedByThisCommand
    } else if !is("state", "approved") {
        Word::Ended
    } else if !is("decision", APPROVING_DECISION) {
        Word::OtherDecision
    } else {
        Word::Approved
    }
}

pub fn approved_fingerprint(entry: Option<&Object>) -> String {
    entry.and_then(|entry| entry.get("fingerprint")).and_then(Value::as_pystr).map(PyStr::display).unwrap_or_default()
}

pub fn explain(refusal: Refusal, entry: Option<&Object>) -> String {
    let field = |key: &str| value_repr(entry.and_then(|entry| entry.get(key)));
    match refusal {
        Refusal::Word(Word::Missing) => "no task review approval is recorded".into(),
        Refusal::Word(Word::OtherProducer) => format!("the newest ledger entry was not written by {PRODUCER}"),
        Refusal::Word(Word::OtherDecision) => format!("the newest ledger entry decided {}", field("decision")),
        Refusal::Word(_) => format!("the newest ledger entry is {}", field("state")),
        Refusal::ShownOther => "the page showed other content than the approval names".into(),
        Refusal::ChangedSince => "the working tree changed since the approval was recorded".into(),
        Refusal::OtherTree => "the commit would hold other content than the person approved, because a Git hook or another program changed the staged files".into(),
        Refusal::OtherParents => "the branch moved, or a merge started or ended, since the approval".into(),
    }
}

pub fn approval_state(entry: Option<&Object>, fingerprint: &str) -> (bool, String) {
    let approved = approved_fingerprint(entry);
    let question = Question { word: word_of(entry, None), shown: None, approved: &approved, now: &fingerprint.to_string(), commit: None };
    match decide(&question) {
        Ok(()) => (true, "the approval matches the current state".into()),
        Err(refusal) => (false, explain(refusal, entry)),
    }
}

/// A field carried over from the previous entry, unless it is missing or empty.
pub fn carried(entry: Option<&Object>, key: &str, default: Value) -> Value {
    match entry.and_then(|e| e.get(key)) {
        None | Some(Value::Null) => default,
        Some(Value::Str(s)) if s.is_empty() => default,
        Some(value) => value.clone(),
    }
}

pub fn ledger_paths(git: &dyn Git, repositories: &[Repository]) -> Result<Vec<Vec<u8>>> {
    let mut paths = Vec::new();
    for repository in repositories {
        check_worktree(git, &repository.root)?;
        paths.push(ledger_path(git, &repository.root_bytes()?)?);
    }
    Ok(paths)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(text: &str) -> Object {
        json::loads_str(text).unwrap().as_object().unwrap().clone()
    }

    #[test]
    fn approval_requires_producer_state_decision_and_fingerprint() {
        let good = entry(r#"{"producer":"task_review.py","state":"approved","decision":"approve","fingerprint":"f"}"#);
        assert!(approval_state(Some(&good), "f").0);
        assert_eq!(approval_state(Some(&good), "g").1, "the working tree changed since the approval was recorded");
        let other = entry(r#"{"producer":"x","state":"approved"}"#);
        assert_eq!(approval_state(Some(&other), "f").1, "the newest ledger entry was not written by task_review.py");
        let missing = entry(r#"{"producer":"task_review.py"}"#);
        assert_eq!(approval_state(Some(&missing), "f").1, "the newest ledger entry is None");
        assert_eq!(approval_state(None, "f").1, "no task review approval is recorded");
    }

    #[test]
    fn carried_skips_missing_and_empty_values() {
        let previous = entry(r#"{"decision":"","fingerprint":"abc","criterion":null,"n":0}"#);
        assert_eq!(carried(Some(&previous), "decision", Value::str("d")), Value::str("d"));
        assert_eq!(carried(Some(&previous), "fingerprint", Value::str("d")), Value::str("abc"));
        assert_eq!(carried(Some(&previous), "criterion", Value::str("d")), Value::str("d"));
        assert_eq!(carried(Some(&previous), "n", Value::str("d")), Value::Int(0));
    }

    #[test]
    fn half_a_line_never_takes_the_next_entry_with_it() {
        let dir = std::env::temp_dir().join(format!("senpai-ledger-{}", os::uuid4_hex()));
        fs::create_dir_all(&dir).unwrap();
        let path = os::path_bytes(&dir.join(LEDGER_NAME));
        fs::write(os::os_path(&path), b"{\"producer\": \"task_rev").unwrap();
        for state in ["superseded", "error"] {
            append_ledger(&[path.clone(), path.clone()], &Entry::new(state, Value::Null, Value::Null, Value::Null, &[])).unwrap();
        }
        let states: Vec<_> = read_entries(&path).unwrap().iter().map(|e| e.get("state").cloned()).collect();
        assert_eq!(states, [Some(Value::str("superseded")), Some(Value::str("error"))]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn reading_skips_malformed_lines() {
        let dir = std::env::temp_dir().join(format!("senpai-ledger-{}", os::uuid4_hex()));
        fs::create_dir_all(&dir).unwrap();
        let path = os::path_bytes(&dir.join(LEDGER_NAME));
        fs::write(os::os_path(&path), b"{\"a\": 1}\r\nnot json\n[1]\n  {\"b\": 2}  \n\xff\n").unwrap();
        let entries = read_entries(&path).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[1].get("b"), Some(&Value::Int(2)));
        fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(kani)]
mod proofs {
    use std::mem::ManuallyDrop;

    use super::*;

    const LONGEST: usize = 15;
    const MOST_ENTRIES: usize = 3;

    #[derive(kani::Arbitrary)]
    struct Field {
        is_there: bool,
        is_text: bool,
        bytes: [u8; LONGEST],
        length: usize,
    }

    impl Field {
        fn pair(&self, key: &str) -> (PyStr, Value) {
            kani::assume(self.length <= LONGEST);
            let text = PyStr::from_wtf8_unchecked(self.bytes[..self.length].to_vec());
            let value = if self.is_text { Value::Str(text) } else { Value::Null };
            (PyStr::from(if self.is_there { key } else { "other" }), value)
        }

        fn holds(&self, text: &str) -> bool {
            self.is_there && self.is_text && &self.bytes[..self.length] == text.as_bytes()
        }
    }

    #[kani::proof]
    #[kani::unwind(5)]
    fn only_the_exact_words_are_an_approval() {
        let (producer, state, decision): (Field, Field, Field) = kani::any();
        let pairs = vec![producer.pair("producer"), state.pair("state"), decision.pair("decision")];
        let entry = ManuallyDrop::new(Object::from_distinct_pairs(pairs));
        let word = word_of(Some(&entry), None);
        let is_approval = producer.holds("task_review.py") && state.holds("approved") && decision.holds("approve");
        assert!((word == Word::Approved) == is_approval);
        assert!(word != Word::UsedByThisCommand);
        kani::cover!(is_approval, "an approval");
        kani::cover!(word == Word::Ended, "an entry that ended");
    }

    /// `PyStr::display` for ASCII text. Its branch for other text formats, which Kani cannot finish.
    fn display_ascii(text: &PyStr) -> String {
        assert!(text.as_wtf8().iter().all(u8::is_ascii));
        unsafe { String::from_utf8_unchecked(text.as_wtf8().to_vec()) }
    }

    #[kani::proof]
    #[kani::unwind(6)]
    #[kani::solver(minisat)]
    #[kani::stub(PyStr::display, display_ascii)]
    fn only_the_run_that_used_it_goes_on() {
        let producer: [u8; 14] = kani::any();
        let state: [u8; 8] = kani::any();
        let (run, used_by): (u8, u8) = kani::any();
        kani::assume(run.is_ascii() && used_by.is_ascii());
        let text = |bytes: &[u8]| PyStr::from_wtf8_unchecked(bytes.to_vec());
        let commit = Object::from_distinct_pairs(vec![(PyStr::from("root"), Value::str("a")), (PyStr::from("id"), Value::str("c"))]);
        let entry = ManuallyDrop::new(Object::from_distinct_pairs(vec![
            (PyStr::from("producer"), Value::Str(text(&producer))),
            (PyStr::from("state"), Value::Str(text(&state))),
            (PyStr::from("decision"), Value::str("approve")),
            (PyStr::from("run"), Value::Str(text(&[used_by]))),
            (PyStr::from("commit"), Value::Object(commit)),
        ]));
        let word = word_of(Some(&entry), Some(&display_ascii(&text(&[run]))));
        let (is_ours, is_consumed) = (producer == *b"task_review.py", state == *b"consumed");
        assert!((word == Word::UsedByThisCommand) == (is_ours && is_consumed && run == used_by));
        assert!((word == Word::Approved) == (is_ours && state == *b"approved"));
        kani::cover!(word == Word::UsedByThisCommand, "this run used the approval");
        kani::cover!(is_ours && is_consumed && word == Word::Ended, "another run used the approval");
    }

    #[kani::proof]
    #[kani::unwind(4)]
    #[kani::solver(minisat)]
    fn the_newest_entry_that_names_the_repository_is_taken() {
        let roots: [u8; MOST_ENTRIES] = kani::any();
        let entry = |place: usize| {
            let root = PyStr::from_wtf8_unchecked(vec![roots[place]]);
            let repository = Value::Object(Object::from_distinct_pairs(vec![(PyStr::from("root"), Value::Str(root))]));
            Object::from_distinct_pairs(vec![(PyStr::from("repositories"), Value::Array(vec![repository]))])
        };
        let entries = ManuallyDrop::new([entry(0), entry(1), entry(2)]);
        let found = newest_place(&entries[..], &PyStr::from("a"));
        let is_named = |place: usize| roots[place] == b'a';
        for place in 0..MOST_ENTRIES {
            assert!(!is_named(place) || found.is_some_and(|found| found >= place));
        }
        assert!(found.is_none_or(is_named));
        kani::cover!(found == Some(0), "newer entries are about another repository");
        kani::cover!(found.is_none(), "no entry is about this repository");
    }
}
