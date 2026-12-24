//! What an agent says it checked before the review, such as comments or bugs.
//! The page shows it beside the files that changed after that. It is only
//! information: no approval depends on it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::config::Config;
use crate::error::{os_error, Error, Result};
use crate::git::{self, Git};
use crate::json::{self, Object, Value};
use crate::os;
use crate::pystr::PyStr;
use crate::request::Repository;
use crate::snapshot::{self, Range, ReviewedFile};

const RECORD: &str = "senpai-checked.json";
const LOCK: &str = "senpai-checked.lock";
const LOCK_WAIT: Duration = Duration::from_secs(10);
const MAX_RESULT: usize = 200;
const KEEP_SECONDS: u64 = 30 * 24 * 60 * 60;

struct Change {
    baseline: String,
    reviewed: Option<String>,
}

struct Said {
    change: Change,
    result: String,
    at: String,
}

type Record = BTreeMap<String, BTreeMap<PyStr, Said>>;

fn changes(git: &dyn Git, repository: &Repository, range: &Range) -> Result<BTreeMap<PyStr, Change>> {
    let root = repository.root_bytes()?;
    let files = snapshot::range_files(git, repository, range)?;
    if files.is_empty() {
        return Ok(BTreeMap::new());
    }
    let tree = git::run(git, &root, &["ls-tree", "-r", "-z", "--full-tree", &range.baseline])?;
    let mut before: BTreeMap<PyStr, String> = BTreeMap::new();
    for line in tree.split(|byte| *byte == 0) {
        let Some(tab) = line.iter().position(|byte| *byte == b'\t') else { continue };
        before.insert(PyStr::decode_surrogateescape(&line[tab + 1..]), String::from_utf8_lossy(&line[..tab]).into_owned());
    }
    let change = |file: ReviewedFile| {
        let baseline = before.get(&file.path).cloned().unwrap_or_default();
        (file.path, Change { baseline, reviewed: file.content_hash.map(|hash| format!("{} {hash}", file.mode.display())) })
    };
    Ok(files.into_iter().map(change).collect())
}

fn folder(git: &dyn Git, repository: &Repository) -> Result<PathBuf> {
    let output = git::run(git, &repository.root_bytes()?, &["rev-parse", "--absolute-git-dir"])?;
    Ok(os::os_path(output.strip_suffix(b"\n").unwrap_or(&output)).to_path_buf())
}

fn read_or_empty(folder: &Path) -> Record {
    let text = std::fs::read(folder.join(RECORD)).unwrap_or_default();
    let value = json::loads_str(&String::from_utf8_lossy(&text)).unwrap_or(Value::Null);
    let now = os::parse_utc(&os::utc_timestamp()).unwrap_or_default();
    let is_recent = |said: &Said| os::parse_utc(&said.at).is_some_and(|at| at.saturating_add(KEEP_SECONDS) > now);
    let text_of = |said: &Value, key: &str| said.get(key).and_then(Value::as_pystr).map(PyStr::display);
    let said = |value: &Value| {
        let change = Change { baseline: text_of(value, "baseline")?, reviewed: text_of(value, "reviewed") };
        Some(Said { change, result: text_of(value, "result")?, at: text_of(value, "at")? })
    };
    let checks = value.as_object().into_iter().flat_map(Object::iter);
    checks
        .map(|(name, files)| {
            let files = files.as_object().into_iter().flat_map(Object::iter);
            (name.display(), files.filter_map(|(path, value)| Some((path.clone(), said(value).filter(is_recent)?))).collect())
        })
        .filter(|(_, files): &(String, BTreeMap<PyStr, Said>)| !files.is_empty())
        .collect()
}

fn write(folder: &Path, record: &Record) -> Result<()> {
    let mut checks = Object::new();
    for (name, files) in record {
        let mut said = Object::new();
        for (path, Said { change, result, at }) in files {
            let value = Object::new().with("baseline", change.baseline.as_str()).with("reviewed", change.reviewed.clone().map_or(Value::Null, Value::from));
            said.insert(path.clone(), Value::Object(value.with("result", result.as_str()).with("at", at.as_str())));
        }
        checks.insert(name.as_str(), Value::Object(said));
    }
    os::write_atomic(&folder.join(RECORD), json::dumps(&Value::Object(checks), json::COMPACT).as_bytes()).map_err(Error::Other)
}

