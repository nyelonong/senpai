use std::collections::BTreeMap;
use std::path::Path;
use std::sync::LazyLock;

use fancy_regex::Regex;

use crate::git::{self, SystemGit};
use crate::html::HUNK_HEADER;
use crate::lint::Findings;
use crate::os;
use crate::work::Outcome;

type Markers = &'static [&'static str];

const SLASH: Markers = &["//", "/*"];
const HASH: Markers = &["#"];
const DASH: Markers = &["--"];
const STYLE: Markers = &["/*"];
const MARKUP: Markers = &["<!--"];
const COMPONENT: Markers = &["<!--", "//", "/*"];

static ALLOWED: LazyLock<Regex> = LazyLock::new(|| {
    compile(concat!(
        r"^//go:|^//\s*\+build|nolint|#\s*noqa|#\s*type:\s*ignore|eslint-|@ts-|prettier-ignore|biome-ignore|istanbul ignore",
        r"|#\s*(pylint|mypy|shellcheck|pragma):|SPDX-License-Identifier|Copyright|https?://|^#!"
    ))
});
static GO_EXPORTED: LazyLock<Regex> = LazyLock::new(|| compile(r"^(func\s+(\([^)]*\)\s*)?|type\s+|var\s+|const\s+)[A-Z]"));
static ZONE_TAG: LazyLock<Regex> = LazyLock::new(|| compile(r"(?i)<(/?)(script|style)\b[^>]*>"));

fn compile(pattern: &str) -> Regex {
    Regex::new(pattern).expect("comment pattern")
}

fn matches(pattern: &Regex, text: &str) -> bool {
    pattern.is_match(text).unwrap_or(false)
}

fn markers_of_kind(kind: &str) -> Option<Markers> {
    Some(match kind {
        "go" | "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "c" | "h" | "cc" | "cpp" | "rs" | "java" | "kt" | "swift" | "scss" | "proto" => SLASH,
        "py" | "sh" | "bash" | "zsh" | "rb" | "yml" | "yaml" | "toml" | "tf" | "mk" | "Makefile" | "Dockerfile" => HASH,
        "sql" | "lua" => DASH,
        "css" => STYLE,
        "html" | "xml" | "svg" => MARKUP,
        "vue" | "svelte" => COMPONENT,
        _ => return None,
    })
}

fn markers_of(path: &str) -> Option<Markers> {
    let path = Path::new(path);
    let kind = |part: Option<&std::ffi::OsStr>| part.and_then(|text| text.to_str()).and_then(markers_of_kind);
    kind(path.file_name()).or_else(|| kind(path.extension()))
}

fn opens_char_literal(text: &str) -> bool {
    let mut characters = text.chars().skip(1);
    characters.next() == Some('\\') || characters.next() == Some('\'')
}

fn comment_in(line: &str, markers: Markers, has_lifetimes: bool) -> Option<&str> {
    if markers == MARKUP {
        return line.find("<!--").map(|start| line[start..].trim());
    }
    let mut quote = None;
    let mut characters = line.char_indices();
    while let Some((at, c)) = characters.next() {
        match quote {
            Some(_) if c == '\\' => {
                characters.next();
            }
            Some(open) => quote = quote.filter(|_| c != open),
            None if c == '\'' && has_lifetimes && !opens_char_literal(&line[at..]) => {}
            None if "\"'`".contains(c) => quote = Some(c),
            None => {
                let starts_word = line[..at].chars().next_back().is_none_or(char::is_whitespace);
                if markers.iter().any(|marker| line[at..].starts_with(marker) && (*marker != "#" || starts_word)) {
                    return Some(line[at..].trim());
                }
            }
        }
    }
    None
}

fn markers_by_zone(lines: &[&str]) -> Vec<Markers> {
    let mut zone = MARKUP;
    let mut markers = Vec::with_capacity(lines.len());
    for line in lines {
        markers.push(zone);
        for tag in ZONE_TAG.captures_iter(line).flatten() {
            let part = |group| tag.get(group).map_or("", |found| found.as_str());
            zone = match (part(1), part(2).to_ascii_lowercase().as_str()) {
                ("/", _) => MARKUP,
                (_, "script") => SLASH,
                _ => STYLE,
            };
        }
    }
    markers
}

