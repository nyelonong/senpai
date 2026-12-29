//! A reference holds the start of its first line next to the number, because
//! an agent often gets a line number slightly wrong.

use std::collections::HashSet;
use std::ops::RangeInclusive;

use crate::error::{Error, Result};
use crate::json::{Object, Value};
use crate::pystr::PyStr;
use crate::request::{guide_text, is_fingerprint, normalize_chapters, normalize_paths, normalize_root, normalize_ui};

mod story;

pub use story::other_changes;

const MAX_LINES_OF_CODE: i128 = 60;
const MAX_LINE: i128 = 10_000_000;

fn wrong(message: impl Into<String>) -> Error {
    Error::Result(message.into())
}

pub fn is_linked(guide: &Value) -> bool {
    guide.get("version") == Some(&Value::Int(2)) || is_story(guide)
}

fn is_story(guide: &Value) -> bool {
    guide.get("version") == Some(&Value::Int(3))
}

fn fields<'v>(value: &'v Value, name: &str, required: &[&str], optional: &[&str]) -> Result<&'v Object> {
    let known = |key: &PyStr| required.iter().chain(optional).any(|field| key == field);
    match value.as_object() {
        Some(object) if required.iter().all(|key| object.contains_key(key)) && object.keys().all(known) => Ok(object),
        _ if optional.is_empty() => Err(wrong(format!("guide {name} needs exactly {}", required.join(", ")))),
        _ => Err(wrong(format!("guide {name} needs {}; only {} can be left out", required.join(", "), optional.join(", ")))),
    }
}

fn items<'v>(object: &'v Object, key: &str, count: RangeInclusive<usize>) -> Result<&'v [Value]> {
    match object.get(key).and_then(Value::as_array) {
        Some(list) if count.contains(&list.len()) => Ok(list),
        _ => Err(wrong(format!("guide {key} must be a list of {}–{} items", count.start(), count.end()))),
    }
}

fn optional_items<'v>(object: &'v Object, key: &str, most: usize) -> Result<&'v [Value]> {
    if object.contains_key(key) { items(object, key, 0..=most) } else { Ok(&[]) }
}

fn text(object: &Object, key: &str, limit: usize) -> Result<Value> {
    guide_text(object.get(key).unwrap_or(&Value::Null), key, limit)
}

fn one_of(object: &Object, key: &str, words: &[&str]) -> Result<Value> {
    match object.get(key) {
        Some(value) if words.iter().any(|word| value.is_str(word)) => Ok(value.clone()),
        _ => Err(wrong(format!("guide {key} must be one of {}", words.join(", ")))),
    }
}

fn range(object: &Object, key: &str) -> Result<(i128, i128)> {
    match object.get(key).and_then(Value::as_array).map(Vec::as_slice) {
        Some(&[Value::Int(start), Value::Int(end)]) if 1 <= start && start <= end && end <= MAX_LINE => Ok((start, end)),
        _ => Err(wrong(format!("guide {key} must be [start, end] with 1 ≤ start ≤ end"))),
    }
}

fn lines(object: &Object) -> Result<(i128, i128)> {
    range(object, "lines")
}

fn lines_value((start, end): (i128, i128)) -> Value {
    Value::Array(vec![Value::Int(start), Value::Int(end)])
}

fn normalize_code(value: &Value) -> Result<Value> {
    let code = fields(value, "code", &["repository", "path", "lines", "starts"], &["side"])?;
    Ok(Value::Object(normalize_reference(code, MAX_LINES_OF_CODE)?))
}

fn normalize_reference(code: &Object, most: i128) -> Result<Object> {
    let path = normalize_paths(Some(&Value::Array(vec![code.get("path").cloned().unwrap_or(Value::Null)])))?
        .expect("one path")
        .remove(0);
    let (start, end) = lines(code)?;
    if end - start >= most {
        return Err(wrong(format!("guide code shows at most {most} lines, so name only the lines that matter: {} {start}–{end}", path.display())));
    }
    let side = if code.contains_key("side") { one_of(code, "side", &["before", "after"])? } else { "after".into() };
    Ok(Object::new()
        .with("repository", normalize_root(code.get("repository"))?)
        .with("path", path)
        .with("side", side)
        .with("lines", lines_value((start, end)))
        .with("starts", text(code, "starts", 200)?))
}

