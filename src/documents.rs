use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{Error, ErrorKind, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::config::DocumentFolder;
use crate::html::{self, Visitor};
use crate::json::{Object, Value};
use crate::work::{failed, Outcome};
use crate::work_page::{is_markdown, read_text, seconds_since_1970, Refusal};
use crate::{keys, os};

mod folders;
mod search;
use folders::{Folders, Unread};
pub(crate) use search::search;

const SKIPPED: [&str; 10] = ["node_modules", "vendor", "worktrees", "target", "build", "dist", "DerivedData", "Pods", "__pycache__", "venv"];
const FOUND_ALIVE: Duration = Duration::from_secs(600);
const TITLE_BYTES: u64 = 4096;
const NOT_HERE: &str = "There is no document at this address. It was moved or deleted, or the config does not list its folder.";

static FOUND: Mutex<Vec<(DocumentFolder, Instant, Vec<PathBuf>)>> = Mutex::new(Vec::new());

pub(crate) fn has_page() -> bool {
    let folders = folders::read();
    !folders.listed.is_empty() || !folders.unread.is_empty()
}

fn is_skipped(name: &OsStr) -> bool {
    name.as_bytes().starts_with(b".") || SKIPPED.iter().any(|skipped| name == *skipped)
}

fn home_of(folders: &[DocumentFolder], path: &Path) -> Option<PathBuf> {
    if is_skipped(path.file_name()?) {
        return None;
    }
    folders.iter().find_map(|folder| {
        let base = real_base(folder).ok()?;
        let dirs: Vec<&OsStr> = path.strip_prefix(&base).ok()?.parent()?.iter().collect();
        let below: Vec<&OsStr> = folder.below.iter().collect();
        let is_clear = |dirs: &[&OsStr]| !dirs.iter().any(|name| is_skipped(name));
        let above = (0..=dirs.len().checked_sub(below.len())?)
            .find(|&at| dirs[at..].starts_with(&below) && is_clear(&dirs[..at]) && is_clear(&dirs[at + below.len()..]))?;
        Some(dirs[..above].iter().fold(base, |home, name| home.join(name)))
    })
}

#[cfg(target_os = "macos")]
fn path_of(file: &fs::File) -> Option<PathBuf> {
    use std::os::fd::AsRawFd;
    let mut path = [0u8; libc::PATH_MAX as usize];
    // SAFETY: F_GETPATH writes at most PATH_MAX bytes, with the final NUL.
    let done = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETPATH, path.as_mut_ptr()) };
    let end = path.iter().position(|&byte| byte == 0)?;
    (done != -1).then(|| os::os_path(&path[..end]).to_path_buf())
}

#[cfg(not(target_os = "macos"))]
fn path_of(file: &fs::File) -> Option<PathBuf> {
    use std::os::fd::AsRawFd;
    fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd())).ok()
}

/// macOS has two real paths for one folder, such as `/Users` and
/// `/System/Volumes/Data/Users`, and an open file names only one of them.
fn real_base(folder: &DocumentFolder) -> std::io::Result<PathBuf> {
    let base = fs::OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY).open(&folder.base)?;
    path_of(&base).ok_or_else(Error::last_os_error)
}

#[cfg(target_os = "macos")]
fn is_only_in_cloud(about: &fs::Metadata) -> bool {
    use std::os::macos::fs::MetadataExt;
    const SF_DATALESS: u32 = 0x4000_0000;
    about.st_flags() & SF_DATALESS != 0
}

#[cfg(not(target_os = "macos"))]
fn is_only_in_cloud(_: &fs::Metadata) -> bool {
    false
}

/// A part of the checked `path` can become a link before it is opened, so the
/// open file itself must say where it is.
fn open_real(path: &Path) -> Option<(fs::File, fs::Metadata)> {
    let file = fs::OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(path).ok()?;
    let about = file.metadata().ok()?;
    (about.is_file() && path_of(&file).as_deref() == Some(path)).then_some((file, about))
}

pub(crate) fn read(parts: &[&str], visitor: Visitor) -> Result<Object, Refusal> {
    let folders = folders::read();
    let asked: String = parts.iter().map(|part| format!("/{}", html::percent_decode(part))).collect();
    let found = fs::canonicalize(asked).ok().filter(|path| path.to_str().is_some_and(is_markdown)).and_then(|path| {
        let home = home_of(&folders.listed, &path)?;
        Some((open_real(&path)?.0, home, path))
    });
    let (file, home, path) = found.ok_or_else(|| folders.unread.first().map_or((404, NOT_HERE.to_string()), |unread| (500, unread.text())))?;
    let name = path.strip_prefix(&home).unwrap_or(&path).to_string_lossy();
    Ok(read_text(file, &path, visitor)?.with("folder", last_names(&home, 1)).with("name", &*name))
}

