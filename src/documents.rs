use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{Error, ErrorKind, Read};
use std::ops::ControlFlow;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::config::{parse_folder, DocumentFolder};
use crate::html::{self, Visitor};
use crate::json::{Object, Value};
use crate::work::failed;
use crate::work_page::{is_markdown, read_text, seconds_since_1970, Refusal};
use crate::{keys, os};

mod changes;
mod folders;
mod images;
mod links;
mod picker;
mod search;
pub(crate) use changes::{serve_change, serve_look};
use folders::{Folders, Listed as ListedFolder, Unread};
pub(crate) use images::serve as serve_image;
pub(crate) use links::find as find_links;
pub(crate) use search::search;

const SKIPPED: [&str; 10] = ["node_modules", "vendor", "worktrees", "target", "build", "dist", "DerivedData", "Pods", "__pycache__", "venv"];
const FOUND_ALIVE: Duration = Duration::from_secs(600);
const NONE_FOUND_ALIVE: Duration = Duration::from_secs(60);
// With more threads macOS uses more CPU and does not answer sooner.
const THREADS: usize = 3;
const FOLDERS_AT_ONCE: usize = 256;
const TITLE_BYTES: u64 = 4096;
const MAX_ASKED: usize = 100;
const NOT_HERE: &str = "There is no document at this address. It was moved or deleted, or its folder is not in the list.";

static FOUND: Mutex<Vec<(DocumentFolder, Instant, Vec<PathBuf>)>> = Mutex::new(Vec::new());

pub(crate) fn has_folders() -> bool {
    let folders = folders::read();
    !folders.listed.is_empty() || !folders.unread.is_empty()
}

/// A disk answers many reads at once, and a first look mostly waits for it.
/// The answers keep the order of the items.
fn in_parts<T: Sync, R: Send>(items: &[T], look: impl Fn(&[T]) -> Vec<R> + Sync) -> Vec<R> {
    if items.len() < THREADS {
        return look(items);
    }
    std::thread::scope(|scope| {
        let look = &look;
        let parts: Vec<_> = items.chunks(items.len().div_ceil(THREADS)).map(|part| scope.spawn(move || look(part))).collect();
        parts.into_iter().flat_map(|part| part.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))).collect()
    })
}

fn is_skipped(name: &OsStr) -> bool {
    name.as_bytes().starts_with(b".") || SKIPPED.iter().any(|skipped| name == *skipped)
}

fn homes_with<'a>(folders: &'a [ListedFolder], path: &'a Path) -> impl Iterator<Item = (PathBuf, &'a Path)> {
    let is_shown = path.file_name().is_some_and(|name| !is_skipped(name));
    let open = folders.iter().filter(move |listed| is_shown && listed.refuse_way_out_of_home().is_ok());
    open.filter_map(|listed| Some((home_in(real_base(&listed.folder).ok()?, &listed.folder.below, path)?, listed.folder.below.as_path())))
}

fn is_listed_as_written(folders: &[ListedFolder], path: &Path) -> bool {
    homes_with(folders, path).next().is_some() || folders.iter().any(|listed| home_in(listed.folder.base.clone(), &listed.folder.below, path).is_some())
}

