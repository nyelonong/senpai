//! `senpai skill install|check|remove`: puts the `senpai` agent skill where
//! each coding agent looks for skills. Agents that follow links get a link to
//! the skill in the checkout senpai was built from, or, for a downloaded or
//! `cargo install --git` binary, to the copy built into the binary, which
//! `install` writes into senpai's home; Gemini, which does not follow links,
//! gets a marked copy.
//! Nothing is created for an agent that is not installed, and nothing senpai
//! cannot prove it put there is ever replaced or removed.

use std::path::{Path, PathBuf};

use crate::json::{Object, Value};
use crate::pystr::PyStr;

const SKILL_DIR_ENV: &str = "SENPAI_SKILL_DIR";
const BUILT_SKILL_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/skills/senpai");
const BUILT_IN_SKILL: &str = include_str!("../skills/senpai/SKILL.md");
/// `SENPAI_SKILL_DIR=built-in` uses the copy built into the binary even when the
/// checkout it was built from is still there.
const BUILT_IN_CHOICE: &str = "built-in";
/// Marks a copied skill as senpai's own. Its first line is the absolute source
/// directory; every further line is one file senpai copied, relative to the
/// copy. A copy holding anything else is not senpai's to delete.
const COPY_MARKER: &str = ".senpai-skill";
const USAGE: &str = "usage: senpai skill {install,check,remove}\n";

#[derive(Clone, Copy, PartialEq)]
enum Way {
    Link,
    Copy,
}

struct Place {
    agent: &'static str,
    /// The agent's own folder; without it the agent is taken as not installed.
    root: PathBuf,
    target: PathBuf,
    way: Way,
}

fn places(home: &Path) -> Vec<Place> {
    let place = |agent, root: &str, way| {
        let root = home.join(root);
        Place { agent, target: root.join("skills/senpai"), root, way }
    };
    vec![
        place("claude", ".claude", Way::Link),
        place("agents", ".agents", Way::Link),
        place("pi", ".pi/agent", Way::Link),
        place("codex", ".codex", Way::Link),
        place("gemini", ".gemini/config", Way::Copy),
    ]
}

/// Where the skill comes from, and whether that copy is current.
struct Source {
    dir: PathBuf,
    /// False when the built-in copy in senpai's home is missing or older than
    /// this binary's: every place then counts as stale until `install`.
    current: bool,
}

fn source(write_built_in: bool) -> Result<Source, String> {
    let chosen = std::env::var_os(SKILL_DIR_ENV).filter(|v| !v.is_empty()).map(PathBuf::from);
    let use_built_in = chosen.as_deref() == Some(Path::new(BUILT_IN_CHOICE));
    if let Some(dir) = chosen.filter(|_| !use_built_in) {
        return checked(&dir).map(|dir| Source { dir, current: true });
    }
    let built = PathBuf::from(BUILT_SKILL_DIR);
    if !use_built_in && is_senpai_skill(&built) && !in_cargo_cache(&built) {
        return checked(&built).map(|dir| Source { dir, current: true });
    }
    let home = if write_built_in { crate::inbox::ensure_home() } else { crate::inbox::home() };
    built_in(&home.map_err(|e| e.message())?.join("skills/senpai"), write_built_in)
}

fn checked(dir: &Path) -> Result<PathBuf, String> {
    let dir = std::fs::canonicalize(dir).map_err(|_| format!("no senpai skill at {}; set {SKILL_DIR_ENV}", dir.display()))?;
    if is_senpai_skill(&dir) {
        Ok(dir)
    } else {
        Err(format!("{} holds no SKILL.md named senpai", dir.display()))
    }
}

/// A checkout cargo made for `cargo install --git` can be cleaned away at any
/// time, so links never point into it.
fn in_cargo_cache(dir: &Path) -> bool {
    let text = dir.to_string_lossy();
    text.contains("/git/checkouts/") || text.contains("/registry/src/")
}

