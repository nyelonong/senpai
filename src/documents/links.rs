use std::collections::HashMap;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};

use super::images::{self, is_image};
use super::{folders, homes_with, open_address, open_listed, walk_for, Folders, Opened};
use crate::html;
use crate::json::Object;
use crate::work_page::{is_markdown, Refusal};

const MAX_TARGETS: usize = 200;

fn can_be_target(name: &str) -> bool {
    is_markdown(name) || is_image(name)
}

struct File {
    path: PathBuf,
    lower_name: String,
}

struct Vault {
    files: Vec<File>,
    by_last_name: HashMap<String, Vec<usize>>,
    folder_of_note: String,
}

fn last_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn above(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(above, _)| above)
}

fn is_below(name: &str, folder: &str) -> bool {
    folder.is_empty() || name.strip_prefix(folder).is_some_and(|rest| rest.starts_with('/'))
}

impl Vault {
    fn new(home: &Path, note: &Path, paths: impl IntoIterator<Item = PathBuf>) -> Self {
        let name_of = |path: &Path| Some(path.strip_prefix(home).ok()?.to_str()?.to_lowercase());
        let files: Vec<File> = paths.into_iter().filter_map(|path| Some(File { lower_name: name_of(&path)?, path })).collect();
        let mut by_last_name: HashMap<String, Vec<usize>> = HashMap::new();
        for (at, file) in files.iter().enumerate() {
            by_last_name.entry(last_name(&file.lower_name).to_string()).or_default().push(at);
        }
        Self { files, by_last_name, folder_of_note: above(&name_of(note).unwrap_or_default()).to_string() }
    }

    fn of_outermost_folder(folders: &Folders, note: &Path) -> Option<Self> {
        let (home, below) = homes_with(&folders.listed, note).min_by_key(|(home, _)| home.iter().count())?;
        let top: PathBuf = home.iter().chain(below).collect();
        let mut paths = Vec::new();
        let walked = walk_for(can_be_target, &top, None, |folder, seen| {
            paths.extend(seen.files.iter().map(|name| folder.join(name)));
            ControlFlow::Continue(())
        });
        walked.ok().map(|()| Self::new(&home, note, paths))
    }

    /// The order of Obsidian: the path from the listed folder, then a file below
    /// the folder of the note, then any other, and the shortest path first.
    fn find(&self, asked: &str) -> Option<&Path> {
        let asked = asked.trim().to_lowercase();
        let with_ending = [Some(asked.clone()).filter(|name| last_name(name).contains('.')), Some(format!("{asked}.md"))];
        let (wanted, same_name) = with_ending.into_iter().flatten().find_map(|name| Some((self.seen_from_note(&name), self.by_last_name.get(last_name(&name))?)))?;
        let files = || same_name.iter().map(|&at| &self.files[at]);
        let whole = wanted.trim_start_matches('/');
        let exact = files().find(|file| file.lower_name == whole);
        if exact.is_some() || wanted.starts_with('/') {
            return exact.map(|file| file.path.as_path());
        }
        let nearest = files()
            .filter(|file| file.lower_name.strip_suffix(whole).is_some_and(|above| above.is_empty() || above.ends_with('/')))
            .min_by_key(|file| (!is_below(&file.lower_name, &self.folder_of_note), file.lower_name.len(), &file.lower_name));
        nearest.map(|file| file.path.as_path())
    }

    fn seen_from_note(&self, asked: &str) -> String {
        if !asked.starts_with("./") && !asked.starts_with("../") {
            return asked.to_string();
        }
        let (mut folder, mut rest) = (self.folder_of_note.as_str(), asked);
        loop {
            if let Some(next) = rest.strip_prefix("./") {
                rest = next;
            } else if let Some(next) = rest.strip_prefix("../") {
                (folder, rest) = (above(folder), next);
            } else {
                return format!("/{folder}/{rest}").replace("//", "/");
            }
        }
    }
}

fn about(opened: Opened) -> Object {
    match opened.path.to_str() {
        Some(path) if is_markdown(path) => Object::new().with("path", path),
        _ => images::about(opened),
    }
}

/// A target that is missing and one that is outside the listed folders are both
/// left out, so nobody learns which files are there.
pub(crate) fn find(parts: &[&str], query: &str) -> Result<Object, Refusal> {
    let folders = folders::read();
    let note = open_address(&folders, parts, is_markdown)?.path;
    if html::query_values(query, "path").chain(html::query_values(query, "note")).nth(MAX_TARGETS).is_some() {
        return Err((400, format!("Ask for at most {MAX_TARGETS} links at a time.")));
    }
    let open = |path: &Path| open_listed(&folders, path, can_be_target).map(about);
    let (mut paths, mut notes) = (Object::new(), Object::new());
    for asked in html::query_values(query, "path") {
        let target = note.with_file_name("").join(html::percent_decode(&asked));
        if let Some(found) = open(&target) {
            paths.insert(asked, found.into());
        }
    }
    let mut vault = None;
    for asked in html::query_values(query, "note") {
        let vault = vault.get_or_insert_with(|| Vault::of_outermost_folder(&folders, &note));
        if let Some(found) = vault.as_ref().and_then(|vault| open(vault.find(&asked)?)) {
            notes.insert(asked, found.into());
        }
    }
    Ok(Object::new().with("paths", paths).with("notes", notes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(note: &str, names: &[&str], asked: &str) -> Option<String> {
        let home = Path::new("/home/ada/notes");
        let vault = Vault::new(home, &home.join(note), names.iter().map(|name| home.join(name)));
        Some(vault.find(asked)?.strip_prefix(home).unwrap().to_str().unwrap().to_string())
    }

    #[test]
    fn a_note_is_found_as_obsidian_finds_it() {
        let names = ["archive/old/2023/cups.md", "shop/cups.md", "shop/buy/plan/cups.md", "till/Cups.md", "till/v1.2.md", "pics/cup.png", "pics/cup.png.md", "xshop/mugs.md", "deep/shop/mugs.md"];
        for (note, asked, expected) in [
            ("index.md", "cups", Some("shop/cups.md")),
            ("index.md", "CUPS.md", Some("shop/cups.md")),
            ("till/index.md", "cups", Some("till/Cups.md")),
            ("shop/buy/index.md", "cups", Some("shop/buy/plan/cups.md")),
            ("shop/buy/index.md", "shop/cups", Some("shop/cups.md")),
            ("shop/buy/index.md", "/shop/cups", Some("shop/cups.md")),
            ("shop/buy/index.md", "/cups", None),
            ("index.md", "2023/cups", Some("archive/old/2023/cups.md")),
            ("index.md", "shop/mugs", Some("deep/shop/mugs.md")),
            ("shop/buy/index.md", "../cups", Some("shop/cups.md")),
            ("shop/buy/index.md", "./plan/cups", Some("shop/buy/plan/cups.md")),
            ("shop/buy/index.md", "./../../till/cups", Some("till/Cups.md")),
            ("shop/index.md", "../../../till/cups", Some("till/Cups.md")),
            ("shop/index.md", "./mugs", None),
            ("index.md", "v1.2", Some("till/v1.2.md")),
            ("index.md", " cup.png ", Some("pics/cup.png")),
            ("index.md", "cup", None),
            ("index.md", "plates", None),
            ("index.md", "", None),
            ("index.md", "shop/", None),
            ("index.md", "..", None),
        ] {
            assert_eq!(found(note, &names, asked).as_deref(), expected, "{asked} in {note}");
        }
    }
}