fn id_of<'v>(object: &'v Object, name: &str) -> Result<&'v str> {
    let id = object.get("id").and_then(Value::as_pystr).and_then(PyStr::as_str).unwrap_or("");
    let valid = id.len() <= 40
        && id.starts_with(|c: char| c.is_ascii_lowercase())
        && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_".contains(c));
    if !valid {
        return Err(wrong(format!("guide {name} id must be 1–40 lowercase letters, digits, - or _, and start with a letter")));
    }
    Ok(id)
}

fn normalize_part(value: &Value) -> Result<(String, Value)> {
    let part = fields(value, "part", &["id", "name", "kind", "note"], &["code", "says"])?;
    let id = id_of(part, "part")?;
    let code: Vec<Value> = optional_items(part, "code", 4)?.iter().map(normalize_code).collect::<Result<_>>()?;
    let mut says = Vec::new();
    for value in optional_items(part, "says", 10)? {
        let say = fields(value, "says", &["text", "lines", "starts"], &["code"])?;
        let index = say.get("code").map_or(Some(0), |index| match index {
            Value::Int(index) => usize::try_from(*index).ok(),
            _ => None,
        });
        let Some((index, shown)) = index.and_then(|index| Some((index, code.get(index)?))) else {
            return Err(wrong(format!("guide part {id}: says names code that the part does not have")));
        };
        let (start, end) = lines(say)?;
        let (first, last) = lines(shown.as_object().expect("normalized"))?;
        if start < first || end > last {
            return Err(wrong(format!("guide part {id}: says names lines {start}–{end}, outside its code {first}–{last}")));
        }
        says.push(Value::Object(
            Object::new()
                .with("text", text(say, "text", 300)?)
                .with("code", index)
                .with("lines", lines_value((start, end)))
                .with("starts", text(say, "starts", 200)?),
        ));
    }
    let out = Object::new()
        .with("id", id)
        .with("name", text(part, "name", 60)?)
        .with("kind", one_of(part, "kind", &["new", "changed", "same", "removed"])?)
        .with("note", text(part, "note", 600)?)
        .with("code", Value::Array(code))
        .with("says", Value::Array(says));
    Ok((id.to_string(), Value::Object(out)))
}

struct Parts {
    ids: Vec<String>,
    named: HashSet<String>,
}

impl Parts {
    fn name(&mut self, value: Option<&Value>) -> Result<Value> {
        let Some(id) = self.ids.iter().find(|id| value.is_some_and(|value| value.is_str(id))) else {
            let given = value.and_then(Value::as_pystr).map(PyStr::display).unwrap_or_default();
            return Err(wrong(format!("guide section names a part that does not exist: {given:?}")));
        };
        self.named.insert(id.clone());
        Ok(Value::str(id))
    }

    fn names(&mut self, values: &[Value]) -> Result<Vec<Value>> {
        let names: Vec<Value> = values.iter().map(|value| self.name(Some(value))).collect::<Result<_>>()?;
        match names.iter().enumerate().find(|(at, name)| names[..*at].contains(name)) {
            Some((_, twice)) => Err(wrong(format!("guide section names a part twice: {}", twice.as_pystr().expect("an id").display()))),
            None => Ok(names),
        }
    }
}

