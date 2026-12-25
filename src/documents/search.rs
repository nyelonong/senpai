use std::borrow::Cow;
use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::{find, home_names, in_parts, is_only_in_cloud, open_real, title_in, Found, Listed};
use crate::html::Visitor;
use crate::json::{Object, Value};
use crate::keys;
use crate::work_page::{seconds_since_1970, MAX_TEXT_BYTES};

const MIN_CHARS: usize = 2;
const MAX_HITS: usize = 50;
const EXCERPT_BEFORE: usize = 16;
const EXCERPT_CHARS: usize = 90;

static ONE_SEARCH_AT_A_TIME: Mutex<()> = Mutex::new(());

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Place {
    Title = 0,
    Heading = 1,
    Text = 2,
}

fn lower_in_place(text: &str, is_ascii_enough: bool) -> String {
    if is_ascii_enough || text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    text.chars()
        .map(|letter| {
            let mut lower = letter.to_lowercase();
            match (lower.next(), lower.next()) {
                (Some(low), None) if low.len_utf8() == letter.len_utf8() => low,
                _ => letter,
            }
        })
        .collect()
}

fn headings(text: &str) -> String {
    let mut fence = None;
    let mut found = String::new();
    for line in text.lines() {
        let start = line.trim_start();
        let mark = ["```", "~~~"].into_iter().find(|mark| start.starts_with(mark));
        match (fence, mark) {
            (None, Some(mark)) => fence = Some(mark),
            (Some(open), Some(mark)) if open == mark => fence = None,
            (None, None) if start.trim_start_matches('#').starts_with(' ') && start.starts_with('#') => {
                found.push_str(line);
                found.push('\n');
            }
            _ => {}
        }
    }
    found
}

fn plain(text: &str) -> String {
    let text: String = text.chars().filter(|c| !matches!(c, '`' | '*')).collect();
    let words: Vec<&str> = text.split_whitespace().filter(|word| !word.chars().all(|c| matches!(c, '#' | '>' | '|' | '-'))).collect();
    words.join(" ")
}

fn excerpt(text: &str, at: usize) -> String {
    let start = text[..at].rfind('\n').map_or(0, |end| end + 1);
    let end = text[at..].find('\n').map_or(text.len(), |end| at + end);
    let mut before = plain(&text[start..at]);
    let ends_between_words = text[start..at].trim_end_matches(['*', '`']).ends_with(char::is_whitespace);
    if before.chars().count() > EXCERPT_BEFORE {
        let kept: String = before.chars().skip(before.chars().count() - EXCERPT_BEFORE).collect();
        before = format!("…{}", kept.split_once(' ').map_or(kept.as_str(), |(_, rest)| rest));
    }
    if ends_between_words && !before.is_empty() {
        before.push(' ');
    }
    let after = plain(&text[at..end]);
    let room = EXCERPT_CHARS.saturating_sub(before.chars().count());
    match after.char_indices().nth(room) {
        None => before + &after,
        Some((cut, _)) => {
            let kept = &after[..cut];
            before + kept.rsplit_once(' ').map_or(kept, |(kept, _)| kept) + "…"
        }
    }
}

struct Hit {
    place: Place,
    changed: u64,
    path: PathBuf,
    home: PathBuf,
    title: Option<String>,
    excerpt: Option<String>,
}

struct Match {
    place: Place,
    excerpt_at: Option<usize>,
}

struct Query {
    words: Vec<String>,
    is_ascii: bool,
}

impl Query {
    fn new(asked: &str) -> Option<Self> {
        let is_ascii = asked.is_ascii();
        let words: Vec<String> = asked.split_whitespace().map(|word| lower_in_place(word, is_ascii)).collect();
        (asked.trim().chars().count() >= MIN_CHARS).then_some(Self { words, is_ascii })
    }

    fn find_in(&self, name: &str, text: &str) -> Option<Match> {
        let folded = lower_in_place(text, self.is_ascii);
        let name = lower_in_place(name, self.is_ascii);
        if !self.words.iter().all(|word| folded.contains(word) || name.contains(word)) {
            return None;
        }
        let title = lower_in_place(&title_in(text).unwrap_or_default(), self.is_ascii);
        let missing: Vec<&String> = self.words.iter().filter(|word| !name.contains(*word) && !title.contains(*word)).collect();
        if missing.is_empty() {
            return Some(Match { place: Place::Title, excerpt_at: None });
        }
        let headings = headings(&folded);
        if missing.iter().all(|word| headings.contains(*word)) {
            let line = headings.lines().find(|line| line.contains(missing[0]));
            let at = line.and_then(|line| Some(folded.find(line)? + line.find(missing[0])?));
            return Some(Match { place: Place::Heading, excerpt_at: at });
        }
        let only_in_text = missing.iter().find(|word| !headings.contains(**word));
        Some(Match { place: Place::Text, excerpt_at: only_in_text.and_then(|word| folded.find(*word)) })
    }
}