/// The skill built into this binary, kept at `dir` in senpai's home.
fn built_in(dir: &Path, write: bool) -> Result<Source, String> {
    let file = dir.join("SKILL.md");
    let current = std::fs::read_to_string(&file).is_ok_and(|text| text == BUILT_IN_SKILL);
    if write && !current {
        let failure = |e: std::io::Error| format!("unable to write {}: {e}", file.display());
        std::fs::create_dir_all(dir).map_err(failure)?;
        let staging = dir.join(format!(".SKILL.md.{}", std::process::id()));
        if let Err(error) = std::fs::write(&staging, BUILT_IN_SKILL).and_then(|()| std::fs::rename(&staging, &file)) {
            let _ = std::fs::remove_file(&staging);
            return Err(failure(error));
        }
    }
    if !write && !file.exists() {
        return Ok(Source { dir: dir.to_path_buf(), current: false });
    }
    let dir = checked(dir)?;
    Ok(Source { dir, current: current || write })
}

fn is_senpai_skill(dir: &Path) -> bool {
    std::fs::read_to_string(dir.join("SKILL.md"))
        .map(|text| text.lines().take(5).any(|line| line.trim() == "name: senpai"))
        .unwrap_or(false)
}

enum Found {
    Missing,
    OurLink(PathBuf),
    OurCopy { from: PathBuf, files: Vec<PathBuf> },
    Foreign,
}

/// Every regular file under `dir`, relative to it, without following links.
fn files_under(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let mut pending = vec![PathBuf::new()];
    while let Some(relative) = pending.pop() {
        for entry in std::fs::read_dir(dir.join(&relative))? {
            let entry = entry?;
            let kind = entry.file_type()?;
            let path = relative.join(entry.file_name());
            if kind.is_dir() {
                pending.push(path);
            } else {
                out.push(path);
            }
        }
    }
    out.sort();
    Ok(out)
}

/// A copy is senpai's only when its marker names an absolute source, it holds a
/// skill named senpai, and it holds exactly the files the marker lists.
fn our_copy(target: &Path) -> Option<(PathBuf, Vec<PathBuf>)> {
    let marker = std::fs::read_to_string(target.join(COPY_MARKER)).ok()?;
    let mut lines = marker.lines();
    let from = PathBuf::from(lines.next()?.trim());
    let mut listed: Vec<PathBuf> = lines.filter(|l| !l.is_empty()).map(PathBuf::from).collect();
    if !from.is_absolute() || !is_senpai_skill(target) || listed.iter().any(|p| p.is_absolute()) {
        return None;
    }
    listed.push(PathBuf::from(COPY_MARKER));
    listed.sort();
    (files_under(target).ok()? == listed).then_some((from, listed))
}

fn inspect(place: &Place) -> Found {
    let target = &place.target;
    match std::fs::symlink_metadata(target) {
        Err(_) => Found::Missing,
        Ok(meta) if meta.file_type().is_symlink() => match std::fs::read_link(target) {
            // A link to a senpai skill is ours, and so is a dangling link to a
            // moved checkout's skills/senpai; replacing a link never touches
            // what it points at.
            Ok(points_at) if is_senpai_skill(target) || (!target.exists() && points_at.ends_with("skills/senpai")) => {
                Found::OurLink(points_at)
            }
            _ => Found::Foreign,
        },
        Ok(meta) if meta.is_dir() && place.way == Way::Copy => match our_copy(target) {
            Some((from, files)) => Found::OurCopy { from, files },
            None => Found::Foreign,
        },
        Ok(_) => Found::Foreign,
    }
}

fn same_contents(source: &Path, target: &Path) -> bool {
    files_under(source).is_ok_and(|files| {
        files.iter().all(|f| std::fs::read(source.join(f)).ok() == std::fs::read(target.join(f)).ok())
    })
}

/// The copy's recorded files are exactly the source's files today.
fn same_files(source: &Path, copied: &[PathBuf]) -> bool {
    let mut expected: Vec<PathBuf> = files_under(source).unwrap_or_default();
    expected.push(PathBuf::from(COPY_MARKER));
    expected.sort();
    expected == copied
}

/// `linked`, `stale`, `missing`, `foreign` or `skipped` (agent not installed).
fn state(place: &Place, source: &Path, current: bool) -> &'static str {
    if !place.root.is_dir() {
        return "skipped";
    }
    if !current && !matches!(inspect(place), Found::Missing | Found::Foreign) {
        return "stale";
    }
    match inspect(place) {
        Found::Missing => "missing",
        Found::Foreign => "foreign",
        Found::OurLink(points_at) if points_at == source => "linked",
        Found::OurCopy { from, files } if from == source && same_files(source, &files) && same_contents(source, &place.target) => {
            "linked"
        }
        _ => "stale",
    }
}