fn normalize_section(value: &Value, parts: &mut Parts) -> Result<Value> {
    const HEAD: [&str; 4] = ["kind", "name", "title", "summary"];
    let kind = value.get("kind").and_then(Value::as_pystr).and_then(PyStr::as_str).unwrap_or("");
    let (own, optional): (&[&str], &[&str]) = match kind {
        "map" => (&["boxes"], &["arrows"]),
        "sequence" => (&["actors", "steps"], &[]),
        "cases" => (&["gates", "cases"], &[]),
        "reasons" => (&["reasons"], &["knobs"]),
        _ => return Err(wrong("guide section kind must be one of map, sequence, cases, reasons")),
    };
    let section = fields(value, &format!("section {kind}"), &[&HEAD, own].concat(), optional)?;
    let mut out = Object::new()
        .with("kind", kind)
        .with("name", text(section, "name", 24)?)
        .with("title", text(section, "title", 100)?)
        .with("summary", text(section, "summary", 300)?);
    let mut list = |key: &str, values: Vec<Value>| {
        if !values.is_empty() {
            out.insert(key, Value::Array(values));
        }
    };
    match kind {
        "map" => {
            let boxes = parts.names(items(section, "boxes", 1..=12)?)?;
            let mut arrows = Vec::new();
            for value in optional_items(section, "arrows", 24)? {
                let arrow = fields(value, "arrow", &["from", "to"], &[])?;
                let ends = [parts.name(arrow.get("from"))?, parts.name(arrow.get("to"))?];
                if ends[0] == ends[1] || ends.iter().any(|end| !boxes.contains(end)) {
                    return Err(wrong("guide arrow must join two different boxes of its map"));
                }
                let [from, to] = ends;
                arrows.push(Value::Object(Object::new().with("from", from).with("to", to)));
            }
            list("boxes", boxes);
            list("arrows", arrows);
        }
        "sequence" => {
            let actors: Vec<Value> =
                items(section, "actors", 2..=4)?.iter().map(|actor| guide_text(actor, "actor", 24)).collect::<Result<_>>()?;
            let mut steps = Vec::new();
            for value in items(section, "steps", 1..=12)? {
                let step = fields(value, "step", &["from", "to", "text", "part"], &[])?;
                let ends = [step.get("from"), step.get("to")].map(|end| end.filter(|end| actors.contains(end)).cloned());
                let [Some(from), Some(to)] = ends else {
                    return Err(wrong("guide step must go from one of its actors to another"));
                };
                if from == to {
                    return Err(wrong("guide step must go from one of its actors to another"));
                }
                let part = parts.name(step.get("part"))?;
                steps.push(Value::Object(Object::new().with("from", from).with("to", to).with("text", text(step, "text", 40)?).with("part", part)));
            }
            list("actors", actors);
            list("steps", steps);
        }
        "cases" => {
            let gates = parts.names(items(section, "gates", 1..=8)?)?;
            let mut cases = Vec::new();
            for value in items(section, "cases", 1..=8)? {
                let case = fields(value, "case", &["name", "shows"], &["stops_at", "note"])?;
                let mut one = Object::new().with("name", text(case, "name", 40)?);
                if let Some(gate) = case.get("stops_at") {
                    if !gates.contains(gate) {
                        return Err(wrong("guide case must stop at one of its gates; leave stops_at out when it passes them all"));
                    }
                    one.insert("stops_at", gate.clone());
                }
                one.insert("shows", text(case, "shows", 200)?);
                if case.contains_key("note") {
                    one.insert("note", text(case, "note", 300)?);
                }
                cases.push(Value::Object(one));
            }
            list("gates", gates);
            list("cases", cases);
        }
        _ => {
            let mut reasons = Vec::new();
            for value in items(section, "reasons", 1..=8)? {
                let reason = fields(value, "reason", &["part", "instead", "source"], &[])?;
                reasons.push(Value::Object(
                    Object::new()
                        .with("part", parts.name(reason.get("part"))?)
                        .with("instead", text(reason, "instead", 200)?)
                        .with("source", one_of(reason, "source", &["commit", "code", "person", "guess"])?),
                ));
            }
            let mut knobs = Vec::new();
            for value in optional_items(section, "knobs", 10)? {
                let knob = fields(value, "knob", &["part", "name", "value"], &[])?;
                let part = parts.name(knob.get("part"))?;
                knobs.push(Value::Object(Object::new().with("part", part).with("name", text(knob, "name", 60)?).with("value", text(knob, "value", 40)?)));
            }
            list("reasons", reasons);
            list("knobs", knobs);
        }
    }
    Ok(Value::Object(out))
}

