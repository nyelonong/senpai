use super::*;

const MAX_BOXES: usize = 7;
const MAX_ARROWS: usize = 12;
const MAX_SNIPPETS: usize = 3;
const MAX_LINES_OF_SNIPPET: i128 = 12;
const MAX_LABEL: usize = 60;
const MAX_SENTENCE: usize = 200;

struct Words {
    other: (&'static str, &'static str),
    tests: (&'static str, &'static str),
}

const ENGLISH: Words = Words {
    other: ("Other changes", "The guide puts these files in no group. Review them too."),
    tests: ("Tests and test data", "Files with the folder or the name of a test."),
};
const INDONESIAN: Words = Words {
    other: ("Perubahan lain", "File ini tidak masuk kelompok mana pun. Tetap perlu dilihat."),
    tests: ("Tes dan data tes", "File yang folder atau namanya seperti tes."),
};

fn words(guide: &Value) -> &'static Words {
    if guide.get("language").is_some_and(|language| language.is_str("id")) { &INDONESIAN } else { &ENGLISH }
}

pub fn other_changes(guide: &Value) -> (&'static str, &'static str) {
    if is_story(guide) {
        return words(guide).other;
    }
    ("Other changes", "These files were not assigned to an authored chapter. Review them too.")
}

fn normalize_snippet(value: &Value) -> Result<Value> {
    let snippet = fields(value, "box code", &["repository", "path", "lines", "starts", "text"], &["mark", "side"])?;
    let mut out = normalize_reference(snippet, MAX_LINES_OF_SNIPPET)?.with("text", text(snippet, "text", MAX_SENTENCE)?);
    if snippet.contains_key("mark") {
        let (start, end) = range(snippet, "mark")?;
        let (first, last) = lines(snippet)?;
        if start < first || end > last {
            return Err(wrong(format!("guide mark {start}–{end} must be inside its lines {first}–{last}")));
        }
        out.insert("mark", lines_value((start, end)));
    }
    Ok(Value::Object(out))
}

fn normalize_box(value: &Value) -> Result<(String, Value)> {
    let one = fields(value, "box", &["id", "text"], &["kind", "code"])?;
    let id = id_of(one, "box")?;
    let kind = if one.contains_key("kind") { one_of(one, "kind", &["step", "question", "missing"])? } else { "step".into() };
    let code: Vec<Value> = optional_items(one, "code", MAX_SNIPPETS)?.iter().map(normalize_snippet).collect::<Result<_>>()?;
    if kind.is_str("missing") && !code.is_empty() {
        return Err(wrong(format!("guide box {id} is missing, so it has no code yet: leave its code out, or make it a step")));
    }
    let out = Object::new().with("id", id).with("text", text(one, "text", MAX_LABEL)?).with("kind", kind).with("code", Value::Array(code));
    Ok((id.to_string(), Value::Object(out)))
}

fn normalize_arrow(value: &Value, ids: &[String]) -> Result<Value> {
    let arrow = fields(value, "arrow", &["from", "to"], &["text"])?;
    let mut out = Object::new();
    for key in ["from", "to"] {
        let Some(id) = ids.iter().find(|id| arrow.get(key).is_some_and(|end| end.is_str(id))) else {
            return Err(wrong(format!("guide arrow names a box that does not exist: {:?}; use the id of a box", shown(value, key))));
        };
        out.insert(key, Value::str(id));
    }
    if out.get("from") == out.get("to") {
        return Err(wrong(format!("guide arrow must join two different boxes, not {:?} and itself", shown(value, "from"))));
    }
    if arrow.contains_key("text") {
        out.insert("text", text(arrow, "text", MAX_LABEL)?);
    }
    Ok(Value::Object(out))
}

pub(super) fn normalize(guide: &Value) -> Result<Object> {
    const OPTIONAL: [&str; 6] = ["language", "arrows", "decide", "existing", "chapters", "ui"];
    let object = fields(guide, "version 3", &["version", "fingerprint", "title", "story", "boxes"], &OPTIONAL)?;
    let given = object.get("boxes").and_then(Value::as_array).map_or(0, Vec::len);
    if given > MAX_BOXES {
        return Err(wrong(format!("guide has {given} boxes, and the limit is {MAX_BOXES}: keep the main path, and leave the rest to All code")));
    }
    let mut ids = Vec::new();
    let mut boxes = Vec::new();
    for value in items(object, "boxes", 1..=MAX_BOXES)? {
        let (id, one) = normalize_box(value)?;
        if ids.contains(&id) {
            return Err(wrong(format!("guide has two boxes with the id {id}")));
        }
        ids.push(id);
        boxes.push(one);
    }
    let arrows = optional_items(object, "arrows", MAX_ARROWS)?.iter().map(|arrow| normalize_arrow(arrow, &ids)).collect::<Result<_>>()?;
    let mut out = Object::new()
        .with("version", 3i64)
        .with("fingerprint", fingerprint_of(object)?)
        .with("language", if object.contains_key("language") { one_of(object, "language", &["en", "id"])? } else { "en".into() })
        .with("title", text(object, "title", 100)?)
        .with("story", text(object, "story", 160)?)
        .with("boxes", Value::Array(boxes))
        .with("arrows", Value::Array(arrows));
    for key in ["decide", "existing"] {
        if object.contains_key(key) {
            out.insert(key, text(object, key, MAX_SENTENCE)?);
        }
    }
    with_chapters_and_ui(out, object)
}

