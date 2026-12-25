//! Changes one place in the text of a JSON file and leaves every other byte as
//! it is. The caller parses the text first; these functions trust that it is valid.

use std::ops::Range;

use crate::json::{self, Value};
use crate::pystr::PyStr;

pub struct Child {
    pub key: Option<String>,
    start: usize,
    pub value: Range<usize>,
}

fn skip_blanks(text: &str, at: usize) -> usize {
    at + text[at..].bytes().take_while(u8::is_ascii_whitespace).count()
}

fn value_end(text: &str, start: usize) -> usize {
    let bytes = text.as_bytes();
    let (mut at, mut depth) = (start, 0);
    while at < bytes.len() {
        match bytes[at] {
            b'"' => {
                at += 1;
                while at < bytes.len() && bytes[at] != b'"' {
                    at += if bytes[at] == b'\\' { 2 } else { 1 };
                }
            }
            b'{' | b'[' => depth += 1,
            b'}' | b']' if depth > 0 => depth -= 1,
            b'}' | b']' | b',' | b':' if depth == 0 => return at,
            byte if depth == 0 && byte.is_ascii_whitespace() => return at,
            _ => {}
        }
        at += 1;
        if depth == 0 && matches!(bytes[at - 1], b'"' | b'}' | b']') {
            return at;
        }
    }
    at
}

pub fn root(text: &str) -> Range<usize> {
    let start = skip_blanks(text, 0);
    start..value_end(text, start)
}

fn children(text: &str, parent: &Range<usize>) -> Vec<Child> {
    let mut found = Vec::new();
    let mut at = skip_blanks(text, parent.start + 1);
    while at < parent.end - 1 {
        let start = at;
        let mut key = None;
        if text[parent.clone()].starts_with('{') {
            let end = value_end(text, at);
            key = json::loads_str(&text[at..end]).ok().and_then(|key| Some(key.as_pystr()?.display()));
            at = skip_blanks(text, skip_blanks(text, end) + 1);
        }
        let value = at..value_end(text, at);
        at = skip_blanks(text, value.end);
        found.push(Child { key, start, value });
        if text[at..].starts_with(',') {
            at = skip_blanks(text, at + 1);
        }
    }
    found
}

pub fn members(text: &str, value: &Range<usize>) -> Vec<Child> {
    if text[value.clone()].starts_with('{') { children(text, value) } else { Vec::new() }
}

pub fn items(text: &str, value: &Range<usize>) -> Vec<Child> {
    if text[value.clone()].starts_with('[') { children(text, value) } else { Vec::new() }
}

pub fn remove_and_prune(text: &str, path: &[usize]) -> String {
    let mut parents = vec![root(text)];
    for index in &path[..path.len() - 1] {
        let parent = children(text, &parents[parents.len() - 1]).swap_remove(*index).value;
        parents.push(parent);
    }
    let mut level = path.len() - 1;
    while level > 0 && children(text, &parents[level]).len() == 1 {
        level -= 1;
    }
    let (siblings, index) = (children(text, &parents[level]), path[level]);
    let cut = match (index, siblings.len()) {
        (_, 1) => parents[level].start + 1..parents[level].end - 1,
        (0, _) => siblings[0].start..siblings[1].start,
        _ => siblings[index - 1].value.end..siblings[index].value.end,
    };
    format!("{}{}", &text[..cut.start], &text[cut.end..])
}

pub fn insert(text: &str, parent: &Range<usize>, key: Option<&str>, value: &Value) -> String {
    let siblings = children(text, parent);
    let key = key.map(|key| json::dumps(&Value::str(key), json::DEFAULT) + ": ").unwrap_or_default();
    let (at, before, indent, after) = match (siblings.first(), siblings.last()) {
        (Some(first), Some(last)) => {
            let blank = &text[parent.start + 1..first.start];
            (last.value.end, format!(",{}", if blank.is_empty() { " " } else { blank }), blank.rsplit_once('\n').map(|(_, indent)| indent.to_string()), String::new())
        }
        _ if text.contains('\n') => {
            let line = &text[text[..parent.start].rfind('\n').map_or(0, |at| at + 1)..];
            let outer = &line[..line.len() - line.trim_start().len()];
            let indent = format!("{outer}{}", unit(text));
            (parent.end - 1, format!("\n{indent}"), Some(indent), format!("\n{outer}"))
        }
        _ => (parent.end - 1, String::new(), None, String::new()),
    };
    let value = laid_out(value, indent.as_deref(), &unit(text));
    format!("{}{before}{key}{value}{after}{}", &text[..at], &text[at..])
}