#[derive(Default)]
struct Seen {
    folders: Vec<OsString>,
    documents: Vec<OsString>,
    is_worktree: bool,
}

fn look_in(folder: &Path) -> std::io::Result<Seen> {
    let mut seen = Seen::default();
    for entry in fs::read_dir(folder)?.flatten() {
        let (name, Ok(kind)) = (entry.file_name(), entry.file_type()) else { continue };
        if kind.is_dir() {
            seen.folders.push(name);
        } else if kind.is_file() && name == ".git" {
            seen.is_worktree = fs::read_to_string(entry.path()).is_ok_and(|link| link.contains("/worktrees/"));
        } else if kind.is_file() && !is_skipped(&name) && name.to_str().is_some_and(is_markdown) {
            seen.documents.push(name);
        }
    }
    Ok(seen)
}

fn walk(base: &Path, mut each: impl FnMut(&Path, &Seen)) -> std::io::Result<()> {
    let mut next = vec![base.to_path_buf()];
    while let Some(folder) = next.pop() {
        let seen = match look_in(&folder) {
            Err(error) if folder == base => return Err(error),
            Err(_) => continue,
            Ok(seen) if seen.is_worktree && folder != base => continue,
            Ok(seen) => seen,
        };
        each(&folder, &seen);
        next.extend(seen.folders.iter().filter(|name| !is_skipped(name)).map(|name| folder.join(name)));
    }
    Ok(())
}

fn homes_of(folder: &DocumentFolder) -> Outcome<Vec<PathBuf>> {
    let base = real_base(folder).map_err(|e| failed("read", &folder.base, &e))?;
    let Some(first) = folder.below.iter().next() else { return Ok(vec![base]) };
    let mut found = FOUND.lock().unwrap_or_else(|e| e.into_inner());
    found.retain(|(_, at, _)| at.elapsed() < FOUND_ALIVE);
    if let Some((_, _, homes)) = found.iter().find(|(known, _, _)| known == folder) {
        return Ok(homes.clone());
    }
    let mut homes = Vec::new();
    let is_real = |path: &Path| fs::canonicalize(path).is_ok_and(|real| real == path);
    let searched = walk(&base, |home, seen| {
        if seen.folders.iter().any(|name| name == first) && is_real(&home.join(&folder.below)) {
            homes.push(home.to_path_buf());
        }
    });
    searched.map_err(|e| failed("read", &base, &e))?;
    if homes.is_empty() {
        return Err(format!("no folder matches {}/**/{}; linked worktrees of Git are left out", folder.base.display(), folder.below.display()));
    }
    homes.sort();
    found.push((folder.clone(), Instant::now(), homes.clone()));
    Ok(homes)
}

struct Document {
    path: PathBuf,
    home: PathBuf,
    title: Option<String>,
    changed: u64,
}

fn title_in(start: &str) -> Option<String> {
    let mut lines = start.strip_prefix('\u{feff}').unwrap_or(start).lines();
    let mut line = lines.next()?;
    if line.trim_end() == "---" {
        lines.find(|line| line.trim_end() == "---")?;
        line = lines.next()?;
    }
    while line.trim().is_empty() {
        line = lines.next()?;
    }
    let title: String = line.strip_prefix("# ")?.trim().trim_end_matches('#').chars().filter(|c| !matches!(c, '`' | '*')).collect();
    Some(title.trim().to_string()).filter(|title| !title.is_empty())
}

fn look_at(path: PathBuf, home: &Path, visitor: Visitor) -> Option<Document> {
    let (file, about) = open_real(&path)?;
    let mut start = Vec::new();
    // The first read of a file that is only in iCloud downloads all of it.
    if !is_only_in_cloud(&about) {
        file.take(TITLE_BYTES).read_to_end(&mut start).ok()?;
    }
    let title = title_in(&String::from_utf8_lossy(&start)).filter(|title| visitor == Visitor::Computer || !keys::has_key(title));
    Some(Document { path, home: home.to_path_buf(), title, changed: seconds_since_1970(&about).unwrap_or(0) })
}

fn last_names(path: &Path, count: usize) -> String {
    let names: Vec<_> = path.iter().map(OsStr::to_string_lossy).collect();
    names[names.len().saturating_sub(count)..].join("/")
}

struct Listed {
    path: PathBuf,
    home: PathBuf,
}

struct Found {
    files: Vec<Listed>,
    problems: Vec<Value>,
    unread: Vec<Unread>,
}