enum Looked {
    Hit(Hit),
    Without,
    Unsearched,
}

fn look_at(query: &Query, path: &Path, home: &Path, visitor: Visitor, bytes: &mut Vec<u8>) -> Looked {
    let Some((file, about)) = open_real(path) else { return Looked::Without };
    // The first read of a file that is only in iCloud downloads all of it.
    let is_in_cloud = is_only_in_cloud(&about);
    bytes.clear();
    if !is_in_cloud && (about.len() > MAX_TEXT_BYTES || file.take(MAX_TEXT_BYTES + 1).read_to_end(bytes).is_err()) {
        return Looked::Unsearched;
    }
    if bytes.len() as u64 > MAX_TEXT_BYTES {
        return Looked::Unsearched;
    }
    let text: Cow<str> = String::from_utf8_lossy(bytes);
    let name = path.file_name().map(|name| name.to_string_lossy()).unwrap_or_default();
    let Some(Match { place, excerpt_at }) = query.find_in(&name, &text) else {
        return if is_in_cloud { Looked::Unsearched } else { Looked::Without };
    };
    if visitor != Visitor::Computer && keys::has_key(&text) {
        return Looked::Without;
    }
    let excerpt = excerpt_at.map(|at| excerpt(&text, at));
    let changed = seconds_since_1970(&about).unwrap_or(0);
    Looked::Hit(Hit { place, changed, path: path.to_path_buf(), home: home.to_path_buf(), title: title_in(&text), excerpt })
}

pub(crate) fn search(asked: &str, visitor: Visitor) -> Object {
    let _one = ONE_SEARCH_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let found = find();
    let (problems, Found { files, .. }) = (found.problems(), found);
    let looked = Query::new(asked).map(|query| {
        in_parts(&files, |part| {
            let mut bytes = Vec::new();
            part.iter().map(|Listed { path, home, .. }| look_at(&query, path, home, visitor, &mut bytes)).collect()
        })
    });
    let (mut hits, mut unsearched) = (Vec::new(), 0usize);
    for looked in looked.unwrap_or_default() {
        match looked {
            Looked::Hit(hit) => hits.push(hit),
            Looked::Unsearched => unsearched += 1,
            Looked::Without => {}
        }
    }
    hits.sort_by(|a, b| a.place.cmp(&b.place).then_with(|| b.changed.cmp(&a.changed)).then_with(|| a.path.cmp(&b.path)));
    let homes: BTreeSet<&Path> = files.iter().map(|file| file.home.as_path()).collect();
    let names = home_names(&homes);
    let text_or_null = |text: &Option<String>| text.as_deref().map_or(Value::Null, Value::from);
    let shown = hits.iter().take(MAX_HITS).map(|hit| {
        let name = hit.path.strip_prefix(&hit.home).unwrap_or(&hit.path);
        Value::Object(
            Object::new()
                .with("path", hit.path.to_string_lossy().as_ref())
                .with("folder", names[hit.home.as_path()].as_str())
                .with("name", name.to_string_lossy().as_ref())
                .with("title", text_or_null(&hit.title))
                .with("changed", Value::Int(hit.changed.into()))
                .with("text", text_or_null(&hit.excerpt)),
        )
    });
    Object::new()
        .with("hits", shown.collect::<Vec<_>>())
        .with("total", hits.len())
        .with("unsearched", unsearched)
        .with("problems", problems)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lower_case_keeps_each_place() {
        let text = "İSTANBUL Kelvin CAFÉ";
        for is_ascii in [true, false] {
            let folded = lower_in_place(text, is_ascii);
            assert_eq!(folded.len(), text.len(), "{folded}");
            assert_eq!(folded.find("caf"), text.find("CAF"));
        }
        assert!(lower_in_place(text, false).ends_with("café"));
    }

    #[test]
    fn an_excerpt_is_a_part_of_one_line() {
        for (text, word, shown) in [
            ("# Cups\n\n- the **red** `cup`\nmore", "cup`", "the red cup"),
            ("## Cups", "Cups", "Cups"),
            ("| a | cup |", "cup", "a cup"),
            ("teacup", "cup", "teacup"),
            ("The **status** of it", "status", "The status of it"),
            ("a *cup* b", "cup", "a cup b"),
        ] {
            assert_eq!(excerpt(text, text.rfind(word).unwrap()), shown, "{text}");
        }
    }
}
