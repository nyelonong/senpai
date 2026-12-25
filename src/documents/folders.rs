use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::config::{parse_folder, Config, DocumentFolder};
use crate::json::{self, Object, Value};
use crate::work::{failed, Outcome};
use crate::{inbox, os};

const SAVED: &str = "folders.json";
const LOCK: &str = "folders.lock";
const LOCK_WAIT: Duration = Duration::from_secs(5);

pub(super) struct Unread {
    file: String,
    why: String,
}

impl Unread {
    pub(super) fn text(&self) -> String {
        format!("unable to read {}: {}", self.file, self.why)
    }

    pub(super) fn into_value(self) -> Value {
        Value::Object(Object::new().with("file", self.file).with("why", self.why))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Listed {
    pub(super) folder: DocumentFolder,
    pub(super) is_from_config: bool,
}

impl Listed {
    /// A folder that the page added can become a link later. The config accepts
    /// a link.
    pub(super) fn refuse_way_out_of_home(&self) -> Outcome<()> {
        if self.is_from_config { Ok(()) } else { refuse_way_out_of_home(&self.folder.base) }
    }
}

pub(super) struct Folders {
    pub(super) listed: Vec<Listed>,
    pub(super) stopped: Vec<DocumentFolder>,
    pub(super) unread: Vec<Unread>,
}

/// `removed` is `None` when it cannot be read. The folders of the config then
/// stay off the list, because a person can have taken any of them off.
#[derive(Default, Debug, PartialEq)]
struct Saved {
    added: Vec<DocumentFolder>,
    removed: Option<Vec<DocumentFolder>>,
}

struct Parsed {
    saved: Saved,
    damage: Option<&'static str>,
}

struct ReadSaved {
    saved: Saved,
    damage: Option<String>,
}

fn saved_path() -> Outcome<PathBuf> {
    Ok(inbox::home().map_err(|e| e.message())?.join(SAVED))
}

fn parse(text: &str) -> Parsed {
    let value = json::loads_str(text).ok();
    let Some(lists) = value.as_ref().and_then(Value::as_object).filter(|lists| lists.has_exact_keys(&["added", "removed"])) else {
        return Parsed { saved: Saved::default(), damage: Some("the file is damaged") };
    };
    let folders = |name: &str| -> Vec<Option<DocumentFolder>> {
        let items = lists.get(name).and_then(Value::as_array).map_or(&[Value::Null][..], Vec::as_slice);
        items.iter().map(|item| parse_folder(&item.as_pystr()?.display()).ok()).collect()
    };
    let (added, removed) = (folders("added"), folders("removed"));
    let is_whole = added.iter().chain(&removed).all(Option::is_some);
    Parsed {
        saved: Saved { added: added.into_iter().flatten().collect(), removed: removed.into_iter().collect() },
        damage: (!is_whole).then_some("a part of the file is damaged"),
    }
}

fn read_saved() -> ReadSaved {
    let lost = |why: String| ReadSaved { saved: Saved::default(), damage: Some(why) };
    let path = match saved_path() {
        Ok(path) => path,
        Err(error) => return lost(error),
    };
    match fs::read(&path) {
        Ok(text) => {
            let Parsed { saved, damage } = parse(&String::from_utf8_lossy(&text));
            ReadSaved { saved, damage: damage.map(|damage| format!("{damage}: {}", path.display())) }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => ReadSaved { saved: Saved { removed: Some(Vec::new()), ..Saved::default() }, damage: None },
        Err(e) => lost(failed("read", &path, &e)),
    }
}

fn merge(config: Vec<DocumentFolder>, saved: Saved) -> (Vec<Listed>, Vec<DocumentFolder>) {
    let (stopped, from_config): (Vec<_>, Vec<_>) = match &saved.removed {
        Some(removed) => config.into_iter().partition(|folder| removed.contains(folder)),
        None => Default::default(),
    };
    let stopped = stopped.into_iter().filter(|folder| !saved.added.contains(folder)).collect();
    let mut listed: Vec<Listed> = Vec::new();
    for (folder, is_from_config) in from_config.into_iter().map(|folder| (folder, true)).chain(saved.added.into_iter().map(|folder| (folder, false))) {
        if !listed.iter().any(|known| known.folder == folder) {
            listed.push(Listed { folder, is_from_config });
        }
    }
    (listed, stopped)
}

type Folder = DocumentFolder;

fn saved_text(folder: &Folder) -> String {
    let below_home = home_folder().and_then(|home| Some(Path::new("~").join(folder.base.strip_prefix(home).ok()?)));
    Folder { base: below_home.unwrap_or_else(|| folder.base.clone()), below: folder.below.clone() }.to_text()
}

fn change<T>(edit: impl FnOnce(&mut Vec<Folder>, &mut Vec<Folder>, Option<&[Folder]>) -> Outcome<T>) -> Outcome<T> {
    let home = inbox::ensure_home().map_err(|e| e.message())?;
    let lock_path = home.join(LOCK);
    let lock = os::lock(&lock_path, LOCK_WAIT).map_err(|e| failed("lock", &lock_path, &e))?;
    let _lock = lock.ok_or("another page changes the folders; try again")?;
    let ReadSaved { saved, damage } = read_saved();
    let mut removed = match (saved.removed, damage) {
        (Some(removed), None) => removed,
        (_, damage) => return Err(damage.unwrap_or_default()),
    };
    let (mut added, config) = (saved.added, Config::folders().ok());
    let before = (added.clone(), removed.clone());
    let done = edit(&mut added, &mut removed, config.as_deref())?;
    if (&added, &removed) != (&before.0, &before.1) {
        let texts = |folders: &[Folder]| folders.iter().map(|folder| Value::from(saved_text(folder))).collect::<Vec<_>>();
        let lists = Object::new().with("added", texts(&added)).with("removed", texts(&removed));
        os::write_atomic(&home.join(SAVED), json::dumps(&Value::Object(lists), json::COMPACT).as_bytes())?;
    }
    Ok(done)
}

pub(super) fn stop(folder: &Folder) -> Outcome<Option<usize>> {
    change(|added, removed, config| {
        let at = added.iter().position(|known| known == folder);
        if at.is_none() && config.is_none() {
            return Err("senpai cannot read config.yaml, so it does not know whether this folder is in the list. Repair the file, then try again.".into());
        }
        added.retain(|known| known != folder);
        if config.is_none_or(|config| config.contains(folder)) && !removed.contains(folder) {
            removed.push(folder.clone());
        }
        Ok(at)
    })
}

/// `at` is the place of a folder that the page added. The caller has checked
/// that folder. The answer is whether the folder is in the list now.
pub(super) fn undo(folder: Folder, at: Option<usize>) -> Outcome<bool> {
    change(|added, removed, config| {
        let was_removed = removed.contains(&folder);
        removed.retain(|known| *known != folder);
        let is_listed = added.contains(&folder) || config.is_some_and(|config| config.contains(&folder));
        match at {
            _ if is_listed => Ok(true),
            Some(at) => {
                added.insert(at.min(added.len()), folder);
                Ok(true)
            }
            None if was_removed && config.is_none() => Ok(false),
            None => Err("Nothing to list again: this folder is not in config.yaml.".into()),
        }
    })
}

pub(super) struct Added {
    pub(super) replaced: bool,
}

pub(super) fn add(folder: Folder, covered: &[Folder]) -> Outcome<Added> {
    change(|added, removed, config| {
        let config = config.unwrap_or_default();
        let is_part = |known: &Folder| covered.contains(known);
        let parts: Vec<&Folder> = config.iter().filter(|known| is_part(known) && !removed.contains(known)).collect();
        let replaced = !parts.is_empty() || added.iter().any(is_part);
        removed.extend(parts.into_iter().cloned());
        added.retain(|known| !is_part(known));
        removed.retain(|known| *known != folder);
        if !config.contains(&folder) && !added.contains(&folder) {
            added.push(folder);
        }
        Ok(Added { replaced })
    })
}

pub(super) const OUTSIDE_HOME: &str = "The page lists only folders in your home folder. For another one, write its path in config.yaml.";

pub(super) fn refuse_outside_home(folder: &Path) -> Outcome<()> {
    let home = home_folder().ok_or(OUTSIDE_HOME)?;
    let below = folder.strip_prefix(&home).map_err(|_| OUTSIDE_HOME)?;
    let real_home = fs::canonicalize(&home).map_err(|e| failed("read", &home, &e))?;
    let real = fs::canonicalize(folder).map_err(|e| failed("read", folder, &e))?;
    if real == real_home.join(below) {
        return Ok(());
    }
    let has_link = folder.ancestors().take(below.iter().count()).any(Path::is_symlink);
    Err(if has_link {
        format!("{} is a link to {}. To list it, write its path in config.yaml.", folder.display(), real.display())
    } else {
        format!("The name of this folder is written in another way: {}. Choose it by that name.", real.display())
    })
}

/// A folder that is gone can come back behind a link, so the folder above it
/// has to be a real one.
pub(super) fn refuse_way_out_of_home(folder: &Path) -> Outcome<()> {
    let nearest = folder.ancestors().find(|above| above.symlink_metadata().is_ok()).unwrap_or(folder);
    refuse_outside_home(nearest)
}

pub(super) fn home_folder() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from).filter(|home| home.is_absolute())
}

pub(super) fn read() -> Folders {
    let mut unread = Vec::new();
    let config = Config::folders().unwrap_or_else(|error| {
        let (path, message) = (Config::global_path(), error.message());
        let why = message.strip_prefix(&format!("{}: ", path.display())).unwrap_or(&message).to_string();
        unread.push(Unread { file: path.file_name().unwrap_or_default().to_string_lossy().into_owned(), why });
        Vec::new()
    });
    let ReadSaved { saved, damage } = read_saved();
    unread.extend(damage.map(|why| Unread { file: SAVED.into(), why }));
    let (listed, stopped) = merge(config, saved);
    Folders { listed, stopped, unread }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(text: &str) -> DocumentFolder {
        parse_folder(text).unwrap()
    }

    #[test]
    fn a_folder_of_the_config_needs_to_know_that_nobody_took_it_off() {
        let config = || vec![folder("/shop/notes"), folder("/shop/**/docs")];
        let saved = |added: &[&str], removed: Option<&[&str]>| Saved {
            added: added.iter().map(|text| folder(text)).collect(),
            removed: removed.map(|removed| removed.iter().map(|text| folder(text)).collect()),
        };
        let from = |is_from_config: bool, text: &str| Listed { folder: folder(text), is_from_config };
        assert_eq!(merge(config(), saved(&["/shop/notes", "/till"], Some(&[]))).0, [from(true, "/shop/notes"), from(true, "/shop/**/docs"), from(false, "/till")]);
        assert_eq!(merge(config(), saved(&[], Some(&["/shop", "/shop/notes/"]))), (vec![from(true, "/shop/**/docs")], vec![folder("/shop/notes")]));
        assert_eq!(merge(config(), saved(&["/till"], None)), (vec![from(false, "/till")], vec![]));
    }

    #[test]
    fn a_part_that_cannot_be_read_is_damage() {
        let whole = parse(r#"{"added": ["/till"], "removed": ["/shop/**/docs"]}"#);
        assert_eq!((whole.saved, whole.damage), (Saved { added: vec![folder("/till")], removed: Some(vec![folder("/shop/**/docs")]) }, None));
        let half = parse(r#"{"added": ["/till", "till", null], "removed": ["/shop", "shop"]}"#);
        assert_eq!(half.saved, Saved { added: vec![folder("/till")], removed: None });
        assert!(half.damage.is_some());
    }
}
