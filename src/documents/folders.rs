//! The folders whose documents the page lists: those of the config, with what a
//! person added and took off on the page.

use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

use crate::config::{parse_folder, Config, DocumentFolder};
use crate::json::{self, Object, Value};
use crate::work::{failed, Outcome};
use crate::inbox;

const SAVED: &str = "folders.json";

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

pub(super) struct Folders {
    pub(super) listed: Vec<DocumentFolder>,
    pub(super) unread: Vec<Unread>,
}

/// `removed` is `None` when it cannot be read. The folders of the config then
/// stay off the list, because a person can have taken any of them off.
#[derive(Default, Debug, PartialEq)]
struct Saved {
    added: Vec<DocumentFolder>,
    removed: Option<Vec<DocumentFolder>>,
}

struct ReadSaved {
    saved: Saved,
    damage: Option<String>,
}

fn saved_path() -> Outcome<PathBuf> {
    Ok(inbox::home().map_err(|e| e.message())?.join(SAVED))
}

fn parse(text: &str) -> ReadSaved {
    let value = json::loads_str(text).ok();
    let Some(lists) = value.as_ref().and_then(Value::as_object).filter(|lists| lists.has_exact_keys(&["added", "removed"])) else {
        return ReadSaved { saved: Saved::default(), damage: Some("it is damaged".into()) };
    };
    let folders = |name: &str| -> Vec<Option<DocumentFolder>> {
        let items = lists.get(name).and_then(Value::as_array).map_or(&[Value::Null][..], Vec::as_slice);
        items.iter().map(|item| parse_folder(&item.as_pystr()?.display()).ok()).collect()
    };
    let (added, removed) = (folders("added"), folders("removed"));
    let is_whole = added.iter().chain(&removed).all(Option::is_some);
    ReadSaved {
        saved: Saved { added: added.into_iter().flatten().collect(), removed: removed.into_iter().collect() },
        damage: (!is_whole).then(|| "a part of it is damaged".into()),
    }
}

fn read_saved() -> ReadSaved {
    let lost = |why: String| ReadSaved { saved: Saved::default(), damage: Some(why) };
    let path = match saved_path() {
        Ok(path) => path,
        Err(error) => return lost(error),
    };
    match fs::read(&path) {
        Ok(text) => parse(&String::from_utf8_lossy(&text)),
        Err(e) if e.kind() == ErrorKind::NotFound => ReadSaved { saved: Saved { removed: Some(Vec::new()), ..Saved::default() }, damage: None },
        Err(e) => lost(failed("read", &path, &e)),
    }
}

fn merge(config: Vec<DocumentFolder>, saved: Saved) -> Vec<DocumentFolder> {
    let from_config = config.into_iter().filter(|folder| saved.removed.as_ref().is_some_and(|removed| !removed.contains(folder)));
    let mut listed: Vec<DocumentFolder> = Vec::new();
    for folder in from_config.chain(saved.added) {
        if !listed.contains(&folder) {
            listed.push(folder);
        }
    }
    listed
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
    Folders { listed: merge(config, saved), unread }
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
        assert_eq!(merge(config(), saved(&["/shop/notes", "/till"], Some(&[]))), [folder("/shop/notes"), folder("/shop/**/docs"), folder("/till")]);
        assert_eq!(merge(config(), saved(&[], Some(&["/shop", "/shop/notes/"]))), [folder("/shop/**/docs")]);
        assert_eq!(merge(config(), saved(&["/till"], None)), [folder("/till")]);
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