/// Removes senpai's own link, or the files of its own copy one by one, then
/// the folders they leave empty.
fn remove_ours(place: &Place) -> std::io::Result<()> {
    match inspect(place) {
        Found::OurLink(_) => std::fs::remove_file(&place.target),
        Found::OurCopy { files, .. } => {
            for file in &files {
                std::fs::remove_file(place.target.join(file))?;
            }
            let mut dirs: Vec<PathBuf> = files.iter().filter_map(|f| f.parent().map(Path::to_path_buf)).collect();
            dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
            for dir in dirs.into_iter().filter(|d| !d.as_os_str().is_empty()) {
                let _ = std::fs::remove_dir(place.target.join(dir));
            }
            std::fs::remove_dir(&place.target)
        }
        Found::Missing | Found::Foreign => Ok(()),
    }
}

/// Copies the skill's files (not links) into a temporary sibling, marks it,
/// and moves it into place, so a failed copy never leaves a half-made skill.
fn place_copy(source: &Path, target: &Path) -> std::io::Result<()> {
    let parent = target.parent().expect("a skills folder");
    let staging = parent.join(format!(".senpai-skill-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&staging);
    let files = files_under(source)?;
    let result = (|| {
        for file in &files {
            let from = source.join(file);
            if !std::fs::symlink_metadata(&from)?.is_file() {
                continue;
            }
            let to = staging.join(file);
            std::fs::create_dir_all(to.parent().expect("a parent"))?;
            std::fs::copy(&from, &to)?;
        }
        let copied = files_under(&staging)?;
        let mut marker = format!("{}\n", source.display());
        for file in copied {
            marker.push_str(&format!("{}\n", file.display()));
        }
        std::fs::write(staging.join(COPY_MARKER), marker)?;
        std::fs::rename(&staging, target)
    })();
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    result
}

/// Removes staging folders an interrupted copy left beside the target, but
/// only ones that are provably senpai's own copies.
fn remove_leftover_staging(target: &Path) {
    let Some(parent) = target.parent() else { return };
    let Ok(entries) = std::fs::read_dir(parent) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
        if !name.starts_with(".senpai-skill-") || !is_dir {
            continue;
        }
        if let Some((_, files)) = our_copy(&entry.path()) {
            for file in &files {
                let _ = std::fs::remove_file(entry.path().join(file));
            }
            let mut dirs: Vec<PathBuf> = files.iter().filter_map(|f| f.parent().map(Path::to_path_buf)).collect();
            dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
            for dir in dirs.into_iter().filter(|d| !d.as_os_str().is_empty()) {
                let _ = std::fs::remove_dir(entry.path().join(dir));
            }
            let _ = std::fs::remove_dir(entry.path());
        }
    }
}

fn install(place: &Place, source: &Path) -> std::io::Result<()> {
    if place.way == Way::Copy {
        remove_leftover_staging(&place.target);
    }
    remove_ours(place)?;
    std::fs::create_dir_all(place.target.parent().expect("a skills folder"))?;
    match place.way {
        Way::Link => std::os::unix::fs::symlink(source, &place.target),
        Way::Copy => place_copy(source, &place.target),
    }
}

pub(crate) struct Outcome {
    pub skill: String,
    pub places: Value,
    pub complete: bool,
    pub failed: bool,
}

fn check_not_self(source: &Path, places: &[Place]) -> Result<(), String> {
    for place in places {
        let target = std::fs::canonicalize(&place.target).unwrap_or_else(|_| place.target.clone());
        if source.starts_with(&target) && !std::fs::symlink_metadata(&place.target).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(format!("the skill source {} is the {} copy itself", source.display(), place.agent));
        }
    }
    Ok(())
}

pub(crate) fn check_source(action: &str, home: &Path) -> Result<(), String> {
    let Source { dir: source, .. } = source(false)?;
    if action != "remove" {
        let places = places(home);
        check_not_self(&source, &places)?;
    }
    Ok(())
}