fn is_doc_of_exported_go_name(lines: &[&str], index: usize) -> bool {
    let is_comment = |line: &&str| line.trim_start().starts_with("//");
    is_comment(&lines[index]) && lines[index..].iter().find(|line| !is_comment(line)).is_some_and(|line| matches(&GO_EXPORTED, line))
}

fn added_in_diff(diff: &str) -> BTreeMap<String, Vec<usize>> {
    let mut added: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut path = None;
    let (mut old_left, mut new_left, mut number) = (0, 0, 0);
    for line in diff.split('\n') {
        // Inside a hunk only the counts of its header tell where it ends: an added line can look like a header.
        if old_left > 0 || new_left > 0 {
            match line.as_bytes().first() {
                Some(b'+') => {
                    if let Some(path) = &path {
                        added.entry(String::clone(path)).or_default().push(number);
                    }
                    number += 1;
                    new_left -= 1;
                }
                Some(b'-') => old_left -= 1,
                // With diff.suppressBlankEmpty an empty line of context has no space.
                Some(b' ') | None => {
                    number += 1;
                    new_left -= 1;
                    old_left -= 1;
                }
                _ => {}
            }
        } else if let Some(name) = line.strip_prefix("+++ ") {
            path = name.strip_prefix("b/").map(|name| name.strip_suffix('\t').unwrap_or(name).to_string());
        } else if let Ok(Some(header)) = HUNK_HEADER.captures(line) {
            let count = |group| header.get(group).map_or(1, |found| found.as_str().parse().unwrap_or(0));
            (old_left, number, new_left) = (count(2), count(3) as usize, count(4));
        }
    }
    added
}

pub(crate) fn find(base: &str, with_doc: bool) -> Outcome<Findings> {
    let git = |root: &[u8], args: &[&str]| git::run(&SystemGit, root, args).map_err(|e| e.message());
    let text = |bytes: Vec<u8>| String::from_utf8_lossy(&bytes).into_owned();
    let top = git(b".", &["rev-parse", "--show-toplevel"])?;
    let root = top.strip_suffix(b"\n").unwrap_or(&top);
    let merge_base = text(git(root, &["merge-base", base, "HEAD"])?);
    let diff = git(
        root,
        &[
            "-c", "core.quotePath=false", "diff", "-U0", "--no-color", "--no-ext-diff", "--no-textconv",
            "--src-prefix=a/", "--dst-prefix=b/", merge_base.trim(), "--",
        ],
    )?;
    let mut added: BTreeMap<String, Option<Vec<usize>>> = added_in_diff(&text(diff)).into_iter().map(|(path, lines)| (path, Some(lines))).collect();
    let untracked = text(git(root, &["ls-files", "--others", "--exclude-standard", "-z"])?);
    added.extend(untracked.split('\0').filter(|path| !path.is_empty()).map(|path| (path.to_string(), None)));

    let mut found = Vec::new();
    for (path, numbers) in &added {
        let Some(markers) = markers_of(path) else { continue };
        let Ok(content) = std::fs::read(os::os_path(root).join(path)) else { continue };
        let content = text(content);
        let lines: Vec<&str> = content.lines().collect();
        let zones = if markers == MARKUP { markers_by_zone(&lines) } else { vec![markers; lines.len()] };
        let indexes: Vec<usize> = match numbers {
            Some(numbers) => numbers.iter().map(|number| number - 1).filter(|index| *index < lines.len()).collect(),
            None => (0..lines.len()).collect(),
        };
        for index in indexes {
            let Some(comment) = comment_in(lines[index], zones[index], path.ends_with(".rs")) else { continue };
            let is_go_doc = || !with_doc && path.ends_with(".go") && is_doc_of_exported_go_name(&lines, index);
            if !matches(&ALLOWED, comment) && !is_go_doc() {
                found.push(format!("{path}:{}: {comment}", index + 1));
            }
        }
    }
    let advice = format!(
        "senpai lint comments: {} new comments; remove each one that tells what the code does, or name the constraint it states",
        found.len()
    );
    Ok(Findings { lines: found, advice })
}
