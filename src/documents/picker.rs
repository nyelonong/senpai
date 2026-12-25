use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::io::{Error, ErrorKind};
use std::ops::ControlFlow;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::folders::{self, Added, Listed};
use super::{covers, covers_all_of, from_home, is_home_of, is_linked_worktree, is_skipped, last_names, look_in, places_in, walk};
use crate::config::DocumentFolder;
use crate::json::{Object, Value};
use crate::work::{failed, Outcome};
use crate::work_page::is_markdown;

pub(super) const DOCS: &str = "docs";
const MAX_DOCUMENTS: usize = 5000;
const MAX_FOLDERS: usize = 1000;
const PLACES_NAMED: usize = 3;
const LOOK_TIME: Duration = Duration::from_secs(4);
const DOCS_TIME: Duration = Duration::from_secs(1);
const ANSWER_TIME: Duration = Duration::from_secs(6);
const MAX_LOOKS: usize = 4;
const FEWEST_COPIES: usize = 50;

static LOOKS: AtomicUsize = AtomicUsize::new(0);

struct Look;

impl Look {
    fn start() -> Option<Self> {
        let look = Self;
        (LOOKS.fetch_add(1, Ordering::SeqCst) < MAX_LOOKS).then_some(look)
    }
}

impl Drop for Look {
    fn drop(&mut self) {
        LOOKS.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Opening a folder can wait without an end: for a disk on the network, or for
/// a person who has to answer macOS.
fn answer_in<T: Send + 'static>(time: Duration, look: impl FnOnce() -> Outcome<T> + Send + 'static) -> Outcome<T> {
    let running = Look::start().ok_or("Other folders have not answered yet. Try again in a moment.")?;
    let (answer, answers) = mpsc::channel();
    let work = move || {
        let _running = running;
        let _ = answer.send(look());
    };
    std::thread::Builder::new().spawn(work).map_err(|e| format!("unable to look at the folder: {e}"))?;
    answers.recv_timeout(time).unwrap_or_else(|_| Err(NO_ANSWER.into()))
}

const NOT_OFFERED: &str = "senpai does not offer this folder. Write its path in config.yaml.";

const NO_ANSWER: &str = if cfg!(target_os = "macos") {
    "This folder does not answer. If macOS asks for permission, answer it, then try again."
} else {
    "This folder does not answer. Try again, or choose another one."
};

fn why(folder: &Path, error: &Error) -> String {
    let is_macos_privacy = cfg!(target_os = "macos") && error.raw_os_error() == Some(libc::EPERM);
    match error.kind() {
        _ if is_macos_privacy => "macOS does not let senpai read this folder. Allow it in System Settings, under Privacy & Security, Files & Folders.".into(),
        ErrorKind::PermissionDenied => "You have no permission to read this folder.".into(),
        ErrorKind::NotFound => "This folder is gone.".into(),
        ErrorKind::TimedOut => "This folder is too large to show. Write its path in config.yaml.".into(),
        _ => failed("read", folder, error),
    }
}

fn named(at: &str) -> Outcome<PathBuf> {
    let home = folders::home_folder().ok_or("senpai does not know your home folder.")?;
    let below = Path::new(at);
    let is_offered = |part: Component| matches!(part, Component::Normal(name) if !is_skipped(name));
    if !below.components().all(is_offered) {
        return Err(NOT_OFFERED.into());
    }
    if at.contains('*') {
        return Err("senpai cannot list a folder with * in its name.".into());
    }
    Ok(home.iter().chain(below).collect())
}

fn place(at: &str) -> Outcome<PathBuf> {
    let folder = named(at)?;
    if !std::fs::metadata(&folder).map_err(|e| why(&folder, &e))?.is_dir() {
        return Err("This is not a folder.".into());
    }
    folders::refuse_outside_home(&folder)?;
    Ok(folder)
}

fn cover_of(listed: &[Listed], folder: &Path) -> Option<PathBuf> {
    let bases = listed.iter().filter(|listed| listed.folder.is_whole()).map(|listed| &listed.folder.base);
    bases.into_iter().find(|base| covers(base, folder)).cloned()
}

fn part_of(listed: &[Listed], folder: &Path) -> Option<String> {
    let part = listed.iter().find(|listed| !listed.folder.is_whole() && listed.folder.base == folder)?;
    Some(part.folder.below.to_string_lossy().into_owned())
}

pub(super) fn inside(at: String) -> Outcome<Object> {
    answer_in(ANSWER_TIME, move || {
        let folder = place(&at)?;
        let seen = look_in(&folder, Some(Instant::now() + LOOK_TIME), is_markdown).map_err(|e| why(&folder, &e))?;
        let listed = folders::read().listed;
        let is_covered = cover_of(&listed, &folder).is_some();
        let mut names: Vec<&str> = seen.folders.iter().filter(|name| !is_skipped(name)).filter_map(|name| name.to_str()).collect();
        names.sort_unstable();
        let shown = names.iter().take(MAX_FOLDERS).map(|name| {
            let path = folder.join(name);
            let is_listed = is_covered && !is_linked_worktree(&path.join(".git")) || listed.iter().any(|listed| listed.folder.is_whole() && listed.folder.base == path);
            Value::Object(Object::new().with("name", *name).with("isListed", is_listed).with("only", part_of(&listed, &path)))
        });
        Ok(Object::new().with("folders", shown.collect::<Vec<_>>()).with("left", names.len().saturating_sub(MAX_FOLDERS)))
    })
}

#[derive(Default)]
struct Count {
    documents: usize,
    in_docs: usize,
    is_docs_partial: bool,
    places: Vec<String>,
    copies: BTreeMap<PathBuf, usize>,
    is_partial: bool,
}

impl Count {
    fn add(&mut self, below: &Path, documents: &[std::ffi::OsString]) {
        self.documents += documents.len();
        let copies = documents.iter().filter(|name| is_copy_of_library(name)).count();
        if copies > 0 {
            self.copies.insert(below.to_path_buf(), copies);
        }
    }