pub(crate) fn run(action: &str, home: &Path) -> Result<Outcome, String> {
    let Source { dir: source, current } = source(action == "install")?;
    let places = places(home);
    check_not_self(&source, &places)?;
    let mut rows = Vec::new();
    let (mut complete, mut failed) = (true, false);
    for place in &places {
        let before = state(place, &source, current);
        let outcome = match (action, before) {
            ("install", "missing" | "stale") => install(place, &source).map(|()| state(place, &source, current)),
            ("remove", "linked" | "stale") => remove_ours(place).map(|()| "removed"),
            (_, state) => Ok(state),
        };
        let after = match outcome {
            Ok(after) => after,
            Err(error) => {
                eprintln!("senpai skill: {}: {error}", place.target.display());
                failed = true;
                "error"
            }
        };
        complete &= match action {
            "remove" => !matches!(after, "linked" | "stale" | "error"),
            _ => matches!(after, "linked" | "skipped"),
        };
        rows.push(Value::Object(
            Object::new()
                .with("agent", place.agent)
                .with("path", PyStr::from(place.target.to_string_lossy().into_owned()))
                .with("state", after),
        ));
    }
    Ok(Outcome {
        skill: source.to_string_lossy().into_owned(),
        places: Value::Array(rows),
        complete,
        failed,
    })
}

/// `senpai skill install|check|remove`. Exit 0 when every installed agent has
/// the current skill (or, for `remove`, when senpai's own copies are gone);
/// 1 when something is stale, missing or blocked by a foreign file; 2 on error.
pub fn main(argv: &[PyStr]) -> i32 {
    let action = match argv.iter().map(PyStr::display).collect::<Vec<_>>().as_slice() {
        [a] if a == "-h" || a == "--help" => {
            print!("{USAGE}\nInstall, check or remove the senpai agent skill for each coding agent.\n");
            return crate::EXIT_OK;
        }
        [a] if matches!(a.as_str(), "install" | "check" | "remove") => a.clone(),
        _ => {
            eprintln!("{USAGE}senpai skill: error: choose install, check or remove");
            return crate::EXIT_ERROR;
        }
    };
    let Some(home) = std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from) else {
        eprintln!("senpai skill: HOME is not set");
        return crate::EXIT_ERROR;
    };
    let outcome = match run(&action, &home) {
        Ok(outcome) => outcome,
        Err(message) => {
            eprintln!("senpai skill: {message}");
            return crate::EXIT_ERROR;
        }
    };
    let out = Object::new()
        .with("skill", PyStr::from(outcome.skill))
        .with("places", outcome.places);
    println!("{}", crate::json::dumps(&Value::Object(out), crate::json::DEFAULT));
    if outcome.failed {
        crate::EXIT_ERROR
    } else if outcome.complete {
        crate::EXIT_OK
    } else {
        crate::EXIT_NOT_APPROVED
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("senpai-skill-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn built_in_skill_is_written_once_and_checked_after() {
        let dir = scratch("built-in").join("skills/senpai");
        let before = built_in(&dir, false).expect("check without a copy");
        assert!(!before.current);
        assert!(!dir.exists(), "check never writes");

        let installed = built_in(&dir, true).expect("install");
        assert!(installed.current);
        assert_eq!(std::fs::read_to_string(dir.join("SKILL.md")).unwrap(), BUILT_IN_SKILL);

        std::fs::write(dir.join("SKILL.md"), "---\nname: senpai\n---\nolder\n").unwrap();
        assert!(!built_in(&dir, false).expect("check an older copy").current);
        assert!(built_in(&dir, true).expect("reinstall").current);
        assert_eq!(std::fs::read_to_string(dir.join("SKILL.md")).unwrap(), BUILT_IN_SKILL);
        let _ = std::fs::remove_dir_all(dir.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn cargo_checkouts_are_not_link_targets() {
        assert!(in_cargo_cache(Path::new("/Users/a/.cargo/git/checkouts/senpai-1/abc/skills/senpai")));
        assert!(!in_cargo_cache(Path::new("/Users/a/Projects/senpai/skills/senpai")));
    }

    #[test]
    fn the_built_in_skill_is_named_senpai() {
        assert!(BUILT_IN_SKILL.lines().take(5).any(|line| line.trim() == "name: senpai"));
    }
}