fn fingerprint_of(object: &Object) -> Result<Value> {
    let fingerprint = object.get("fingerprint").filter(|value| is_fingerprint(value));
    fingerprint.cloned().ok_or_else(|| wrong("guide needs a scoped diff fingerprint"))
}

fn with_chapters_and_ui(mut out: Object, object: &Object) -> Result<Object> {
    if object.contains_key("chapters") {
        out.insert("chapters", normalize_chapters(object.get("chapters"))?);
    }
    if let Some(ui) = object.get("ui") {
        out.insert("ui", normalize_ui(ui)?);
    }
    Ok(out)
}

pub fn normalize(guide: &Value) -> Result<Object> {
    if is_story(guide) {
        return story::normalize(guide);
    }
    let object = fields(guide, "version 2", &["version", "fingerprint", "title", "summary", "parts", "sections"], &["chapters", "ui"])?;
    let fingerprint = fingerprint_of(object)?;
    let mut parts = Parts { ids: Vec::new(), named: HashSet::new() };
    let mut out_parts = Vec::new();
    for value in items(object, "parts", 1..=40)? {
        let (id, part) = normalize_part(value)?;
        if parts.ids.contains(&id) {
            return Err(wrong(format!("guide has two parts with the id {id}")));
        }
        parts.ids.push(id);
        out_parts.push(part);
    }
    let sections: Vec<Value> =
        items(object, "sections", 1..=8)?.iter().map(|section| normalize_section(section, &mut parts)).collect::<Result<_>>()?;
    if let Some(id) = parts.ids.iter().find(|id| !parts.named.contains(*id)) {
        return Err(wrong(format!("guide part {id} is in no section, so nobody can open it")));
    }
    let out = Object::new()
        .with("version", 2i64)
        .with("fingerprint", fingerprint)
        .with("title", text(object, "title", 100)?)
        .with("summary", text(object, "summary", 600)?)
        .with("parts", Value::Array(out_parts))
        .with("sections", Value::Array(sections));
    with_chapters_and_ui(out, object)
}

fn whole_text(file: &Object, before: bool) -> Option<&PyStr> {
    file.get("text").and_then(Value::as_pystr).filter(|_| !before)
}

fn captured_lines(file: &Object, before: bool) -> Vec<(i128, String)> {
    if let Some(text) = whole_text(file, before) {
        let text = text.display();
        return (1..).zip(text.strip_suffix('\n').unwrap_or(&text).split('\n').map(str::to_string)).collect();
    }
    let side = if before { "old_line" } else { "new_line" };
    let rows = file.get("lines").and_then(Value::as_array).into_iter().flatten();
    rows.filter_map(|row| Some((row.get(side)?.as_int()?, row.get("text")?.as_pystr()?.display()))).collect()
}

fn check_start(captured: &[(i128, String)], place: &str, path: &str, number: i128, starts: &str) -> Result<()> {
    let starts = starts.trim();
    let line = captured.iter().find(|(at, _)| *at == number).map_or("", |(_, line)| line.trim());
    if line.starts_with(starts) {
        return Ok(());
    }
    let elsewhere: Vec<i128> = captured.iter().filter(|(_, line)| line.trim().starts_with(starts)).map(|(at, _)| *at).collect();
    let hint = match elsewhere[..] {
        [only] => format!("; that text is on line {only}"),
        _ => String::new(),
    };
    Err(wrong(format!("{place}: line {number} of {path} is {line:?}, not {starts:?}{hint}")))
}

fn list(value: &Value, key: &str) -> Vec<Value> {
    value.get(key).and_then(Value::as_array).cloned().unwrap_or_default()
}

fn shown(value: &Value, key: &str) -> String {
    value.get(key).and_then(Value::as_pystr).map(PyStr::display).unwrap_or_default()
}

fn file_index(reference: &Value, files: &[&Object]) -> Option<usize> {
    files.iter().position(|file| ["repository", "path"].iter().all(|key| file.get(key) == reference.get(key)))
}

struct Resolved {
    code: Object,
    path: String,
    captured: Vec<(i128, String)>,
}