    fn count_docs(&mut self, homes: Vec<PathBuf>, until: Instant) {
        let mut is_over = false;
        for place in places_in(homes, Path::new(DOCS)).into_iter().filter(|place| !place.is_in_another) {
            let mut documents = Vec::new();
            if !is_over {
                let (found, error) = place.documents(Some(until));
                documents = found;
                self.in_docs += documents.len();
                is_over = self.in_docs > MAX_DOCUMENTS || error.is_some_and(|error| error.kind() == ErrorKind::TimedOut);
            }
            if is_over || !documents.is_empty() {
                self.places.push(last_names(&place.home, 1));
            }
        }
        self.is_docs_partial = is_over || self.is_partial;
    }

    fn deepest_folder_of_copies(&self) -> Option<(PathBuf, usize)> {
        let mut found = None;
        let mut top = PathBuf::new();
        loop {
            let mut below: BTreeMap<&OsStr, usize> = BTreeMap::new();
            for (folder, copies) in &self.copies {
                if let Some(name) = folder.strip_prefix(&top).ok().and_then(|rest| rest.iter().next()) {
                    *below.entry(name).or_default() += copies;
                }
            }
            let Some((name, copies)) = below.into_iter().max_by_key(|(_, copies)| *copies) else { return found };
            if copies < FEWEST_COPIES || copies * 2 <= self.documents {
                return found;
            }
            top.push(name);
            found = Some((top.clone(), copies));
        }
    }
}

fn is_copy_of_library(name: &OsStr) -> bool {
    let name = name.to_string_lossy().to_lowercase();
    matches!(Path::new(&name).file_stem().and_then(OsStr::to_str), Some("readme" | "changelog"))
}

fn count_in(folder: &Path, with_docs: bool) -> Outcome<Count> {
    let mut count = Count::default();
    let docs = Path::new(DOCS);
    let mut homes: Vec<PathBuf> = Vec::new();
    let walked = walk(folder, Some(Instant::now() + LOOK_TIME), |inner, seen| {
        let below = inner.strip_prefix(folder).unwrap_or(inner);
        count.add(below, &seen.files);
        if with_docs && is_home_of(docs, inner, seen) {
            homes.push(inner.to_path_buf());
        }
        if !with_docs && count.documents > MAX_DOCUMENTS { ControlFlow::Break(()) } else { ControlFlow::Continue(()) }
    });
    match walked {
        Err(error) if error.kind() == ErrorKind::TimedOut => count.is_partial = true,
        other => other.map_err(|e| why(folder, &e))?,
    }
    count.count_docs(homes, Instant::now() + DOCS_TIME);
    Ok(count)
}

fn way(only: Option<&str>, documents: usize, is_partial: bool) -> Object {
    let is_more = is_partial || documents > MAX_DOCUMENTS;
    Object::new().with("only", only).with("documents", documents.min(MAX_DOCUMENTS)).with("isMore", is_more)
}

pub(super) fn count(at: String) -> Outcome<Object> {
    answer_in(ANSWER_TIME, move || {
        let folder = place(&at)?;
        let listed = folders::read().listed;
        let answer = Object::new().with("path", from_home(&folder));
        if let Some(cover) = cover_of(&listed, &folder) {
            return Ok(answer.with("cover", from_home(&cover)).with("ways", Vec::new()));
        }
        // To look for each docs folder in the home folder, macOS would ask
        // about its protected folders one after another.
        let with_docs = !at.is_empty();
        let count = count_in(&folder, with_docs)?;
        let mut ways = Vec::new();
        if with_docs && count.places.len() > 1 {
            let is_listed = listed.iter().any(|listed| listed.folder.base == folder && listed.folder.below == Path::new(DOCS));
            let named = count.places.iter().take(PLACES_NAMED).map(|name| Value::from(name.as_str()));
            let docs = way(Some(DOCS), count.in_docs, count.is_docs_partial).with("isListed", is_listed);
            ways.push(Value::Object(docs.with("places", named.collect::<Vec<_>>()).with("left", count.places.len().saturating_sub(PLACES_NAMED))));
        }
        let copied = count.deepest_folder_of_copies().map(|(folder, documents)| Value::Object(Object::new().with("folder", &*folder.to_string_lossy()).with("documents", documents)));
        ways.push(Value::Object(way(None, count.documents, count.is_partial).with("isListed", false).with("copied", copied.unwrap_or(Value::Null))));
        Ok(answer.with("cover", Value::Null).with("ways", ways))
    })
}

fn offered(at: &str) -> Outcome<PathBuf> {
    let folder = place(at)?;
    std::fs::read_dir(&folder).map_err(|e| why(&folder, &e))?;
    Ok(folder)
}

pub(super) fn add(at: String, only: Option<&'static str>) -> Outcome<Object> {
    let (folder, covered) = answer_in(ANSWER_TIME, move || {
        let folder = offered(&at)?;
        let parts = folders::read().listed.into_iter().map(|listed| listed.folder).filter(|part| only.is_none() && part.base == folder && !part.is_whole());
        let until = Some(Instant::now() + LOOK_TIME);
        let covered: Vec<DocumentFolder> = parts.filter(|part| covers_all_of(&folder, part, until)).collect();
        Ok((DocumentFolder { base: folder, below: only.unwrap_or_default().into() }, covered))
    })?;
    let text = folder.to_text();
    let Added { replaced } = folders::add(folder, &covered)?;
    Ok(Object::new().with("folder", text).with("replaced", replaced))
}

pub(super) fn undo(folder: DocumentFolder, at: Option<usize>) -> Outcome<Object> {
    if at.is_some() {
        let DocumentFolder { base, below } = folder.clone();
        answer_in(ANSWER_TIME, move || {
            let home = folders::home_folder().ok_or(folders::OUTSIDE_HOME)?;
            let from_home = base.strip_prefix(home).map_err(|_| folders::OUTSIDE_HOME)?;
            if !below.as_os_str().is_empty() && below != Path::new(DOCS) {
                return Err(NOT_OFFERED.into());
            }
            let at = from_home.to_str().ok_or(NOT_OFFERED)?;
            let folder = named(at)?;
            match folder.symlink_metadata() {
                Err(error) if error.kind() == ErrorKind::NotFound => folders::refuse_way_out_of_home(&folder),
                _ => offered(at).map(drop),
            }
        })?;
    }
    folders::undo(folder, at).map(|is_listed| Object::new().with("isListed", is_listed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_that_does_not_answer_holds_neither_the_page_nor_the_service() {
        let short = Duration::from_millis(20);
        let gates: Vec<mpsc::Sender<()>> = (0..MAX_LOOKS)
            .map(|_| {
                let (open, gate) = mpsc::channel();
                assert_eq!(answer_in(short, move || Ok(gate.recv().is_ok())), Err(NO_ANSWER.into()));
                open
            })
            .collect();
        assert!(answer_in(ANSWER_TIME, || Ok(())).is_err_and(|why| why.contains("have not answered yet")));
        drop(gates);
        let end = Instant::now() + ANSWER_TIME;
        while LOOKS.load(Ordering::SeqCst) > 0 && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(answer_in(ANSWER_TIME, || Ok(5)), Ok(5));
    }

    #[test]
    fn a_look_stops_when_its_time_is_over() {
        let late = Instant::now().checked_sub(Duration::from_secs(1));
        let stopped = walk(Path::new(env!("CARGO_MANIFEST_DIR")), late, |_, _| ControlFlow::Continue(()));
        assert_eq!(stopped.map_err(|e| e.kind()), Err(ErrorKind::TimedOut));
    }

    #[test]
    fn docs_folders_are_counted_also_when_the_walk_or_their_own_time_ran_out() {
        let top = std::fs::canonicalize(std::env::temp_dir()).unwrap().join(format!("senpai-docs-{}", crate::os::uuid4_hex()));
        let homes: Vec<PathBuf> = ["a", "b", "c"].iter().map(|name| top.join(name)).collect();
        for home in &homes {
            std::fs::create_dir_all(home.join(DOCS)).unwrap();
            std::fs::write(home.join("docs/a.md"), "").unwrap();
        }
        let counted = |until: Instant| {
            let mut count = Count { is_partial: true, ..Count::default() };
            count.count_docs(homes.clone(), until);
            (count.places, count.in_docs, count.is_docs_partial)
        };
        let names = ["a", "b", "c"].map(String::from).to_vec();
        assert_eq!(counted(Instant::now() + ANSWER_TIME), (names.clone(), 3, true));
        assert_eq!(counted(Instant::now().checked_sub(DOCS_TIME).unwrap()), (names, 0, true));
        std::fs::remove_dir_all(top).unwrap();
    }

    #[test]
    fn copies_of_libraries_are_named_by_the_deepest_folder_that_holds_most_documents() {
        let mut count = Count::default();
        let names = |names: &[&str]| names.iter().map(Into::into).collect::<Vec<_>>();
        count.add(Path::new("web/docs"), &names(&["a.md", "b.md", "README.md"]));
        assert_eq!(count.deepest_folder_of_copies(), None);
        for at in 0..30 {
            count.add(&Path::new("web/libs").join(at.to_string()), &names(&["README.md", "ChangeLog.md"]));
        }
        assert_eq!(count.deepest_folder_of_copies(), Some(("web/libs".into(), 60)));
        count.add(Path::new("till"), &vec!["a.md".into(); 70]);
        assert_eq!(count.deepest_folder_of_copies(), None, "they are not the most any more");
    }
}
