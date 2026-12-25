//! The reviewed state: which files changed, and a fingerprint of exactly that.
//! For a review that `senpai commit` can use, it also names the tree and the
//! parents that the commit will have, and the patches come from that tree. So
//! the person sees what Git will store, and not what a file held for a moment.
//!
//! Paths are kept as Python strings so they sort and hash as they did in the
//! Python client.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;

use sha1::Sha1;
use sha2::{Digest, Sha256};

use crate::error::{Error, Result};
use crate::git::{self, Git, GitWith};
use crate::github::PullRequest;
use crate::os;
use crate::pystr::PyStr;
use crate::request::{covers, encode_path, Repository};
use crate::tree::{self, PlannedTree};

pub const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

#[derive(Clone, Debug, PartialEq)]
pub enum EntryKind {
    Untracked,
    Tracked,
    Rename,
    Copy,
    /// A file a range review finds absent from its baseline.
    Added,
    /// `git diff --cached --raw` gives a conflict the modes of a deletion.
    Unmerged,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StatusEntry {
    pub kind: EntryKind,
    pub path: PyStr,
    pub original_path: Option<PyStr>,
    pub mode_head: PyStr,
    pub mode_index: PyStr,
    pub mode_worktree: PyStr,
    /// The new side's blob id, known only for a range that ends at a commit
    /// and for a staged entry.
    pub blob: String,
    pub staged: bool,
    pub unstaged: Unstaged,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Unstaged {
    No,
    Changed,
    /// A file, a link and a repository can take each other's place, also after `git add -N`.
    Retyped,
    Deleted,
    Renamed,
}

impl StatusEntry {
    pub fn is_deleted(&self) -> bool {
        self.mode_worktree == "000000"
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FileSnapshot {
    pub path: PyStr,
    pub old_path: Option<PyStr>,
    pub mode: PyStr,
    pub old_mode: PyStr,
    pub content_hash: String,
    pub patch_hash: String,
    pub is_deleted: bool,
    pub unstaged: Unstaged,
    pub staged: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RepositorySnapshot {
    pub root: PyStr,
    pub baseline: String,
    pub head: Option<String>,
    pub scope_paths: Option<Vec<PyStr>>,
    pub files: Vec<FileSnapshot>,
    pub plan: Option<CommitPlan>,
    pub fingerprint: String,
}

impl RepositorySnapshot {
    /// A merge makes a commit also without a changed file.
    pub fn is_merge(&self) -> bool {
        self.plan.as_ref().is_some_and(|plan| !plan.parents.iter().eq(head_of(&self.baseline).iter()))
    }
}

fn head_of(baseline: &str) -> Option<String> {
    (baseline != EMPTY_TREE).then(|| baseline.to_string())
}

#[derive(Clone, Debug, PartialEq)]
pub struct CommitPlan {
    pub tree: std::result::Result<String, String>,
    pub parents: Vec<String>,
    pub changes_nothing: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub repositories: Vec<RepositorySnapshot>,
    pub fingerprint: String,
}

pub fn sha256_hex(data: &[u8]) -> String {
    hex(&Sha256::digest(data))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn split_fixed_fields(record: &PyStr, separators: usize) -> Option<Vec<PyStr>> {
    let bytes = record.as_wtf8();
    let mut fields = Vec::new();
    let mut start = 0;
    for _ in 0..separators {
        let index = bytes[start..].iter().position(|&b| b == b' ')? + start;
        fields.push(PyStr::from_wtf8_unchecked(bytes[start..index].to_vec()));
        start = index + 1;
    }
    fields.push(PyStr::from_wtf8_unchecked(bytes[start..].to_vec()));
    Some(fields)
}

/// Parses `git status --porcelain=v2 -z` records into ordered entries.
pub fn parse_porcelain_v2(data: &[u8]) -> Result<Vec<StatusEntry>> {
    let records: Vec<&[u8]> = data.split(|&b| b == 0).collect();
    let mut entries = Vec::new();
    let mut index = 0;
    let entry = |kind, path, original_path, fields: &[PyStr], head: usize, idx: usize, wt: usize| StatusEntry {
        kind,
        path,
        original_path,
        mode_head: fields[head].clone(),
        mode_index: fields[idx].clone(),
        mode_worktree: fields[wt].clone(),
        blob: String::new(),
        staged: false,
        unstaged: match fields[1].as_wtf8() {
            [_, b'.'] => Unstaged::No,
            [_, b'T' | b'A'] => Unstaged::Retyped,
            [_, b'D'] => Unstaged::Deleted,
            [_, b'R'] => Unstaged::Renamed,
            _ => Unstaged::Changed,
        },
    };
    while index < records.len() {
        let record = records[index];
        index += 1;
        if record.is_empty() {
            continue;
        }
        let text = PyStr::decode_surrogateescape(record);
        if text.starts_with("? ") {
            entries.push(StatusEntry {
                kind: EntryKind::Untracked,
                path: PyStr::from_wtf8_unchecked(text.as_wtf8()[2..].to_vec()),
                original_path: None,
                mode_head: PyStr::new(),
                mode_index: PyStr::new(),
                mode_worktree: PyStr::new(),
                blob: String::new(),
                staged: false,
                unstaged: Unstaged::Changed,
            });
        } else if text.starts_with("1 ") {
            let fields = split_fixed_fields(&text, 8)
                .filter(|f| f.len() == 9)
                .ok_or_else(|| Error::Git("invalid porcelain v2 ordinary record".into()))?;
            entries.push(entry(EntryKind::Tracked, fields[8].clone(), None, &fields, 3, 4, 5));
        } else if text.starts_with("2 ") {
            let fields = split_fixed_fields(&text, 9)
                .filter(|f| f.len() == 10 && index < records.len())
                .ok_or_else(|| Error::Git("invalid porcelain v2 rename record".into()))?;
            let original = PyStr::decode_surrogateescape(records[index]);
            index += 1;
            let kind = if fields[8].starts_with("C") { EntryKind::Copy } else { EntryKind::Rename };
            entries.push(entry(kind, fields[9].clone(), Some(original), &fields, 3, 4, 5));
        } else if text.starts_with("u ") {
            let fields = split_fixed_fields(&text, 10)
                .filter(|f| f.len() == 11)
                .ok_or_else(|| Error::Git("invalid porcelain v2 unmerged record".into()))?;
            entries.push(entry(EntryKind::Tracked, fields[10].clone(), None, &fields, 3, 5, 6));
        }
    }
    // Git gives the old name of a rename on the disk its own record when it is also staged, and
    // that record does not say that the file is gone.
    let moved: HashSet<PyStr> = entries.iter().filter(|entry| entry.unstaged == Unstaged::Renamed).filter_map(|entry| entry.original_path.clone()).collect();
    for entry in entries.iter_mut().filter(|entry| entry.kind != EntryKind::Untracked && moved.contains(&entry.path)) {
        entry.mode_worktree = PyStr::from("000000");
        entry.unstaged = Unstaged::Deleted;
    }
    // A file that was renamed in the index and is gone from the disk leaves neither name.
    let mut old_names = Vec::new();
    for entry in entries.iter_mut().filter(|entry| entry.is_deleted() && entry.original_path.is_some()) {
        let is_rename = entry.kind == EntryKind::Rename;
        entry.kind = EntryKind::Tracked;
        let path = entry.original_path.take().filter(|_| is_rename);
        old_names.extend(path.map(|path| StatusEntry { path, unstaged: Unstaged::No, ..entry.clone() }));
    }
    entries.extend(old_names);
    Ok(entries)
}

pub fn matches_scope(path: &PyStr, scope: &Option<Vec<PyStr>>) -> bool {
    match scope {
        None => true,
        Some(paths) if paths.is_empty() => true,
        Some(paths) => paths.iter().any(|s| covers(s, path)),
    }
}

/// A scope can spell a name with composed letters and Git with separate ones, or the other way
/// round. On macOS both are the same file.
struct Scope {
    paths: Option<Vec<PyStr>>,
    composed: HashMap<PyStr, PyStr>,
}

impl Scope {
    fn read(git: &dyn Git, root: &[u8], paths: &Option<Vec<PyStr>>, entries: &[StatusEntry]) -> Result<Scope> {
        let mut scope = Scope { paths: paths.clone(), composed: HashMap::new() };
        let Some(paths) = paths.as_ref().filter(|paths| !paths.iter().all(|path| path.as_wtf8().is_ascii())) else { return Ok(scope) };
        let listed = entries.iter().flat_map(|entry| std::iter::once(&entry.path).chain(&entry.original_path));
        let names: Vec<&PyStr> = paths.iter().chain(listed).filter(|name| !name.as_wtf8().is_ascii() && !name.as_wtf8().contains(&b'\n')).collect();
        let composed = git::composed(git, root, &names.iter().map(|name| encode_path(name)).collect::<Result<Vec<_>>>()?)?;
        scope.composed = names.into_iter().cloned().zip(composed.iter().map(|name| PyStr::decode_surrogateescape(name))).collect();
        scope.paths = Some(paths.iter().map(|path| scope.name(path).clone()).collect());
        Ok(scope)
    }

    fn name<'a>(&'a self, path: &'a PyStr) -> &'a PyStr {
        self.composed.get(path).unwrap_or(path)
    }

    fn has(&self, path: &PyStr) -> bool {
        matches_scope(self.name(path), &self.paths)
    }
}

pub fn mode_for_path(path: &[u8]) -> &'static str {
    let Ok(info) = fs::symlink_metadata(os::os_path(path)) else {
        return "";
    };
    let kind = info.file_type();
    if kind.is_symlink() {
        "120000"
    } else if kind.is_dir() {
        "040000"
    } else if info.permissions().mode() & 0o111 != 0 {
        "100755"
    } else {
        "100644"
    }
}

pub fn hash_of_file(data: &[u8]) -> String {
    hex(&Sha256::new().chain_update(b"file\0").chain_update(data).finalize())
}

/// Hashes a working-tree path, tagging the kind so kinds cannot collide.
pub fn hash_working_path(path: &[u8]) -> Result<String> {
    let Ok(info) = fs::symlink_metadata(os::os_path(path)) else {
        return Ok(String::new());
    };
    let kind = info.file_type();
    let mut digest = Sha256::new();
    if kind.is_symlink() {
        digest.update(b"symlink\0");
        let target = fs::read_link(os::os_path(path)).map_err(|e| Error::Other(crate::error::os_error(&e, Some(path))))?;
        digest.update(os::path_bytes(&target));
    } else if kind.is_file() {
        digest.update(b"file\0");
        let Ok(mut file) = fs::File::open(os::os_path(path)) else {
            return Ok(String::new());
        };
        let mut buffer = vec![0u8; 1 << 20];
        loop {
            match file.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => digest.update(&buffer[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return Ok(String::new()),
            }
        }
    } else if kind.is_dir() {
        digest.update(b"directory\0");
        digest.update(mode_for_path(path).as_bytes());
    } else {
        digest.update(b"other\0");
        digest.update(mode_for_path(path).as_bytes());
    }
    Ok(hex(&digest.finalize()))
}

pub fn non_zero(mode: &PyStr) -> bool {
    !mode.is_empty() && mode != "000000"
}

pub fn entry_modes(entry: &StatusEntry, absolute: &[u8]) -> (PyStr, PyStr) {
    if entry.kind == EntryKind::Untracked {
        return (PyStr::from(mode_for_path(absolute)), PyStr::new());
    }
    let mode = if non_zero(&entry.mode_worktree) {
        entry.mode_worktree.clone()
    } else if non_zero(&entry.mode_index) {
        entry.mode_index.clone()
    } else {
        entry.mode_head.clone()
    };
    let old_mode = if non_zero(&entry.mode_head) { entry.mode_head.clone() } else { PyStr::new() };
    (mode, old_mode)
}

pub fn git_blob_hash(data: &[u8]) -> String {
    let mut digest = Sha1::new();
    digest.update(format!("blob {}\0", data.len()).as_bytes());
    digest.update(data);
    hex(&digest.finalize())
}

pub fn decode_text(data: &[u8]) -> Option<&str> {
    if data.contains(&0) {
        return None;
    }
    std::str::from_utf8(data).ok()
}

/// Splits patch or file text on newlines only, as git does.
pub fn split_patch_lines(text: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = text.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    lines
}

/// The all-added patch an untracked file would produce. The index line carries
/// the blob hash, so binary content still changes the patch when it changes.
pub fn synthesize_added_patch(path: &PyStr, mode: &str, data: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut line = |parts: &[&[u8]]| {
        for part in parts {
            out.extend_from_slice(part);
        }
        out.push(b'\n');
    };
    // Python formats the path into a str and encodes it strictly as UTF-8, so a
    // path that is not valid UTF-8 cannot produce a patch there either.
    let path_bytes = path
        .encode_strict()
        .ok_or_else(|| Error::Other(format!("'utf-8' codec can't encode the path {}", path.display())))?;
    line(&[b"diff --git a/", path_bytes, b" b/", path_bytes]);
    line(&[b"new file mode ", if mode.is_empty() { b"100644" } else { mode.as_bytes() }]);
    line(&[b"index ", "0".repeat(40).as_bytes(), b"..", git_blob_hash(data).as_bytes()]);
    line(&[b"--- /dev/null"]);
    line(&[b"+++ b/", path_bytes]);
    match decode_text(data) {
        None => line(&[b"Binary files /dev/null and b/", path_bytes, b" differ"]),
        Some(text) => {
            let body = split_patch_lines(text);
            line(&[format!("@@ -0,0 +1,{} @@", body.len()).as_bytes()]);
            for item in body {
                line(&[b"+", item.as_bytes()]);
            }
        }
    }
    Ok(out)
}

pub fn absolute_path(root: &[u8], path: &PyStr) -> Result<Vec<u8>> {
    let relative = encode_path(path)?;
    let mut out = root.to_vec();
    for part in relative.split(|&b| b == b'/') {
        if part.starts_with(b"/") || out.is_empty() {
            out = part.to_vec();
        } else {
            if !out.ends_with(b"/") {
                out.push(b'/');
            }
            out.extend_from_slice(part);
        }
    }
    Ok(out)
}

const SUBMODULE: &str = "160000";

fn blob_id(data: &[u8], length: usize) -> String {
    match length {
        64 => sha256_hex(&[format!("blob {}\0", data.len()).as_bytes(), data].concat()),
        _ => git_blob_hash(data),
    }
}

const CHANGES_EACH_TIME: &str = "changed while senpai read it, so try again. If a Git filter stores it differently each time, run `git add` for it first";

pub fn planned_content(planned: &PlannedTree, root: &[u8], path: &PyStr) -> Result<Option<Vec<u8>>> {
    let blob = match planned.changes.get(path) {
        Some(change) if !non_zero(&change.mode_worktree) => return Ok(None),
        Some(change) => change.blob.clone(),
        None => {
            let mut spec = format!("{}:", planned.id).into_bytes();
            spec.extend(encode_path(path)?);
            let mut args = git::args(&["rev-parse", "--verify", "--quiet"]);
            args.push(os::os_string(spec));
            tree::line(&planned.git.run(root, &args, &[0, 1, 128])?)
        }
    };
    if blob.is_empty() {
        return Ok(None);
    }
    // A Git filter makes the two differ, such as one for line ends or for large files.
    let absolute = absolute_path(root, path)?;
    let on_disk = match fs::read_link(os::os_path(&absolute)) {
        Ok(target) => Some(os::path_bytes(&target)),
        Err(_) => fs::read(os::os_path(&absolute)).ok(),
    };
    if let Some(data) = on_disk.filter(|data| blob_id(data, blob.len()) == blob) {
        return Ok(Some(data));
    }
    if planned.not_stored.contains(path) {
        let stored = planned.store_new(root, path, &blob)?;
        return stored.map(Some).ok_or_else(|| Error::Result(format!("{} {CHANGES_EACH_TIME}", path.display())));
    }
    planned.git.run(root, &git::args(&["cat-file", "blob", &blob]), &[0]).map(Some)
}

/// Git shortens the ids in the `index` line by the size of the repository, so
/// the same patch gets another one after a while. The id of the tree covers them.
fn planned_patch_hash(patch: &[u8]) -> String {
    let head = patch.windows(4).position(|bytes| bytes == b"\n@@ ").unwrap_or(patch.len());
    let index = patch[..head].windows(7).position(|bytes| bytes == b"\nindex ").map(|at| at + 1);
    let end = index.map(|start| patch[start..].iter().position(|&byte| byte == b'\n').map_or(patch.len(), |length| start + length + 1));
    match index.zip(end) {
        Some((start, end)) => sha256_hex(&[&patch[..start], &patch[end..]].concat()),
        None => sha256_hex(patch),
    }
}

fn planned_patch(git: &dyn Git, planned: &PlannedTree, root: &[u8], range: &Range, entry: &StatusEntry) -> Result<Vec<u8>> {
    if entry.kind == EntryKind::Untracked {
        // Git ends the path of a repository inside this one with a slash, and stores nothing for it.
        if entry.path.as_wtf8().ends_with(b"/") {
            return entry_patch(git, root, range, entry);
        }
        let Some(data) = planned_content(planned, root, &entry.path)? else {
            return Err(Error::Result(format!("{} {CHANGES_EACH_TIME}", entry.path.display())));
        };
        let mode = planned.changes.get(&entry.path).map(|change| change.mode_worktree.display()).unwrap_or_default();
        return synthesize_added_patch(&entry.path, &mode, &data);
    }
    let mut args = git::args(&["--literal-pathspecs", "diff", "--no-ext-diff", "--no-textconv", "--find-renames", "--ignore-submodules=none"]);
    args.extend(git::args(&[&range.baseline, &planned.id, "--"]));
    args.push(os::os_string(encode_path(&entry.path)?));
    let patch = planned.git.run(root, &args, &[0])?;
    // A submodule with uncommitted files changes nothing in the tree, but the person should know.
    if patch.is_empty() && entry.mode_head == SUBMODULE {
        return entry_patch(git, root, range, entry);
    }
    Ok(patch)
}

pub fn entry_patch(git: &dyn Git, root: &[u8], range: &Range, entry: &StatusEntry) -> Result<Vec<u8>> {
    if entry.kind == EntryKind::Untracked {
        let absolute = absolute_path(root, &entry.path)?;
        let data = fs::read(os::os_path(&absolute)).unwrap_or_default();
        return synthesize_added_patch(&entry.path, mode_for_path(&absolute), &data);
    }
    let mut args = git::args(&["diff", "--no-ext-diff", "--no-textconv", "--find-renames"]);
    if range.from_base || entry.staged {
        args.splice(0..0, git::args(&["--literal-pathspecs"]));
        args.push("--ignore-submodules=none".into());
    }
    if entry.staged {
        args.push("--cached".into());
    }
    args.push(range.baseline.as_str().into());
    if let Some(head) = &range.head {
        args.push(head.into());
    }
    args.push("--".into());
    args.push(os::os_string(encode_path(&entry.path)?));
    git.run(root, &args, &[0])
}

/// What a repository review compares: the baseline commit, and the commit it
/// ends at, or the working tree when `head` is `None`. `from_base` marks a
/// range given with a base. Those ranges and staged entries read paths
/// literally and show submodule changes; the default review does not, so its
/// fingerprints stay as they were.
#[derive(Clone, Debug, PartialEq)]
pub struct Range {
    pub baseline: String,
    pub head: Option<String>,
    pub from_base: bool,
    pub pull_request: Option<PullRequest>,
}

fn is_object_id(text: &str) -> bool {
    (40..=64).contains(&text.len()) && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn single_object_id(output: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(output);
    let candidate = text.trim_matches(crate::pystr::py_isspace_char);
    is_object_id(candidate).then(|| candidate.to_string())
}

fn resolve_commit(git: &dyn Git, root: &[u8], revision: &str) -> Result<String> {
    let spec = format!("{revision}^{{commit}}");
    let output = git.run(root, &git::args(&["rev-parse", "--verify", "--quiet", &spec]), &[0, 1, 128])?;
    single_object_id(&output).ok_or_else(|| {
        Error::Git(format!("unknown commit {revision:?} in {}", PyStr::decode_surrogateescape(root).display()))
    })
}

/// A history that `git replace --graft` joined has its merge base only with the replacement.
fn merge_base(root: &[u8], base: &str, head: &str) -> Result<String> {
    let output = GitWith(Vec::new()).run(root, &git::args(&["merge-base", base, head]), &[0, 1])?;
    single_object_id(&output).ok_or_else(|| {
        Error::Git(format!(
            "{base} and {head} share no merge base in {}",
            PyStr::decode_surrogateescape(root).display()
        ))
    })
}

/// Resolves a repository's range to commit ids. With a base, the baseline is
/// the merge base of the base and the head (or `HEAD`), as a pull request
/// diff uses; a revision that does not resolve is an error.
pub fn resolve_range(git: &dyn Git, root: &[u8], repository: &Repository) -> Result<Range> {
    // Git lists changes relative to the top level but reads paths relative to
    // the root, so a subfolder would show an empty diff for a real change.
    let above = git::run(git, root, &["rev-parse", "--show-cdup"])?;
    if !above.trim_ascii().is_empty() {
        return Err(Error::Usage(format!("{} is not the top folder of its Git worktree", repository.root.display())));
    }
    let Some(base) = &repository.base else {
        if let Some(pr) = &repository.pr {
            return resolve_pull_request(git, root, pr);
        }
        return Ok(Range { baseline: resolve_baseline(git, root)?, head: None, from_base: false, pull_request: None });
    };
    let base = resolve_commit(git, root, base)?;
    let head = match &repository.head {
        Some(head) => Some(resolve_commit(git, root, head)?),
        None => None,
    };
    let tip = match &head {
        Some(head) => head.clone(),
        None => resolve_commit(git, root, "HEAD")?,
    };
    Ok(Range { baseline: merge_base(root, &base, &tip)?, head, from_base: true, pull_request: None })
}

/// A pull request is the range from its base commit to its head commit, as
/// `gh` reports them now. Both commits must already be local: senpai never
/// fetches, so a missing one is an error that names the fetch to run.
fn resolve_pull_request(git: &dyn Git, root: &[u8], pr: &str) -> Result<Range> {
    let pull_request = crate::github::view(root, pr)?;
    let local = |oid: &str| {
        resolve_commit(git, root, oid).map_err(|_| {
            Error::Git(format!(
                "commit {oid} of pull request #{} is not in this repository; fetch it first, for example: git fetch origin pull/{}/head {}",
                pull_request.number, pull_request.number, pull_request.base_ref.display()
            ))
        })
    };
    let base = local(&pull_request.base_oid)?;
    let head = local(&pull_request.head_oid)?;
    Ok(Range {
        baseline: merge_base(root, &base, &head)?,
        head: Some(head),
        from_base: true,
        pull_request: Some(pull_request),
    })
}

/// Parses `git diff --raw -z --no-abbrev` records into ordered entries.
pub fn parse_raw_diff(data: &[u8]) -> Result<Vec<StatusEntry>> {
    let invalid = || Error::Git("invalid raw diff record".into());
    let records: Vec<&[u8]> = data.split(|&b| b == 0).collect();
    let mut entries = Vec::new();
    let mut index = 0;
    while index < records.len() {
        let record = records[index];
        index += 1;
        if record.is_empty() {
            continue;
        }
        let header = record.strip_prefix(b":").ok_or_else(invalid)?;
        let fields: Vec<&[u8]> = header.split(|&b| b == b' ').collect();
        if fields.len() != 5 || fields[4].is_empty() {
            return Err(invalid());
        }
        let field = |i: usize| PyStr::decode_surrogateescape(fields[i]);
        let mut next = || -> Result<PyStr> {
            let path = records.get(index).filter(|p| !p.is_empty()).ok_or_else(invalid)?;
            index += 1;
            Ok(PyStr::decode_surrogateescape(path))
        };
        let (kind, original_path, path) = match fields[4][0] {
            b'R' | b'C' => {
                let original = next()?;
                let kind = if fields[4][0] == b'C' { EntryKind::Copy } else { EntryKind::Rename };
                (kind, Some(original), next()?)
            }
            b'A' => (EntryKind::Added, None, next()?),
            b'U' => (EntryKind::Unmerged, None, next()?),
            _ => (EntryKind::Tracked, None, next()?),
        };
        entries.push(StatusEntry {
            kind,
            path,
            original_path,
            mode_head: field(0),
            mode_index: field(1),
            mode_worktree: field(1),
            blob: String::from_utf8_lossy(fields[3]).into_owned(),
            staged: false,
            unstaged: Unstaged::No,
        });
    }
    Ok(entries)
}

/// The entries a review covers: `git status` for the default range, so its
/// fingerprints stay as they were, and a raw diff from the baseline when a
/// base is given, so committed changes are included.
pub fn range_entries(git: &dyn Git, repository: &Repository, range: &Range) -> Result<Vec<StatusEntry>> {
    if let Some(staged) = &repository.staged {
        return partial_entries(git, repository, staged, &range.baseline);
    }
    if !range.from_base {
        return selected_entries(git, repository);
    }
    let root = repository.root_bytes()?;
    let mut args = git::args(&[
        "diff",
        "--raw",
        "-z",
        "--no-abbrev",
        "--no-ext-diff",
        "--find-renames",
        "--ignore-submodules=none",
        &range.baseline,
    ]);
    if let Some(head) = &range.head {
        args.push(head.into());
    }
    args.push("--".into());
    let mut entries = parse_raw_diff(&git.run(&root, &args, &[0])?)?;
    if range.head.is_none() {
        let status = git::run(git, &root, &["status", "--porcelain=v2", "-z", "--untracked-files=all"])?;
        entries.extend(parse_porcelain_v2(&status)?.into_iter().filter(|e| e.kind == EntryKind::Untracked));
    }
    // A rename out of scope still removes a file from it, so either side counts.
    let scope = Scope::read(git, &root, &repository.paths, &entries)?;
    entries.retain(|e| scope.has(&e.path) || e.original_path.as_ref().is_some_and(|old| scope.has(old)));
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(entries)
}

fn partial_entries(git: &dyn Git, repository: &Repository, staged: &[PyStr], baseline: &str) -> Result<Vec<StatusEntry>> {
    let root = repository.root_bytes()?;
    let raw = raw_changes(git, &root, &["--cached", baseline])?;
    let scope = Scope::read(git, &root, &Some(staged.to_vec()), &raw)?;
    let in_staged = |path: &PyStr| scope.has(path);
    let mut entries = if repository.paths.is_some() { selected_entries(git, repository)? } else { Vec::new() };
    if let Some(entry) = entries.iter().find(|e| e.original_path.as_ref().is_some_and(in_staged)) {
        return Err(Error::Result(format!(
            "{} is renamed from a path in --staged; name both sides in --paths or both in --staged",
            entry.path.display()
        )));
    }
    let (changes, others): (Vec<StatusEntry>, Vec<StatusEntry>) =
        raw.into_iter().partition(|e| in_staged(&e.path));
    if let Some(path) = staged.iter().find(|s| !changes.iter().any(|e| covers(scope.name(s), scope.name(&e.path)))) {
        return Err(Error::Result(format!("{} has no staged changes in {}", path.display(), repository.root.display())));
    }
    refuse_conflicts(&changes)?;
    let sides = || entries.iter().map(|e| (&e.path, e.original_path.as_ref()));
    if let Some(entry) = others.iter().find(|e| !is_reviewed(e, sides())) {
        return Err(Error::Result(format!(
            "{} is staged in {} but is not part of the review; unstage it or name it in --staged",
            entry.path.display(),
            repository.root.display()
        )));
    }
    entries.extend(changes.into_iter().map(|e| StatusEntry { staged: true, ..e }));
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(entries)
}

/// A page with files must not end in an approval that commits nothing. A submodule beside its
/// repository gets its new commit later, so its repository has no change yet.
pub fn refuse_nothing(snapshots: &[RepositorySnapshot]) -> Result<()> {
    for snapshot in snapshots.iter().filter(|s| !s.is_merge() && s.plan.as_ref().is_some_and(|plan| plan.changes_nothing)) {
        let root = encode_path(&snapshot.root)?;
        let is_beside = |file: &FileSnapshot| absolute_path(&root, &file.path).is_ok_and(|path| snapshots.iter().any(|other| encode_path(&other.root).is_ok_and(|root| root == path)));
        if snapshot.files.is_empty() || snapshot.files.iter().any(is_beside) {
            continue;
        }
        let name = snapshot.root.display();
        let is_folder = |file: &&FileSnapshot| absolute_path(&root, &file.path).is_ok_and(|path| mode_for_path(&path) == "040000");
        let (folders, files): (Vec<_>, Vec<_>) = snapshot.files.iter().partition(is_folder);
        let Some(file) = files.first() else {
            return Err(Error::Result(format!("nothing would be committed in {name}: {} is a repository of its own; review it with --repo", folders[0].path.display())));
        };
        let old_name = if snapshot.scope_paths.is_some() && file.is_deleted { ". If it is the new name of a renamed file, name the old one in --paths too" } else { "" };
        return Err(Error::Result(format!(
            "nothing would be committed in {name}: Git stores nothing new for {}. `git add` for that file takes it out of the review{old_name}",
            file.path.display()
        )));
    }
    Ok(())
}

pub fn refuse_conflicts(entries: &[StatusEntry]) -> Result<()> {
    match entries.iter().find(|e| e.kind == EntryKind::Unmerged) {
        None => Ok(()),
        Some(entry) => Err(Error::Result(format!("{} has merge conflicts; resolve and stage it first", entry.path.display()))),
    }
}

pub fn raw_changes(git: &dyn Git, root: &[u8], compare: &[&str]) -> Result<Vec<StatusEntry>> {
    let mut args = git::args(&["diff", "--raw", "-z", "--no-abbrev", "--no-ext-diff", "--no-renames", "--ignore-submodules=none"]);
    args.extend(git::args(compare));
    args.push("--".into());
    parse_raw_diff(&git.run(root, &args, &[0])?)
}

/// Whether a raw change is one of the reviewed `(path, old path)` pairs. The
/// source of a copy is an old path too, and only its removal was shown.
pub fn is_reviewed<'a>(change: &StatusEntry, mut sides: impl Iterator<Item = (&'a PyStr, Option<&'a PyStr>)>) -> bool {
    let removed = !non_zero(&change.mode_worktree);
    sides.any(|(path, old)| *path == change.path || (removed && old == Some(&change.path)))
}

/// Content identity for a file at a commit: the blob id and mode pin it, and
/// a deleted file has none, as a missing working path has none.
pub fn committed_content_hash(entry: &StatusEntry) -> String {
    if !non_zero(&entry.mode_worktree) {
        return String::new();
    }
    let mut digest = Sha256::new();
    digest.update(b"blob\0");
    digest.update(entry.mode_worktree.as_wtf8());
    digest.update(b"\0");
    digest.update(entry.blob.as_bytes());
    hex(&digest.finalize())
}

/// A range that ends at a commit hashes under its own label and binds the
/// head, so it can never share a fingerprint with a working-tree review.
pub fn fingerprint_range(head: &str, inner: &str) -> String {
    sha256_hex(format!("senpai-range-v1\0{head}\0{inner}").as_bytes())
}

const NO_TREE: &str = "-";

fn fingerprint_commit(plan: &CommitPlan, inner: &str) -> String {
    let tree = plan.tree.as_deref().unwrap_or(NO_TREE);
    sha256_hex(format!("senpai-commit-v1\0{tree}\0{}\0{inner}", plan.parents.join(" ")).as_bytes())
}

pub fn commit_parents(git: &dyn Git, root: &[u8], head: Option<String>) -> Result<Vec<String>> {
    let read = |name: &str| -> Result<String> {
        let path = git::path(git, root, name)?;
        match fs::read_to_string(os::os_path(&path)) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
            other => other.map_err(|e| Error::Other(crate::error::os_error(&e, Some(&path)))),
        }
    };
    let mut parents: Vec<String> = head.into_iter().collect();
    let merged = read("MERGE_HEAD")?;
    if merged.is_empty() {
        return Ok(parents);
    }
    // MERGE_HEAD can name a tag, and the commit gets what the tag points to.
    for id in merged.lines() {
        parents.push(resolve_commit(git, root, id)?);
    }
    if read("MERGE_MODE")? != "no-ff" {
        // Git drops a parent that another one contains. It does honour `git replace` here.
        let mut args = git::args(&["merge-base", "--independent"]);
        args.extend(parents.iter().map(OsString::from));
        let kept = GitWith(Vec::new()).run(root, &args, &[0])?;
        parents = String::from_utf8_lossy(&kept).lines().map(str::to_string).collect();
    }
    Ok(parents)
}

/// A review with staged paths hashes under its own label and binds their
/// names, so it can never share a fingerprint with a working-tree review.
fn fingerprint_staged(staged: &[PyStr], inner: &str) -> Result<String> {
    let mut data = b"senpai-staged-v1\0".to_vec();
    for path in staged {
        data.extend(encode_path(path)?);
        data.push(0);
    }
    data.extend_from_slice(inner.as_bytes());
    Ok(sha256_hex(&data))
}

pub fn resolve_baseline(git: &dyn Git, root: &[u8]) -> Result<String> {
    let output = git.run(root, &git::args(&["rev-parse", "--verify", "HEAD"]), &[0, 1, 128])?;
    let text = String::from_utf8_lossy(&output);
    let candidate = text.trim_matches(crate::pystr::py_isspace_char);
    Ok(if is_object_id(candidate) { candidate.to_string() } else { EMPTY_TREE.to_string() })
}

pub fn fingerprint_repository(root: &PyStr, baseline: &str, scope: &Option<Vec<PyStr>>, files: &[FileSnapshot]) -> Result<String> {
    let strict = |value: &PyStr| -> Result<Vec<u8>> {
        value
            .encode_strict()
            .map(<[u8]>::to_vec)
            .ok_or_else(|| Error::Other(format!("'utf-8' codec can't encode {}", value.display())))
    };
    let escaped = |value: &PyStr| -> Result<Vec<u8>> {
        value
            .encode_surrogateescape()
            .ok_or_else(|| Error::Other(format!("'utf-8' codec can't encode {}", value.display())))
    };
    let mut digest = Sha256::new();
    digest.update(strict(root)?);
    digest.update(b"\0");
    digest.update(baseline.as_bytes());
    digest.update(b"\0");
    match scope {
        Some(paths) if !paths.is_empty() => {
            let mut joined = PyStr::new();
            for (index, path) in paths.iter().enumerate() {
                if index > 0 {
                    joined.push_str("\0");
                }
                joined.push_pystr(path);
            }
            digest.update(strict(&joined)?);
        }
        _ => digest.update(b"*"),
    }
    for file in files {
        let empty = PyStr::new();
        let content = PyStr::from(file.content_hash.as_str());
        let patch = PyStr::from(file.patch_hash.as_str());
        for value in [
            &file.path,
            file.old_path.as_ref().unwrap_or(&empty),
            &file.mode,
            &file.old_mode,
            &content,
            &patch,
        ] {
            digest.update(b"\0");
            digest.update(escaped(value)?);
        }
    }
    Ok(hex(&digest.finalize()))
}

/// Status entries in scope, sorted the way Python sorts `str` paths.
pub fn selected_entries(git: &dyn Git, repository: &Repository) -> Result<Vec<StatusEntry>> {
    let root = repository.root_bytes()?;
    let status = git::run(git, &root, &["status", "--porcelain=v2", "-z", "--untracked-files=all"])?;
    let mut selected = parse_porcelain_v2(&status)?;
    let scope = Scope::read(git, &root, &repository.paths, &selected)?;
    selected.retain(|e| scope.has(&e.path));
    selected.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(selected)
}

fn modes_and_content(root: &[u8], range: &Range, entry: &StatusEntry) -> Result<(PyStr, PyStr, String)> {
    if range.head.is_some() || entry.staged {
        let old_mode = if non_zero(&entry.mode_head) { entry.mode_head.clone() } else { PyStr::new() };
        return Ok((entry.mode_worktree.clone(), old_mode, committed_content_hash(entry)));
    }
    let absolute = absolute_path(root, &entry.path)?;
    let (mode, old_mode) = entry_modes(entry, &absolute);
    Ok((mode, old_mode, hash_working_path(&absolute)?))
}

pub struct ReviewedFile {
    pub path: PyStr,
    pub mode: PyStr,
    /// None when the hash cannot tell a change: a folder that is a repository
    /// of its own, and a file that cannot be read.
    pub content_hash: Option<String>,
}

pub fn range_files(git: &dyn Git, repository: &Repository, range: &Range) -> Result<Vec<ReviewedFile>> {
    let root = repository.root_bytes()?;
    let file = |entry: StatusEntry| {
        let (mode, _, content) = modes_and_content(&root, range, &entry)?;
        let is_known = range.head.is_some() || entry.staged || {
            let on_disk = mode_for_path(&absolute_path(&root, &entry.path)?);
            let is_repository = entry.mode_worktree == "160000" || (entry.kind == EntryKind::Untracked && on_disk == "040000");
            !is_repository && (on_disk.is_empty() || !content.is_empty())
        };
        Ok(ReviewedFile { path: entry.path, mode, content_hash: is_known.then_some(content) })
    };
    range_entries(git, repository, range)?.into_iter().map(file).collect()
}

fn plan_tree(git: &dyn Git, root: &[u8], range: &Range, parents: &[String], entries: &[StatusEntry]) -> Result<PlannedTree> {
    let planned = PlannedTree::build(git, root, &range.baseline, parents, entries)?;
    let sides = || entries.iter().map(|e| (&e.path, e.original_path.as_ref()));
    match planned.changes.values().find(|change| !is_reviewed(change, sides())) {
        None => Ok(planned),
        Some(change) => Err(Error::Result(format!(
            "the commit would also change {}, which is not part of the review; review it too",
            change.path.display()
        ))),
    }
}

pub struct ReadFile<'a> {
    pub root: &'a [u8],
    pub range: &'a Range,
    pub entry: &'a StatusEntry,
    pub patch: &'a [u8],
    pub snapshot: &'a FileSnapshot,
    pub planned: Option<&'a PlannedTree>,
}

/// Reads the reviewed state once. A page that is built from what `each` gets
/// shows exactly what the fingerprint names.
pub fn read_repository(
    git: &dyn Git,
    repository: &Repository,
    each: &mut dyn FnMut(&ReadFile) -> Result<()>,
) -> Result<(RepositorySnapshot, Range)> {
    let root = repository.root_bytes()?;
    let range = resolve_range(git, &root, repository)?;
    let entries = range_entries(git, repository, &range)?;
    let can_commit = range.head.is_none() && !range.from_base;
    let parents = if can_commit { commit_parents(git, &root, head_of(&range.baseline))? } else { Vec::new() };
    let planned = can_commit.then(|| plan_tree(git, &root, &range, &parents, &entries));
    let mut files = Vec::new();
    for entry in &entries {
        let planned = planned.as_ref().and_then(|planned| planned.as_ref().ok());
        let patch = match planned {
            Some(planned) => planned_patch(git, planned, &root, &range, entry)?,
            None => entry_patch(git, &root, &range, entry)?,
        };
        let (mode, old_mode, content_hash) = modes_and_content(&root, &range, entry)?;
        let snapshot = FileSnapshot {
            path: entry.path.clone(),
            old_path: entry.original_path.clone(),
            mode,
            old_mode,
            content_hash,
            patch_hash: if planned.is_some() { planned_patch_hash(&patch) } else { sha256_hex(&patch) },
            is_deleted: entry.is_deleted(),
            unstaged: entry.unstaged,
            staged: entry.staged,
        };
        each(&ReadFile { root: &root, range: &range, entry, patch: &patch, snapshot: &snapshot, planned })?;
        files.push(snapshot);
    }
    let plan = match planned {
        None => None,
        Some(planned) => {
            let changes_nothing = planned.as_ref().is_ok_and(|planned| planned.changes.is_empty());
            Some(CommitPlan { changes_nothing, tree: planned.map(|planned| planned.id.clone()).map_err(|error| error.message()), parents })
        }
    };
    let inner = fingerprint_repository(&repository.root, &range.baseline, &repository.paths, &files)?;
    let fingerprint = match (&range.head, &repository.staged) {
        (Some(head), _) => fingerprint_range(head, &inner),
        (None, Some(staged)) => fingerprint_staged(staged, &inner)?,
        (None, None) => inner,
    };
    let fingerprint = plan.as_ref().map(|plan| fingerprint_commit(plan, &fingerprint)).unwrap_or(fingerprint);
    let snapshot = RepositorySnapshot {
        root: repository.root.clone(),
        baseline: range.baseline.clone(),
        head: range.head.clone(),
        scope_paths: repository.paths.clone().filter(|p| !p.is_empty()),
        files,
        plan,
        fingerprint,
    };
    Ok((snapshot, range))
}

pub fn collect_snapshot(git: &dyn Git, repositories: &[Repository]) -> Result<Snapshot> {
    let read = |repository| read_repository(git, repository, &mut |_| Ok(())).map(|(snapshot, _)| snapshot);
    join_snapshots(repositories.iter().map(read).collect::<Result<_>>()?)
}

pub fn join_snapshots(snapshots: Vec<RepositorySnapshot>) -> Result<Snapshot> {
    let mut joined = PyStr::new();
    for (index, snapshot) in snapshots.iter().enumerate() {
        if index > 0 {
            joined.push_str("\0");
        }
        joined.push_pystr(&snapshot.root);
        joined.push_str("\0");
        joined.push_str(&snapshot.fingerprint);
    }
    let bytes = joined
        .encode_strict()
        .ok_or_else(|| Error::Other("'utf-8' codec can't encode a repository root".into()))?;
    Ok(Snapshot { repositories: snapshots, fingerprint: sha256_hex(bytes) })
}

#[cfg(test)]
mod fingerprint_tests {
    use super::*;

    fn file(path: PyStr, old: Option<&str>, mode: &str, old_mode: &str, content: &str, patch: &str) -> FileSnapshot {
        FileSnapshot {
            path,
            old_path: old.map(PyStr::from),
            mode: mode.into(),
            old_mode: old_mode.into(),
            content_hash: content.into(),
            patch_hash: patch.into(),
            is_deleted: false,
            unstaged: Unstaged::Changed,
            staged: false,
        }
    }

    /// Values computed by the last Python client (commit 7659d0c) for the
    /// same inputs, so existing approvals keep matching this formula.
    #[test]
    fn fingerprints_match_the_recorded_python_client() {
        let h = |c: char| c.to_string().repeat(64);
        let cases = [
            (
                fingerprint_repository(
                    &"/repo".into(),
                    &"a".repeat(40),
                    &None,
                    &[file("a.py".into(), None, "100644", "100644", &h('c'), &h('p'))],
                ),
                "e68059bbb03f70bb960e9937ef0d90f6669f7c10e797c5949bc1c535d5d6fadc",
            ),
            (
                fingerprint_repository(
                    &"/srv/repo two".into(),
                    &"b".repeat(40),
                    &Some(vec!["src".into(), "docs/x.md".into()]),
                    &[
                        file("src/new.rs".into(), Some("src/old.rs"), "100755", "100644", &h('d'), &h('e')),
                        file("docs/x.md".into(), None, "000000", "100644", "", &h('f')),
                    ],
                ),
                "3649a836190d6d401db4d4d6cf3ad3e6143304777478cc0d62391947c3abe77c",
            ),
            (
                fingerprint_repository(
                    &"/repo".into(),
                    "4b825dc642cb6eb9a060e54bf8d69288fbee4904",
                    &None,
                    &[file(PyStr::decode_surrogateescape(b"caf\xe9.txt"), None, "120000", "", &h('1'), &h('2'))],
                ),
                "f09564491be5f07531240e231f0fe89ccb40f2ab18436fbf5728164c2d15e14a",
            ),
            (
                fingerprint_repository(&"/repo".into(), &"a".repeat(40), &Some(Vec::new()), &[]),
                "e0431bd7e2bb4f019911ec83d0167cbf19fa055b2dc960a1cf1afea707ac0010",
            ),
        ];
        for (index, (actual, expected)) in cases.into_iter().enumerate() {
            assert_eq!(actual.expect("fingerprint"), expected, "case {index}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn porcelain_records_parse_like_python() {
        let data = b"# branch.oid abc\0\
1 .M N... 100644 100644 100644 aaaa bbbb a.py\0\
2 R. N... 100644 100644 100644 aaaa bbbb R100 new name.txt\0old name.txt\0\
u UU N... 100644 100644 100644 100644 aaaa bbbb cccc conflict.txt\0\
? untracked file\0";
        let entries = parse_porcelain_v2(data).unwrap();
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[0].path, PyStr::from("a.py"));
        assert_eq!(entries[1].kind, EntryKind::Rename);
        assert_eq!(entries[1].path, PyStr::from("new name.txt"));
        assert_eq!(entries[1].original_path, Some(PyStr::from("old name.txt")));
        assert_eq!(entries[2].mode_index, PyStr::from("100644"));
        assert_eq!(entries[3].path, PyStr::from("untracked file"));
        assert!(parse_porcelain_v2(b"1 too few\0").is_err());
    }

    #[test]
    fn synthesized_patch_matches_python_shape() {
        let patch = synthesize_added_patch(&PyStr::from("n.txt"), "100644", b"a\nb\n").unwrap();
        let text = String::from_utf8(patch).unwrap();
        assert!(text.starts_with("diff --git a/n.txt b/n.txt\nnew file mode 100644\nindex 0000000000000000000000000000000000000000.."));
        assert!(text.ends_with("+++ b/n.txt\n@@ -0,0 +1,2 @@\n+a\n+b\n"));
        assert_eq!(git_blob_hash(b""), "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391");
    }

    #[test]
    fn a_longer_object_id_keeps_the_hash_of_a_planned_patch() {
        let patch = |ids: &str, line: &str| format!("diff --git a/n b/n\nindex {ids} 100644\n--- a/n\n+++ b/n\n@@ -1 +1 @@\n-index 1\n+{line}\n");
        let hash = |ids: &str, line: &str| planned_patch_hash(patch(ids, line).as_bytes());
        assert_eq!(hash("abc1234..def1234", "index 2"), hash("abc12345..def12345", "index 2"));
        assert_ne!(hash("abc1234..def1234", "index 2"), hash("abc1234..def1234", "index 3"));
    }

    #[test]
    fn raw_diff_records_parse_kinds_modes_and_blobs() {
        let z = "0".repeat(40);
        let (a, b) = ("a".repeat(40), "b".repeat(40));
        let data = format!(
            ":100644 100644 {a} {b} M\0mod.rs\0:000000 100755 {z} {b} A\0new.sh\0\
:100644 000000 {a} {z} D\0gone.txt\0:100644 100644 {a} {b} R087\0old name.txt\0new name.txt\0"
        );
        let entries = parse_raw_diff(data.as_bytes()).unwrap();
        assert_eq!(entries.len(), 4);
        assert_eq!((entries[0].kind.clone(), entries[0].blob.as_str()), (EntryKind::Tracked, b.as_str()));
        assert_eq!(entries[1].kind, EntryKind::Added);
        assert_eq!(entries[1].mode_worktree, PyStr::from("100755"));
        assert_eq!(entries[2].mode_worktree, PyStr::from("000000"));
        assert_eq!(entries[3].kind, EntryKind::Rename);
        assert_eq!(entries[3].path, PyStr::from("new name.txt"));
        assert_eq!(entries[3].original_path, Some(PyStr::from("old name.txt")));
        assert!(parse_raw_diff(b"100644 100644 a b M\0x\0").is_err());
        assert!(parse_raw_diff(format!(":100644 100644 {a} {b} R100\0only-old\0").as_bytes()).is_err());
    }

    #[test]
    fn range_fingerprints_bind_the_head_and_differ_from_the_inner_value() {
        let inner = "c".repeat(64);
        let one = fingerprint_range(&"1".repeat(40), &inner);
        assert_ne!(one, inner);
        assert_ne!(one, fingerprint_range(&"2".repeat(40), &inner));
        assert_eq!(one, fingerprint_range(&"1".repeat(40), &inner));
    }

    #[test]
    fn scope_matches_directories_and_exact_paths() {
        let scope = Some(vec![PyStr::from("src")]);
        assert!(matches_scope(&PyStr::from("src/a.rs"), &scope));
        assert!(matches_scope(&PyStr::from("src"), &scope));
        assert!(!matches_scope(&PyStr::from("srcx/a.rs"), &scope));
    }
}