fn resolve_code(reference: &Value, files: &[&Object], place: &str) -> Result<Resolved> {
    let path = shown(reference, "path");
    let Some(index) = file_index(reference, files) else {
        return Err(wrong(format!("{place} references a file outside the captured diff: {path}")));
    };
    let file = files[index];
    let before = file.get("status").is_some_and(|status| status.is_str("deleted"))
        || reference.get("side").is_some_and(|side| side.is_str("before"));
    let captured = captured_lines(file, before);
    let (start, end) = lines(reference.as_object().expect("normalized"))?;
    let mut rows = Vec::new();
    for number in start..=end {
        let Some((_, line)) = captured.iter().find(|(at, _)| *at == number) else {
            return Err(wrong(match (whole_text(file, before), before) {
                (Some(_), _) => format!("{place}: {path} has no line {number}"),
                (None, true) => format!("{place}: the diff of {path} does not show line {number} from before the change"),
                (None, false) => format!("{place}: the diff of {path} does not show line {number}"),
            }));
        };
        rows.push(Value::str(line.trim_end_matches('\r')));
    }
    check_start(&captured, place, &path, start, &shown(reference, "starts"))?;
    let code = Object::new()
        .with("file_index", index)
        .with("side", if before { "before" } else { "after" })
        .with("lines", lines_value((start, end)))
        .with("rows", Value::Array(rows));
    Ok(Resolved { code, path, captured })
}

pub fn resolve(guide: &Value, files: &[&Object]) -> Result<Object> {
    if is_story(guide) {
        return story::resolve(guide, files);
    }
    let mut out = Object::new().with("parts", resolve_parts(guide, files)?);
    for key in ["version", "title", "summary", "sections", "ui"] {
        if let Some(value) = guide.get(key) {
            out.insert(key, value.clone());
        }
    }
    Ok(out)
}

pub fn story_chapters(guide: &Value, files: &[&Object]) -> Option<Vec<Value>> {
    is_story(guide).then(|| story::chapters(guide, files))
}