fn is_test(path: &str) -> bool {
    const FOLDERS: [&str; 9] =
        ["test", "tests", "__tests__", "e2e", "testdata", "test-data", "test_data", "__fixtures__", "__snapshots__"];
    let (folders, name) = path.rsplit_once('/').unwrap_or(("", path));
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let is_folder = |folder: &str| FOLDERS.contains(&folder.to_lowercase().as_str()) || folder.ends_with("Tests");
    let starts = ["test_", "test-"].iter().any(|start| stem.starts_with(start));
    let ends = ["_test", "-test", ".test", "_spec", ".spec"].iter().any(|end| stem.ends_with(end));
    folders.split('/').any(is_folder) || starts || ends || name == "conftest.py"
}

fn is_test_file(file: &Object) -> bool {
    ["path", "old_path"].iter().filter_map(|key| file.get(key).and_then(Value::as_pystr)).all(|path| path.is_empty() || is_test(&path.display()))
}

fn named_by_box(one: &Value, files: &[&Object]) -> Vec<usize> {
    list(one, "code").iter().filter_map(|reference| file_index(reference, files)).collect()
}

pub(super) fn chapters(guide: &Value, files: &[&Object]) -> Vec<Value> {
    let mut taken = vec![false; files.len()];
    let mut chapters = Vec::new();
    let mut group = |title: Value, summary: Value, wanted: Vec<usize>| {
        let mine: Vec<Value> = wanted.into_iter().filter(|index| !std::mem::replace(&mut taken[*index], true)).map(Value::from).collect();
        if !mine.is_empty() {
            chapters.push(Value::Object(Object::new().with("title", title).with("summary", summary).with("file_indices", Value::Array(mine))));
        }
    };
    let field = |value: &Value, key: &str| value.get(key).cloned().unwrap_or(Value::Null);
    for one in list(guide, "boxes") {
        let summary = list(&one, "code").first().map_or(Value::Null, |snippet| field(snippet, "text"));
        group(field(&one, "text"), summary, named_by_box(&one, files));
    }
    let Words { other, tests } = words(guide);
    let (test_files, other_files) = (0..files.len()).partition(|index| is_test_file(files[*index]));
    group(other.0.into(), other.1.into(), other_files);
    group(tests.0.into(), tests.1.into(), test_files);
    chapters
}