fn home_in(base: PathBuf, below: &Path, path: &Path) -> Option<PathBuf> {
    let dirs: Vec<&OsStr> = path.strip_prefix(&base).ok()?.parent()?.iter().collect();
    let below: Vec<&OsStr> = below.iter().collect();
    let is_clear = |dirs: &[&OsStr]| !dirs.iter().any(|name| is_skipped(name));
    let above = (0..=dirs.len().checked_sub(below.len())?)
        .find(|&at| dirs[at..].starts_with(&below) && is_clear(&dirs[..at]) && is_clear(&dirs[at + below.len()..]))?;
    Some(dirs[..above].iter().fold(base, |home, name| home.join(name)))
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

struct Opened {
    file: fs::File,
    about: fs::Metadata,
    home: PathBuf,
    path: PathBuf,
}

fn without_ways_up(path: &Path) -> PathBuf {
    let mut plain = PathBuf::new();
    for part in path.components() {
        if part == Component::ParentDir {
            plain.pop();
        } else {
            plain.push(part);
        }
    }
    plain
}

fn open_listed(folders: &Folders, asked: &Path, is_kind: fn(&str) -> bool) -> Option<Opened> {
    let plain = without_ways_up(asked);
    if !is_listed_as_written(&folders.listed, &plain) {
        return None;
    }
    let path = fs::canonicalize(plain).ok().filter(|path| path.to_str().is_some_and(is_kind))?;
    let (home, _) = homes_with(&folders.listed, &path).next()?;
    let (file, about) = open_real(&path)?;
    Some(Opened { file, about, home, path })
}

fn open_address(folders: &Folders, parts: &[&str], is_kind: fn(&str) -> bool) -> Result<Opened, Refusal> {
    let asked: String = parts.iter().map(|part| format!("/{}", html::percent_decode(part))).collect();
    let refusal = || folders.unread.first().map_or((404, NOT_HERE.to_string()), |unread| (500, unread.text()));
    open_listed(folders, Path::new(&asked), is_kind).ok_or_else(refusal)
}

pub(crate) fn read(parts: &[&str], visitor: Visitor) -> Result<Object, Refusal> {
    let Opened { file, home, path, .. } = open_address(&folders::read(), parts, is_markdown)?;
    let name = path.strip_prefix(&home).unwrap_or(&path).to_string_lossy();
    Ok(read_text(file, &path, visitor)?.with("folder", last_names(&home, 1)).with("name", &*name))
}

#[derive(Default)]
struct Seen {
    folders: Vec<OsString>,
    files: Vec<OsString>,
    is_worktree: bool,
}

fn is_linked_worktree(git: &Path) -> bool {
    fs::read_to_string(git).is_ok_and(|link| link.contains("/worktrees/"))
}

fn look_in(folder: &Path, until: Option<Instant>, is_kind: fn(&str) -> bool) -> std::io::Result<Seen> {
    let mut seen = Seen::default();
    for entry in fs::read_dir(folder)?.flatten() {
        if until.is_some_and(|until| Instant::now() > until) {
            return Err(ErrorKind::TimedOut.into());
        }
        let (name, Ok(kind)) = (entry.file_name(), entry.file_type()) else { continue };
        if kind.is_dir() {
            seen.folders.push(name);
        } else if kind.is_file() && name == ".git" {
            seen.is_worktree = is_linked_worktree(&entry.path());
        } else if kind.is_file() && !is_skipped(&name) && name.to_str().is_some_and(is_kind) {
            seen.files.push(name);
        }
    }
    Ok(seen)
}

fn walk(base: &Path, until: Option<Instant>, each: impl FnMut(&Path, &Seen) -> ControlFlow<()>) -> std::io::Result<()> {
    walk_for(is_markdown, base, until, each)
}

fn walk_for(is_kind: fn(&str) -> bool, base: &Path, until: Option<Instant>, mut each: impl FnMut(&Path, &Seen) -> ControlFlow<()>) -> std::io::Result<()> {
    // A look with a limit is for the folder picker: macOS then asks a person
    // about one protected folder at a time.
    let at_once = if until.is_some() { 1 } else { FOLDERS_AT_ONCE };
    let mut next = vec![base.to_path_buf()];
    while !next.is_empty() {
        let folders = next.split_off(next.len().saturating_sub(at_once));
        let looked = in_parts(&folders, |part| part.iter().map(|folder| look_in(folder, until, is_kind)).collect());
        for (folder, seen) in folders.iter().zip(looked) {
            let seen = match seen {
                Err(error) if folder == base || error.kind() == ErrorKind::TimedOut => return Err(error),
                Err(_) => continue,
                Ok(seen) if seen.is_worktree && folder != base => continue,
                Ok(seen) => seen,
            };
            if each(folder, &seen).is_break() {
                return Ok(());
            }
            next.extend(seen.folders.iter().filter(|name| !is_skipped(name)).map(|name| folder.join(name)));
        }
    }
    Ok(())
}

struct Problem {
    short: String,
    text: String,
}

impl Problem {
    fn new(path: &Path, error: &Error) -> Self {
        let short = match error.kind() {
            ErrorKind::NotFound => "Not found",
            ErrorKind::PermissionDenied => "No permission to read it",
            ErrorKind::NotADirectory => "Not a folder",
            _ => "Cannot be read",
        };
        Self { short: short.into(), text: failed("read", path, error) }
    }

    fn none_inside(folder: &DocumentFolder) -> Self {
        let short = format!("No {} folder inside", folder.below.display());
        let text = format!("there is no {} folder in {}; linked worktrees of Git are left out", folder.below.display(), folder.base.display());
        Self { short, text }
    }
}

fn is_home_of(below: &Path, home: &Path, seen: &Seen) -> bool {
    let is_real = |path: &Path| fs::canonicalize(path).is_ok_and(|real| real == path);
    below.iter().next().is_some_and(|first| seen.folders.iter().any(|name| name == first)) && is_real(&home.join(below))
}

struct Place {
    home: PathBuf,
    top: PathBuf,
    is_in_another: bool,
}

impl Place {
    fn documents(&self, until: Option<Instant>) -> (Vec<PathBuf>, Option<Error>) {
        let mut documents = Vec::new();
        let walked = walk(&self.top, until, |folder, seen| {
            documents.extend(seen.files.iter().map(|name| folder.join(name)));
            ControlFlow::Continue(())
        });
        let is_forgotten = |error: &Error| error.kind() == ErrorKind::NotFound && self.home != self.top;
        (documents, walked.err().filter(|error| !is_forgotten(error)))
    }
}

fn places_in(homes: Vec<PathBuf>, below: &Path) -> Vec<Place> {
    let mut places: Vec<Place> = homes.into_iter().map(|home| Place { top: home.iter().chain(below).collect(), home, is_in_another: false }).collect();
    places.sort_by(|a, b| a.top.cmp(&b.top));
    let mut outer = 0;
    for at in 1..places.len() {
        places[at].is_in_another = places[at].top.starts_with(&places[outer].top);
        if !places[at].is_in_another {
            outer = at;
        }
    }
    places
}

fn homes_of(folder: &DocumentFolder, until: Option<Instant>) -> std::io::Result<Vec<PathBuf>> {
    let base = real_base(folder)?;
    if folder.is_whole() {
        return Ok(vec![base]);
    }
    let found = || {
        let mut found = FOUND.lock().unwrap_or_else(|e| e.into_inner());
        found.retain(|(_, at, homes)| at.elapsed() < if homes.is_empty() { NONE_FOUND_ALIVE } else { FOUND_ALIVE });
        found
    };
    if let Some((_, _, homes)) = found().iter().find(|(known, _, _)| known == folder) {
        return Ok(homes.clone());
    }
    let mut homes = Vec::new();
    walk(&base, until, |home, seen| {
        if is_home_of(&folder.below, home, seen) {
            homes.push(home.to_path_buf());
        }
        ControlFlow::Continue(())
    })?;
    let mut found = found();
    found.retain(|(known, _, _)| known != folder);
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

fn look_at(listed: &Listed, visitor: Visitor) -> Option<Document> {
    let (file, about) = open_real(&listed.path)?;
    let mut start = Vec::new();
    // The first read of a file that is only in iCloud downloads all of it.
    if !is_only_in_cloud(&about) {
        file.take(TITLE_BYTES).read_to_end(&mut start).ok()?;
    }
    let title = title_in(&String::from_utf8_lossy(&start)).filter(|title| visitor == Visitor::Computer || !keys::has_key(title));
    Some(Document { path: listed.path.clone(), home: listed.home.clone(), title, changed: seconds_since_1970(&about).unwrap_or(0) })
}

fn last_names(path: &Path, count: usize) -> String {
    let names: Vec<_> = path.iter().map(OsStr::to_string_lossy).collect();
    names[names.len().saturating_sub(count)..].join("/")
}

struct Listed {
    path: PathBuf,
    home: PathBuf,
    source: usize,
}

struct Source {
    listed: ListedFolder,
    documents: usize,
    places: usize,
    problem: Option<Problem>,
}

impl Source {
    fn into_value(self, inside: Option<String>) -> Value {
        let Self { listed: ListedFolder { folder, is_from_config }, documents, places, problem } = self;
        Value::Object(
            Object::new()
                .with("folder", folder.to_text())
                .with("path", from_home(&folder.base))
                .with("only", only_text(&folder))
                .with("from", from_text(is_from_config))
                .with("documents", documents)
                .with("places", places)
                .with("inside", inside)
                .with("problem", problem.map(|problem| problem.short)),
        )
    }
}

fn only_text(folder: &DocumentFolder) -> Option<String> {
    (!folder.is_whole()).then(|| folder.below.to_string_lossy().into_owned())
}

fn from_text(is_from_config: bool) -> &'static str {
    if is_from_config { "config" } else { "page" }
}

fn from_home(path: &Path) -> String {
    match folders::home_folder().and_then(|home| Some(path.strip_prefix(home).ok()?.to_path_buf())) {
        Some(below) if below.as_os_str().is_empty() => "~".into(),
        Some(below) => format!("~/{}", below.display()),
        None => path.display().to_string(),
    }
}

fn covers(base: &Path, folder: &Path) -> bool {
    let Ok(below) = folder.strip_prefix(base) else { return false };
    if below.iter().any(is_skipped) || !fs::canonicalize(base).is_ok_and(|base| fs::canonicalize(folder).is_ok_and(|real| real == base.join(below))) {
        return false;
    }
    !folder.ancestors().take(below.iter().count()).any(|dir| is_linked_worktree(&dir.join(".git")))
}

fn covers_all_of(base: &Path, folder: &DocumentFolder, until: Option<Instant>) -> bool {
    if !covers(base, &folder.base) || folder.below.iter().any(is_skipped) {
        return false;
    }
    match (real_base(folder), homes_of(folder, until)) {
        (Ok(inner), Ok(homes)) => homes.iter().all(|home| covers(&inner, &home.join(&folder.below))),
        (_, Err(error)) => error.kind() != ErrorKind::TimedOut,
        (Err(_), _) => true,
    }
}

struct Found {
    files: Vec<Listed>,
    sources: Vec<Source>,
    stopped: Vec<DocumentFolder>,
    unread: Vec<Unread>,
}

impl Found {
    fn problems(&self) -> Vec<Value> {
        let of_sources = self.sources.iter().filter_map(|source| Some(source.problem.as_ref()?.text.clone()));
        self.unread.iter().map(Unread::text).chain(of_sources).map(Value::from).collect()
    }

    fn cover_of(&self, folder: &DocumentFolder) -> Option<&DocumentFolder> {
        let readable = self.sources.iter().filter(|source| source.problem.is_none()).map(|source| &source.listed.folder);
        readable.filter(|outer| outer.is_whole() && *outer != folder).find(|outer| covers_all_of(&outer.base, folder, None))
    }

    fn part_of(&self, folder: &DocumentFolder) -> Option<&DocumentFolder> {
        let base = real_base(folder).ok()?;
        let file = self.files.iter().find(|file| home_in(base.clone(), &folder.below, &file.path).is_some())?;
        Some(&self.sources[file.source].listed.folder)
    }

    fn stopped_value(&self, folder: &DocumentFolder, is_from_config: bool) -> Value {
        let cover = self.cover_of(folder);
        let still = cover.or_else(|| self.part_of(folder)).map(|outer| Object::new().with("path", from_home(&outer.base)).with("only", only_text(outer)).with("isAll", cover.is_some()));
        let is_gone = fs::metadata(&folder.base).is_err_and(|error| error.kind() == ErrorKind::NotFound);
        Value::Object(
            Object::new()
                .with("folder", folder.to_text())
                .with("path", from_home(&folder.base))
                .with("only", only_text(folder))
                .with("from", from_text(is_from_config))
                .with("isGone", is_gone)
                .with("still", still),
        )
    }

    fn stopped_values(&self, asked: &[DocumentFolder]) -> Vec<Value> {
        let is_replaced = |folder: &DocumentFolder| !asked.contains(folder) && self.cover_of(folder).is_some_and(|outer| outer.base == folder.base);
        let is_listed = |folder: &DocumentFolder| self.sources.iter().any(|source| source.listed.folder == *folder);
        let of_config = self.stopped.iter().filter(|folder| !is_replaced(folder)).map(|folder| self.stopped_value(folder, true));
        let is_of_page = |folder: &DocumentFolder| !self.stopped.contains(folder) && !is_listed(folder) && folders::refuse_way_out_of_home(&folder.base).is_ok();
        let of_page = asked.iter().filter(|folder| is_of_page(folder)).map(|folder| self.stopped_value(folder, false));
        of_config.chain(of_page).collect()
    }

    fn sources_value(self) -> Vec<Value> {
        let covers: Vec<Option<String>> = self.sources.iter().map(|source| Some(from_home(&self.cover_of(&source.listed.folder)?.base))).collect();
        let shown = self.sources.into_iter().zip(covers).map(|(source, outer)| {
            let outer = outer.filter(|_| source.problem.is_none());
            source.into_value(outer)
        });
        shown.collect()
    }
}

fn read_source(at: usize, listed: ListedFolder, files: &mut Vec<Listed>, known: &mut HashSet<PathBuf>) -> Source {
    let mut source = Source { listed, documents: 0, places: 0, problem: None };
    if let Err(text) = source.listed.refuse_way_out_of_home() {
        return Source { problem: Some(Problem { short: "Leads to another folder".into(), text }), ..source };
    }
    let folder = &source.listed.folder;
    let homes = match homes_of(folder, None) {
        Ok(homes) if homes.is_empty() => return Source { problem: Some(Problem::none_inside(folder)), ..source },
        Ok(homes) => homes,
        Err(error) => return Source { problem: Some(Problem::new(&folder.base, &error)), ..source },
    };
    for place in places_in(homes, &folder.below) {
        let (mut paths, error) = place.documents(None);
        if let Some(error) = error {
            source.problem = Some(Problem::new(&place.top, &error));
        }
        if !place.is_in_another && !paths.is_empty() {
            source.documents += paths.len();
            source.places += 1;
        }
        paths.retain(|path| known.insert(path.clone()));
        files.extend(paths.into_iter().map(|path| Listed { path, home: place.home.clone(), source: at }));
    }
    source
}

fn find() -> Found {
    let Folders { listed, stopped, unread } = folders::read();
    let (mut files, mut known) = (Vec::new(), HashSet::new());
    let sources = listed.into_iter().enumerate().map(|(at, folder)| read_source(at, folder, &mut files, &mut known)).collect();
    Found { files, sources, stopped, unread }
}

fn home_names<'a>(homes: &BTreeSet<&'a Path>) -> HashMap<&'a Path, String> {
    let mut shared: HashMap<String, usize> = HashMap::new();
    for home in homes {
        *shared.entry(last_names(home, 1)).or_default() += 1;
    }
    let name_of = |home: &Path| if shared[&last_names(home, 1)] > 1 { last_names(home, 2) } else { last_names(home, 1) };
    homes.iter().map(|home| (*home, name_of(home))).collect()
}