fn resolve_parts(guide: &Value, files: &[&Object]) -> Result<Value> {
    let mut parts = Vec::new();
    for part in list(guide, "parts") {
        let place = format!("guide part {}", shown(&part, "id"));
        let mut code = Vec::new();
        let mut captured = Vec::new();
        for reference in list(&part, "code") {
            let resolved = resolve_code(&reference, files, &place)?;
            code.push(Value::Object(resolved.code));
            captured.push((resolved.path, resolved.captured));
        }
        let mut says = Vec::new();
        for say in list(&part, "says") {
            let index = say.get("code").and_then(Value::as_int).unwrap_or(0) as usize;
            let (path, all) = &captured[index];
            let (start, end) = lines(say.as_object().expect("normalized"))?;
            check_start(all, &place, path, start, &shown(&say, "starts"))?;
            says.push(Value::Object(
                Object::new()
                    .with("text", say.get("text").cloned().unwrap_or(Value::Null))
                    .with("code", index)
                    .with("lines", lines_value((start, end))),
            ));
        }
        let field = |key: &str| part.get(key).cloned().unwrap_or(Value::Null);
        parts.push(Value::Object(
            Object::new()
                .with("id", field("id"))
                .with("name", field("name"))
                .with("kind", field("kind"))
                .with("note", field("note"))
                .with("code", Value::Array(code))
                .with("says", Value::Array(says)),
        ));
    }
    Ok(Value::Array(parts))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json;
    use crate::request::normalize_guide;

    const GUIDE: &str = r#"{"version": 2, "fingerprint": "FP", "title": "T", "summary": "S",
        "parts": [{"id": "a", "name": "A", "kind": "same", "note": "N"},
                  {"id": "b", "name": "B", "kind": "new", "note": "N",
                   "code": [{"repository": "/repo", "path": "b.rs", "lines": [2, 9], "starts": "fn b"}],
                   "says": [{"text": "T", "lines": [3, 4], "starts": "let"}]}],
        "sections": [{"kind": "map", "name": "M", "title": "T", "summary": "S", "boxes": ["a", "b"], "arrows": [{"from": "a", "to": "b"}]},
                     {"kind": "sequence", "name": "M", "title": "T", "summary": "S", "actors": ["X", "Y"], "steps": [{"from": "X", "to": "Y", "text": "T", "part": "b"}]},
                     {"kind": "cases", "name": "M", "title": "T", "summary": "S", "gates": ["b"], "cases": [{"name": "C", "stops_at": "b", "shows": "S"}]},
                     {"kind": "reasons", "name": "M", "title": "T", "summary": "S", "reasons": [{"part": "b", "instead": "I", "source": "guess"}]}]}"#;

    fn normalized(text: &str) -> Result<Value> {
        normalize_guide(&json::loads_str(&text.replace("FP", &"a".repeat(64))).expect("JSON"))
    }

    #[test]
    fn a_normalized_guide_stays_the_same() {
        let once = normalized(GUIDE).expect("a valid guide");
        assert_eq!(json::dumps(&once, json::SORTED), json::dumps(&normalize_guide(&once).expect("still valid"), json::SORTED));
    }

    #[test]
    fn a_guide_that_the_page_cannot_draw_is_refused() {
        for (from, to, expected) in [
            ("\"FP\"", "\"short\"", "fingerprint"),
            ("\"version\": 2", "\"version\": 2, \"before\": \"B\"", "only chapters, ui can be left out"),
            ("\"id\": \"a\"", "\"id\": \"A b\"", "part id"),
            ("\"id\": \"a\"", "\"id\": \"b\"", "two parts with the id b"),
            ("\"kind\": \"same\"", "\"kind\": \"old\"", "one of new, changed, same, removed"),
            ("\"lines\": [2, 9]", "\"lines\": [2, 62]", "at most 60 lines"),
            ("\"lines\": [2, 9]", "\"lines\": [9, 2]", "[start, end]"),
            ("\"path\": \"b.rs\"", "\"path\": \"../b.rs\"", "normalised"),
            ("\"lines\": [3, 4]", "\"lines\": [3, 10]", "outside its code 2–9"),
            ("\"lines\": [3, 4]", "\"code\": 1, \"lines\": [3, 4]", "code that the part does not have"),
            ("\"lines\": [3, 4]", "\"code\": -1, \"lines\": [3, 4]", "code that the part does not have"),
            ("\"boxes\": [\"a\", \"b\"]", "\"boxes\": [\"b\"]", "two different boxes"),
            ("\"boxes\": [\"a\", \"b\"]", "\"boxes\": [\"a\", \"b\", \"a\"]", "names a part twice: a"),
            ("\"boxes\": [\"a\", \"b\"], \"arrows\": [{\"from\": \"a\", \"to\": \"b\"}]", "\"boxes\": [\"b\"]", "part a is in no section"),
            ("\"gates\": [\"b\"]", "\"gates\": [\"c\"]", "does not exist: \"c\""),
            ("\"stops_at\": \"b\"", "\"stops_at\": \"a\"", "stop at one of its gates"),
            ("\"to\": \"Y\"", "\"to\": \"X\"", "from one of its actors to another"),
            ("\"source\": \"guess\"", "\"source\": \"me\"", "one of commit, code, person, guess"),
            ("\"kind\": \"map\"", "\"kind\": \"chart\"", "section kind must be"),
        ] {
            assert!(GUIDE.contains(from), "{from}");
            let error = normalized(&GUIDE.replacen(from, to, 1)).expect_err(to);
            assert!(error.message().contains(expected), "{to}: {}", error.message());
        }
    }

    #[test]
    fn a_file_without_its_whole_text_has_the_lines_of_its_diff() {
        let file = json::loads_str(r#"{"lines": [{"old_line": 7, "new_line": null, "text": "old"}, {"old_line": 8, "new_line": 7, "text": "same"}]}"#).expect("JSON");
        let file = file.as_object().expect("a file");
        assert_eq!(captured_lines(file, false), [(7, "same".to_string())]);
        assert_eq!(captured_lines(file, true), [(7, "old".to_string()), (8, "same".to_string())]);
    }
}