pub fn replace(text: &str, old: &Range<usize>, value: &Value) -> String {
    let line = &text[text[..old.start].rfind('\n').map_or(0, |at| at + 1)..old.start];
    let indent = Some(line).filter(|line| text.contains('\n') && line.trim().is_empty());
    format!("{}{}{}", &text[..old.start], laid_out(value, indent, &unit(text)), &text[old.end..])
}

fn unit(text: &str) -> String {
    let root = root(text);
    let first = children(text, &root).first().map(|child| text[root.start + 1..child.start].to_string());
    first.and_then(|blank| Some(blank.rsplit_once('\n')?.1.to_string())).filter(|unit| !unit.is_empty()).unwrap_or("  ".to_string())
}

fn laid_out(value: &Value, indent: Option<&str>, unit: &str) -> String {
    let Some(indent) = indent else { return json::dumps(value, json::DEFAULT) };
    let inner = format!("{indent}{unit}");
    let (open, close, children): (char, char, Vec<String>) = match value {
        Value::Array(items) if !items.is_empty() => ('[', ']', items.iter().map(|item| laid_out(item, Some(&inner), unit)).collect()),
        Value::Object(object) if !object.is_empty() => {
            let member = |(key, value): (&PyStr, &Value)| format!("{}: {}", json::dumps(&Value::Str(key.clone()), json::DEFAULT), laid_out(value, Some(&inner), unit));
            ('{', '}', object.iter().map(member).collect())
        }
        _ => return json::dumps(value, json::DEFAULT),
    };
    format!("{open}\n{inner}{}\n{indent}{close}", children.join(&format!(",\n{inner}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Object;

    fn entry() -> Value {
        Value::Object(Object::new().with("a", 1).with("b", vec![Value::from(2)]))
    }

    fn range_of(text: &str, key: &str) -> Range<usize> {
        members(text, &root(text)).into_iter().find(|child| child.key.as_deref() == Some(key)).unwrap().value
    }

    #[test]
    fn a_new_child_is_laid_out_like_its_siblings() {
        for (text, expected) in [
            ("{\n  \"x\": [\n    1.50\n  ]\n}\n", "{\n  \"x\": [\n    1.50,\n    {\n      \"a\": 1,\n      \"b\": [\n        2\n      ]\n    }\n  ]\n}\n"),
            ("{\n\t\"x\": []\n}", "{\n\t\"x\": [\n\t\t{\n\t\t\t\"a\": 1,\n\t\t\t\"b\": [\n\t\t\t\t2\n\t\t\t]\n\t\t}\n\t]\n}"),
            ("{\"x\": [1, 2]}", "{\"x\": [1, 2, {\"a\": 1, \"b\": [2]}]}"),
            ("{\"x\":[]}", "{\"x\":[{\"a\": 1, \"b\": [2]}]}"),
        ] {
            assert_eq!(insert(text, &range_of(text, "x"), None, &entry()), expected);
        }
        assert_eq!(insert("{}\n", &root("{}\n"), Some("k"), &Value::from(1)), "{\n  \"k\": 1\n}\n");
    }

    #[test]
    fn a_removed_child_takes_its_empty_parents_with_it() {
        let text = "{\n  \"é\": \"} , \\\" [\",\n  \"x\": {\n    \"y\": [ {\"z\": 1} ]\n  },\n  \"w\": -1e5\n}";
        assert_eq!(remove_and_prune(text, &[1, 0, 0]), "{\n  \"é\": \"} , \\\" [\",\n  \"w\": -1e5\n}");
        assert_eq!(remove_and_prune(text, &[0]), "{\n  \"x\": {\n    \"y\": [ {\"z\": 1} ]\n  },\n  \"w\": -1e5\n}");
        assert_eq!(remove_and_prune("{\"x\": [1, 2 ,3]}", &[0, 1]), "{\"x\": [1 ,3]}");
        assert_eq!(remove_and_prune("{ \"x\": [1] }\n", &[0, 0]), "{}\n");
    }

    #[test]
    fn a_replaced_child_keeps_the_text_around_it() {
        let text = "{\n  \"x\": [\n    {\"old\": true}, 7\n  ]\n}\n";
        let old = items(text, &range_of(text, "x"))[0].value.clone();
        assert_eq!(replace(text, &old, &entry()), "{\n  \"x\": [\n    {\n      \"a\": 1,\n      \"b\": [\n        2\n      ]\n    }, 7\n  ]\n}\n");
        assert_eq!(replace("[true]", &(1..5), &entry()), "[{\"a\": 1, \"b\": [2]}]");
    }
}