pub fn command_checked(git: &dyn Git, name: &str, result: &str, repositories: &[Repository]) -> Result<i32> {
    let result = result.split_whitespace().collect::<Vec<_>>().join(" ");
    if result.is_empty() || result.chars().count() > MAX_RESULT {
        return Err(Error::Usage(format!("--result needs a text of 1 to {MAX_RESULT} characters")));
    }
    let config = Config::load()?;
    let mut found = Vec::new();
    for repository in repositories {
        let names = config.agent_checks_for(os::os_path(&repository.root_bytes()?))?;
        if names.is_empty() {
            return Err(Error::Usage("no review would show this check: list it in agent_checks of the global config, or in senpai.agent_checks of a .workbench.yaml".into()));
        }
        if !names.iter().any(|known| known == name) {
            return Err(Error::Usage(format!("--check must be one of agent_checks in the config: {}", names.join(", "))));
        }
        let range = snapshot::resolve_range(git, &repository.root_bytes()?, repository)?;
        found.push((folder(git, repository)?, changes(git, repository, &range)?));
    }
    let files: usize = found.iter().map(|(_, changes)| changes.len()).sum();
    if files == 0 {
        return Err(Error::Result("nothing changed in this scope, so there is nothing to record".into()));
    }
    let at = os::utc_timestamp();
    for (folder, changes) in found {
        let path = folder.join(LOCK);
        let _lock = os::lock(&path, LOCK_WAIT)
            .map_err(|e| Error::Other(format!("unable to lock {}: {}", path.display(), os_error(&e, None))))?
            .ok_or_else(|| Error::Other(format!("another program holds {} for too long; run this again", path.display())))?;
        let mut record = read_or_empty(&folder);
        let said = changes.into_iter().map(|(path, change)| (path, Said { change, result: result.clone(), at: at.clone() }));
        record.entry(name.to_string()).or_default().extend(said);
        write(&folder, &record)?;
    }
    crate::commands::emit(&Value::Object(Object::new().with("check", name).with("files", files)))?;
    Ok(crate::EXIT_OK)
}

/// The rows of the page, or `None` when no config lists a check.
pub fn rows(git: &dyn Git, reviewed: &[(&Repository, Range)]) -> Result<Option<Value>> {
    let config = Config::load()?;
    let mut names: Vec<String> = Vec::new();
    let mut found = Vec::new();
    for (repository, range) in reviewed {
        let expected = config.agent_checks_for(os::os_path(&repository.root_bytes()?))?;
        if expected.is_empty() {
            continue;
        }
        names.extend(expected.iter().filter(|name| !names.contains(name)).cloned().collect::<Vec<_>>());
        found.push((&repository.root, expected, changes(git, repository, range)?, read_or_empty(&folder(git, repository)?)));
    }
    let row = |name: &String| {
        let mut results = BTreeSet::new();
        let mut files = Vec::new();
        for (root, _, changes, record) in found.iter().filter(|(_, expected, ..)| expected.contains(name)) {
            for (path, change) in changes {
                let said = record.get(name).and_then(|files| files.get(path)).filter(|said| said.change.baseline == change.baseline);
                if let Some(said) = said {
                    results.insert((said.at.as_str(), said.result.as_str()));
                }
                if change.reviewed.is_none() || said.is_none_or(|said| said.change.reviewed != change.reviewed) {
                    files.push(Value::Object(Object::new().with("repository", *root).with("path", path)));
                }
            }
        }
        let state = match (results.is_empty(), files.is_empty()) {
            (true, _) => "not-run",
            (false, true) => "checked",
            (false, false) => "changed",
        };
        let files = if state == "changed" { files } else { Vec::new() };
        let mut texts: Vec<Value> = Vec::new();
        for (_, result) in results {
            if !texts.iter().any(|text| text.is_str(result)) {
                texts.push(Value::from(result));
            }
        }
        Value::Object(Object::new().with("name", name.as_str()).with("state", state).with("results", Value::Array(texts)).with("files", Value::Array(files)))
    };
    Ok((!names.is_empty()).then(|| Value::Array(names.iter().map(row).collect())))
}