fn find() -> Result<Found, Refusal> {
    let Folders { listed: folders, unread } = folders::read();
    if folders.is_empty() && unread.is_empty() {
        return Err((404, "The config lists no `folders` with documents.".into()));
    }
    let mut problems: Vec<Value> = unread.iter().map(|unread| Value::from(unread.text())).collect();
    let (mut all, mut known) = (Vec::new(), HashSet::new());
    for folder in &folders {
        let homes = homes_of(folder).unwrap_or_else(|problem| {
            problems.push(Value::from(problem));
            Vec::new()
        });
        for home in homes {
            let top: PathBuf = home.iter().chain(folder.below.iter()).collect();
            let mut paths = Vec::new();
            let walked = walk(&top, |folder, seen| paths.extend(seen.documents.iter().map(|name| folder.join(name))));
            let is_forgotten = |error: &Error| error.kind() == ErrorKind::NotFound && home != top;
            if let Some(error) = walked.err().filter(|error| !is_forgotten(error)) {
                problems.push(Value::from(failed("read", &top, &error)));
            }
            paths.retain(|path| known.insert(path.clone()));
            all.extend(paths.into_iter().map(|path| Listed { path, home: home.clone() }));
        }
    }
    Ok(Found { files: all, problems, unread })
}

fn home_names<'a>(homes: &BTreeSet<&'a Path>) -> HashMap<&'a Path, String> {
    let mut shared: HashMap<String, usize> = HashMap::new();
    for home in homes {
        *shared.entry(last_names(home, 1)).or_default() += 1;
    }
    let name_of = |home: &Path| if shared[&last_names(home, 1)] > 1 { last_names(home, 2) } else { last_names(home, 1) };
    homes.iter().map(|home| (*home, name_of(home))).collect()
}

pub(crate) fn list(visitor: Visitor) -> Result<Object, Refusal> {
    let Found { files, problems, unread } = find()?;
    let mut documents: Vec<Document> = files.into_iter().filter_map(|file| look_at(file.path, &file.home, visitor)).collect();
    documents.sort_by(|a, b| b.changed.cmp(&a.changed).then_with(|| a.path.cmp(&b.path)));
    let homes: BTreeSet<&Path> = documents.iter().map(|document| document.home.as_path()).collect();
    let names = home_names(&homes);
    let homes_shown = homes.iter().map(|home| Value::Object(Object::new().with("name", names[home].as_str()).with("path", home.to_string_lossy().as_ref())));
    let index: HashMap<&Path, usize> = homes.iter().enumerate().map(|(at, home)| (*home, at)).collect();
    let shown = documents.iter().map(|document| {
        let name = document.path.strip_prefix(&document.home).unwrap_or(&document.path);
        Value::Object(
            Object::new()
                .with("folder", index[document.home.as_path()])
                .with("name", name.to_string_lossy().as_ref())
                .with("title", document.title.as_deref().map_or(Value::Null, Value::from))
                .with("changed", Value::Int(document.changed.into())),
        )
    });
    Ok(Object::new().with("folders", homes_shown.collect::<Vec<_>>()).with("documents", shown.collect::<Vec<_>>()).with("problems", problems).with("unread", unread.into_iter().map(Unread::into_value).collect::<Vec<_>>()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_that_became_a_link_after_its_check_does_not_open() {
        use std::os::unix::fs::symlink;
        let top = std::env::temp_dir().join(format!("senpai-doc-{}", os::uuid4_hex()));
        fs::create_dir_all(top.join("outside")).unwrap();
        let top = fs::canonicalize(top).unwrap();
        fs::write(top.join("outside/a.md"), "# Secret").unwrap();
        symlink(top.join("outside/a.md"), top.join("link.md")).unwrap();
        symlink(top.join("outside"), top.join("notes")).unwrap();
        assert!(open_real(&top.join("outside/a.md")).is_some());
        for name in ["link.md", "notes/a.md", "outside", "missing.md"] {
            assert!(open_real(&top.join(name)).is_none(), "{name}");
        }
        fs::remove_dir_all(top).unwrap();
    }

    #[test]
    fn a_title_is_the_heading_that_comes_first() {
        for (start, title) in [
            ("# Cups\n", Some("Cups")),
            ("\u{feff}\n\n#  The `cup` **shop** ##\n", Some("The cup shop")),
            ("---\r\ntags: cups\r\n---\r\n# Cups\r\n", Some("Cups")),
            ("---\ntags: cups\n", None),
            ("Text\n# Cups\n", None),
            ("## Cups\n", None),
            ("#\n", None),
            ("# \n", None),
            ("", None),
        ] {
            assert_eq!(title_in(start).as_deref(), title, "{start:?}");
        }
    }
}