/// `stopped_on_page` is `None` for a visitor who may not learn which folders
/// a person stopped.
pub(crate) fn list(visitor: Visitor, stopped_on_page: Option<Vec<String>>) -> Object {
    let mut found = find();
    let stopped = stopped_on_page.map(|texts| {
        let asked: Vec<DocumentFolder> = texts.iter().take(MAX_ASKED).filter_map(|text| parse_folder(text).ok()).collect();
        found.stopped_values(&asked)
    });
    let problems = found.problems();
    let (files, unread) = (std::mem::take(&mut found.files), std::mem::take(&mut found.unread));
    let mut documents: Vec<Document> = in_parts(&files, |part| part.iter().filter_map(|file| look_at(file, visitor)).collect());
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
    let list = Object::new().with("folders", homes_shown.collect::<Vec<_>>()).with("documents", shown.collect::<Vec<_>>()).with("sources", found.sources_value()).with("problems", problems).with("unread", unread.into_iter().map(Unread::into_value).collect::<Vec<_>>());
    match stopped {
        Some(stopped) => list.with("stopped", stopped),
        None => list,
    }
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
    fn many_places_are_compared_in_a_moment_and_a_nested_one_is_found() {
        let homes = |names: &[&str]| names.iter().map(PathBuf::from).collect::<Vec<_>>();
        let nested = places_in(homes(&["/gone/a", "/gone/a/b", "/gone/a/docs/x"]), Path::new("docs"));
        let nested: Vec<(PathBuf, bool)> = nested.into_iter().map(|place| (place.home, place.is_in_another)).collect();
        assert_eq!(nested, [("/gone/a/b".into(), false), ("/gone/a".into(), false), ("/gone/a/docs/x".into(), true)]);
        let start = Instant::now();
        let many = (0..12_000).map(|at| format!("/gone/a/long/way/down/to/the/shop/{at}").into()).collect();
        assert_eq!(places_in(many, Path::new("docs")).iter().filter(|place| !place.is_in_another).count(), 12_000);
        assert!(start.elapsed() < Duration::from_secs(1), "{:?}", start.elapsed());
    }

    #[test]
    fn a_search_that_finds_nothing_is_remembered_and_one_without_time_is_not() {
        let top = fs::canonicalize(std::env::temp_dir()).unwrap().join(format!("senpai-homes-{}", os::uuid4_hex()));
        fs::create_dir_all(top.join("shop")).unwrap();
        let folder = DocumentFolder { base: top.clone(), below: "plans".into() };
        let late = Instant::now().checked_sub(Duration::from_secs(1));
        assert!(!covers_all_of(&top, &folder, late), "it does not know yet");
        assert!(covers_all_of(&top, &folder, None));
        assert!(covers_all_of(&top, &folder, late), "it knows without a new search");
        fs::remove_dir_all(top).unwrap();
    }

    #[test]
    fn parts_keep_the_order_and_leave_nothing_out() {
        for count in 0..20 {
            let items: Vec<usize> = (0..count).collect();
            assert_eq!(in_parts(&items, <[usize]>::to_vec), items);
        }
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