pub(super) fn resolve(guide: &Value, files: &[&Object]) -> Result<Object> {
    let mut named = HashSet::new();
    let mut parts = Vec::new();
    for one in list(guide, "boxes") {
        let place = format!("guide box {}", shown(&one, "id"));
        let mut code = Vec::new();
        for reference in list(&one, "code") {
            let mut snippet = resolve_code(&reference, files, &place)?.code;
            for key in ["text", "mark"] {
                if let Some(value) = reference.get(key) {
                    snippet.insert(key, value.clone());
                }
            }
            code.push(Value::Object(snippet));
        }
        named.extend(named_by_box(&one, files));
        parts.push(Value::Object(
            Object::new()
                .with("id", shown(&one, "id"))
                .with("name", one.get("text").cloned().unwrap_or(Value::Null))
                .with("kind", shown(&one, "kind"))
                .with("code", Value::Array(code)),
        ));
    }
    let is_new = |file: &Object| file.get("status").is_some_and(|status| status.is_str("added"));
    let (tests, existing): (Vec<usize>, Vec<usize>) =
        (0..files.len()).filter(|index| !named.contains(index) && !is_new(files[*index])).partition(|index| is_test_file(files[*index]));
    let indices = |found: Vec<usize>| Value::Array(found.into_iter().map(Value::from).collect());
    let mut out = Object::new()
        .with("parts", Value::Array(parts))
        .with("existing_files", indices(existing))
        .with("existing_tests", indices(tests));
    for key in ["version", "language", "title", "story", "arrows", "decide", "existing", "ui"] {
        if let Some(value) = guide.get(key) {
            out.insert(if key == "story" { "summary" } else { key }, value.clone());
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json;
    use crate::request::normalize_guide;

    const GUIDE: &str = r#"{"version": 3, "fingerprint": "FP", "title": "T", "story": "Ana buys 2 cups.",
        "boxes": [{"id": "timer", "text": "Nightly job", "kind": "missing"},
                  {"id": "check", "text": "Above zero?", "kind": "question",
                   "code": [{"repository": "/shop", "path": "a.py", "lines": [3, 8], "starts": "def total(", "mark": [4, 5], "text": "It stops here."}]},
                  {"id": "price", "text": "28"}],
        "arrows": [{"from": "check", "to": "price", "text": "yes: Ana"}], "decide": "Is it right?"}"#;

    fn normalized(text: &str) -> Result<Value> {
        normalize_guide(&json::loads_str(&text.replace("FP", &"a".repeat(64))).expect("JSON"))
    }

    #[test]
    fn a_normalized_story_stays_the_same_and_names_its_defaults() {
        let once = normalized(GUIDE).expect("a valid guide");
        assert_eq!(json::dumps(&once, json::SORTED), json::dumps(&normalize_guide(&once).expect("still valid"), json::SORTED));
        assert!(once.get("language").is_some_and(|language| language.is_str("en")));
        assert!(list(&once, "boxes")[2].get("kind").is_some_and(|kind| kind.is_str("step")));
    }

    #[test]
    fn a_story_that_nobody_can_follow_is_refused_with_what_to_do() {
        let long = "x".repeat(201);
        let five = r#"{"id": "b1", "text": "1"}, {"id": "b2", "text": "2"}, {"id": "b3", "text": "3"}, {"id": "b4", "text": "4"}, {"id": "b5", "text": "5"}, "#;
        for (from, to, expected) in [
            ("\"FP\"", "\"short\"", "fingerprint"),
            ("\"title\": \"T\", ", "", "version 3 needs version, fingerprint, title, story, boxes"),
            ("\"title\"", "\"summary\": \"S\", \"title\"", "only language, arrows, decide, existing, chapters, ui can be left out"),
            ("\"title\"", "\"language\": \"fr\", \"title\"", "one of en, id"),
            ("Ana buys 2 cups.", &long, "at most 160 characters"),
            ("Is it right?", &long, "guide decide must be non-empty text of at most 200 characters"),
            ("\"boxes\": [", &format!("\"boxes\": [{five}"), "guide has 8 boxes, and the limit is 7: keep the main path, and leave the rest to All code"),
            ("\"id\": \"timer\"", "\"id\": \"check\"", "two boxes with the id check"),
            ("\"id\": \"timer\"", "\"id\": \"The timer\"", "guide box id"),
            ("Above zero?", &long, "guide text must be non-empty text of at most 60 characters"),
            ("\"question\"", "\"database\"", "one of step, question, missing"),
            ("\"question\"", "\"missing\"", "guide box check is missing, so it has no code yet"),
            ("[3, 8]", "[3, 15]", "at most 12 lines, so name only the lines that matter: a.py 3–15"),
            (", \"text\": \"It stops here.\"", "", "guide box code needs repository, path, lines, starts, text; only mark, side can be left out"),
            ("It stops here.", &long, "at most 200 characters"),
            ("[4, 5]", "[4, 9]", "guide mark 4–9 must be inside its lines 3–8"),
            ("[4, 5]", "[5, 4]", "guide mark must be [start, end]"),
            ("\"to\": \"price\"", "\"to\": \"shelf\"", "names a box that does not exist: \"shelf\""),
            ("\"to\": \"price\"", "\"to\": \"check\"", "two different boxes"),
        ] {
            assert!(GUIDE.contains(from), "{from}");
            let error = normalized(&GUIDE.replacen(from, to, 1)).expect_err(to);
            assert!(error.message().contains(expected), "{to}: {}", error.message());
        }
    }

    #[test]
    fn a_test_file_is_known_by_its_folder_or_its_name() {
        for path in ["tests/a.py", "src/__tests__/a.js", "shop/testdata/a.json", "a_test.go", "test_a.py", "src/a.spec.ts", "a.test.tsx", "src/test/CartTest.java", "ShopTests/Cart.swift", "conftest.py"] {
            assert!(is_test(path), "{path}");
        }
        for path in ["a.py", "src/latest.py", "src/contest.go", "docs/specs/a.md", "src/attestation/a.rs", "testing.md", "PodSpec.go", "spec/openapi.yaml", "src/ABTest.tsx", "src/SpeedTest.swift", "app/fixtures/prices.json"] {
            assert!(!is_test(path), "{path}");
        }
    }
}
