//! The page that shows the work and its tasks. It reads them without `work.lock`,
//! because senpai replaces each file there in one step.

use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::json::{self, Object, Value};
use crate::pystr::PyStr;
use crate::work::{check_work_id, failed, task_id, visible_names, work_ids, Outcome, Task, Work, LONG_SKETCH_LINES};
use crate::running::Stopped;
use crate::question::{self, Question};
use crate::{agents, documents, github, html, inbox, keys, ledger, os, request, running, work_state};

const PAGE: &str = include_str!("../assets/work.html");
const LOGOS: &str = include_str!("../assets/logos.json");
const FIND: &str = include_str!("../assets/find.js");
const ADD_PHONE: &str = concat!(include_str!("../assets/qr.js"), include_str!("../assets/add-phone.js"));
const ADD_PHONE_STYLE: &str = include_str!("../assets/add-phone.css");
const STATE: &str = include_str!("../assets/work-state.js");
const STATE_LOOK: &str = include_str!("../assets/work-state.css");
const FOLDERS: &str = include_str!("../assets/folders.js");
const FOLDERS_LOOK: &str = include_str!("../assets/folders.css");
const LINKS: &str = include_str!("../assets/links.js");
const LINKS_LOOK: &str = include_str!("../assets/links.css");
const PULLS: &str = include_str!("../assets/pulls.js");
const PULLS_LOOK: &str = include_str!("../assets/pulls.css");
/// Where GitHub keeps the pictures of a description or a comment.
const PICTURES: &str = "https://private-user-images.githubusercontent.com https://user-images.githubusercontent.com https://camo.githubusercontent.com";
const PAGE_POLICY: &str = "default-src 'none'; style-src 'unsafe-inline'; connect-src 'self'; font-src 'self'; img-src 'self' data:; frame-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";
pub(crate) const MAX_TEXT_BYTES: u64 = 1 << 20;
const UNKNOWN_KIND: &str = "application/octet-stream";
/// Agents write these files. The sandbox gives each an origin of its own, and
/// without `connect-src` a script in it cannot use `fetch`.
const FILE_POLICY: &str = "default-src 'none'; sandbox allow-scripts; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src data:; base-uri 'none'; form-action 'none'";

pub(crate) fn url(inbox: &str) -> String {
    format!("{inbox}work/")
}

pub(crate) fn serve_page(request: tiny_http::Request, base_path: &str, visitor: html::Visitor) {
    let nonce = os::token_urlsafe(24);
    let (add_phone, add_phone_style) = match visitor {
        html::Visitor::Computer => (ADD_PHONE, ADD_PHONE_STYLE),
        html::Visitor::Phone => ("", ""),
    };
    let body = html::with_look(PAGE, base_path).replace("__SENPAI_ADD_PHONE_STYLE__\n", add_phone_style).replace("__SENPAI_ADD_PHONE__\n", add_phone).replace("__SENPAI_MENU__", &html::menu("", visitor)).replace("__SENPAI_FIND__", FIND).replace("__SENPAI_STATE__", STATE).replace("__SENPAI_STATE_LOOK__", STATE_LOOK).replace("__SENPAI_FOLDERS__", FOLDERS).replace("__SENPAI_FOLDERS_LOOK__", FOLDERS_LOOK).replace("__SENPAI_LINKS__", LINKS).replace("__SENPAI_LINKS_LOOK__", LINKS_LOOK).replace("__SENPAI_PULLS__", PULLS).replace("__SENPAI_PULLS_LOOK__", PULLS_LOOK).replace("__SENPAI_LOGOS__", LOGOS).replace("__SENPAI_NONCE__", &nonce);
    let policy = match github::is_ready() {
        true => PAGE_POLICY.replace("img-src 'self' data:", &format!("img-src 'self' data: {PICTURES}")),
        false => PAGE_POLICY.into(),
    };
    let policy = visitor.policy(format!("{policy}; script-src 'nonce-{nonce}'"));
    html::respond_with_policy(request, 200, visitor.page(body).into_bytes(), "text/html; charset=utf-8", &policy);
}

pub(crate) fn serve_works(request: tiny_http::Request, items: Value, phones: Option<Object>, visitor: html::Visitor) {
    let waiting = items.as_array().map_or(0, |items| items.len());
    let works = root().and_then(|root| {
        let shown = |id: String| {
            let shown = Work::read(&root, &id).and_then(|work| work_value(&work));
            Value::Object(shown.unwrap_or_else(|error| Object::new().with("id", id).with("error", error)))
        };
        Ok(work_ids(&root)?.into_iter().map(shown).collect::<Vec<_>>())
    });
    let agents = root().and_then(|root| agents::list(&root));
    let error = works.as_ref().err().or(agents.as_ref().err()).cloned();
    let mut answer = Object::new().with("works", works.unwrap_or_default()).with("agents", agents.unwrap_or_default());
    if let Some(error) = error {
        answer.insert("error", error.into());
    }
    if let Some(phones) = phones {
        answer.insert("phones", Value::Object(phones));
    }
    if visitor != html::Visitor::Computer {
        answer.insert("documents", documents::has_folders().into());
    }
    reply(request, Ok(answer.with("waiting", waiting).with("items", items)), 500);
}

pub(crate) fn serve_find(request: tiny_http::Request, words: &str) {
    let words = html::percent_decode(words).trim().to_lowercase();
    let answer = root().and_then(|root| {
        let mut tasks = Vec::new();
        for work in work_ids(&root)?.iter().filter_map(|id| Work::read(&root, id).ok()).filter(|_| !words.is_empty()) {
            let has_words = |id: &u32| fs::read(work.sketch(*id)).is_ok_and(|text| String::from_utf8_lossy(&text).to_lowercase().contains(&words));
            let found = work.ids().unwrap_or_default().into_iter().filter(has_words);
            tasks.extend(found.map(|id| Value::Object(Object::new().with("work", work.id.as_str()).with("task", id))));
        }
        Ok(Object::new().with("tasks", tasks))
    });
    reply(request, answer, 500);
}

pub(crate) fn serve_task(request: tiny_http::Request, work: &str, task: &str, file_token: &str, waiting: usize) {
    reply(request, task_page(work, task, file_token).map(|page| page.with("waiting", waiting)), 404);
}

pub(crate) fn serve_task_text(request: tiny_http::Request, work: &str, task: &str, name: &str, visitor: html::Visitor) {
    reply_text(request, task_text(work, task, &html::percent_decode(name), visitor));
}

pub(crate) fn serve_file(request: tiny_http::Request, path: &[&str], visitor: html::Visitor) {
    let found = match (request.method(), path) {
        (tiny_http::Method::Get, [work, task, name]) => {
            let name = html::percent_decode(name);
            read_file(work, task, &name).ok().map(|(body, kind)| (body, kind, is_markdown(&name)))
        }
        _ => None,
    };
    match found {
        Some((body, _, true)) if hides_key(&String::from_utf8_lossy(&body), visitor) => html::fail(request, 403, KEY_STAYS),
        Some((body, kind, _)) => html::respond_with_policy(request, 200, body, kind, FILE_POLICY),
        None => html::fail(request, 404, "not found"),
    }
}

pub(crate) fn serve_running(request: tiny_http::Request, waiting: usize) {
    reply(request, running::list().map(|programs| programs.with("waiting", waiting)), 500);
}

pub(crate) fn serve_keep(request: tiny_http::Request, body: &[u8]) {
    let Some((id, keep, _)) = program_and_choice(body, "keep") else {
        return html::fail(request, 400, "give the id of a program, and keep as true or false");
    };
    match running::keep(&id, keep) {
        Ok(true) => html::respond(request, 204, Vec::new(), ""),
        Ok(false) => html::fail(request, 404, "that program does not run any more"),
        Err(error) => html::fail(request, 500, &error),
    }
}

pub(crate) fn serve_stop(request: tiny_http::Request, body: &[u8]) {
    let Some((id, force, rest)) = program_and_choice(body, "force") else {
        return html::fail(request, 400, "give the id of a program, and force as true or false");
    };
    let answer = match running::stop(&id, force, rest.as_deref()) {
        Ok(Stopped::Ended) => Ok(Object::new().with("ended", true)),
        Ok(Stopped::StillRuns(rest, left)) => {
            Ok(Object::new().with("ended", false).with("rest", rest).with("partly", left.is_top_gone).with("refused", left.refused))
        }
        Ok(Stopped::NotFound) if rest.is_some() => {
            return html::fail(request, 404, "senpai does not know that stop any more, so nothing was stopped; look at the list and stop it again");
        }
        Ok(Stopped::NotFound) => return html::fail(request, 404, "that program is not in the list any more, so nothing was stopped"),
        Ok(Stopped::Refused(why)) => return html::fail(request, 403, &format!("nothing was stopped: {why}")),
        Err(error) => Err(error),
    };
    reply(request, answer, 500);
}

pub(crate) fn serve_task_answer(request: tiny_http::Request, body: &[u8]) {
    match question::save_answer(body) {
        Ok(()) => html::respond(request, 204, Vec::new(), ""),
        Err((status, error)) => html::fail(request, status, &error),
    }
}

pub(crate) fn serve_work_state(request: tiny_http::Request, body: &[u8]) {
    match work_state::change_from_page(body) {
        Ok(()) => html::respond(request, 204, Vec::new(), ""),
        Err((status, refusal)) => {
            let refusal = json::dumps(&Value::Object(refusal), json::COMPACT).into_bytes();
            html::respond(request, status, refusal, "application/json; charset=utf-8");
        }
    }
}

fn program_and_choice(body: &[u8], choice: &str) -> Option<(String, bool, Option<String>)> {
    let value = json::loads_str(std::str::from_utf8(body).ok()?).ok()?;
    let asked = value.as_object()?;
    let Value::Bool(choice) = asked.get(choice)? else { return None };
    let text = |name| Some(asked.get(name)?.as_pystr()?.display());
    Some((text("id")?, *choice, text("rest")))
}

fn reply(request: tiny_http::Request, answer: Outcome<Object>, failure: u16) {
    match answer {
        Ok(value) => html::respond_json(request, value),
        Err(error) => html::fail(request, failure, &error),
    }
}

pub(crate) fn reply_text(request: tiny_http::Request, answer: Result<Object, Refusal>) {
    match answer {
        Ok(text) => reply(request, Ok(text), 500),
        Err((status, error)) => html::fail(request, status, &error),
    }
}

fn root() -> Outcome<PathBuf> {
    Ok(inbox::home().map_err(|e| e.message())?.join("work"))
}

fn work_value(work: &Work) -> Outcome<Object> {
    let tasks = work.ids()?.into_iter().map(|id| list_value(work, id)).collect::<Vec<_>>();
    let left = tasks.iter().filter(|task| !task.get("status").is_some_and(|status| status.is_str("done"))).count();
    let over = work.is_over((!tasks.is_empty()).then_some(left));
    let tasks = tasks.into_iter().map(Value::Object).collect::<Vec<_>>();
    let value = Object::new()
        .with("id", work.id.as_str())
        .with("title", work.title.as_str())
        .with("label", work.details.get("label").cloned().unwrap_or(Value::Null))
        .with("repos", work.details.get("repos").cloned().unwrap_or(Value::Null))
        .with("since", work_state::last_state_change(work).map(Value::Int))
        .with("closing", work_state::closing_answers(work));
    Ok(work.with_state(value).with("over", over).with("tasks", tasks))
}

fn list_value(work: &Work, id: u32) -> Object {
    let shown = work.task(id).and_then(|task| task_value(work, id, &task, &Question::read(work, id, &task)?));
    shown.unwrap_or_else(|error| {
        Object::new().with("id", id).with("name", format!("Task {id}")).with("group", "damaged").with("note", error)
    })
}

fn task_value(work: &Work, id: u32, task: &Task, question: &Question) -> Outcome<Object> {
    let after = task.waits_for_task()?;
    let value = work.task_value(id, task, question)?;
    let answered_at = value.get("answer").and_then(|answer| answer.get("at")).cloned();
    let group = match (task.status.as_str(), task.waits.as_deref()) {
        ("waiting", Some("me")) if answered_at.is_some() => "answered",
        ("waiting", Some("me")) => "you",
        ("waiting", _) if after.is_some() => "tasks",
        ("waiting", _) => "people",
        (status, _) => status,
    };
    let after = after.map(|id| {
        let first = work.task(id).ok();
        Object::new()
            .with("id", id)
            .with("name", first.as_ref().map(|task| task.name.clone()))
            .with("done", first.is_some_and(|task| task.status == "done"))
    });
    let updated = answered_at.as_ref().and_then(Value::as_pystr).map(PyStr::display).max(task.updated.clone());
    Ok(value.with("updated", updated).with("group", group).with("after", after.map_or(Value::Null, Value::Object)))
}

fn find(work: &str, task: &str) -> Outcome<(PathBuf, Work, u32)> {
    check_work_id(work)?;
    let id = task_id(task)?;
    let root = root()?;
    let work = Work::read(&root, work)?;
    Ok((root, work, id))
}

fn task_page(work: &str, task: &str, file_token: &str) -> Outcome<Object> {
    let (root, work, id) = find(work, task)?;
    let files = visible_names(&work.files(id))?
        .into_iter()
        .map(|name| {
            let url = format!("/{file_token}/{}/{id}/{}", work.id, percent_encode(&name));
            let kind = content_type(&name);
            let shown = kind != UNKNOWN_KIND;
            Value::Object(Object::new().with("name", name).with("url", url).with("image", kind.starts_with("image/")).with("shown", shown))
        })
        .collect::<Vec<_>>();
    let task = work.task(id)?;
    let question = Question::read(&work, id, &task)?;
    let mut value = task_value(&work, id, &task, &question)?;
    let can_answer = task.waits_for_me() && work.state() != "closed";
    let reader = question.has_unread_answer().then(|| question::reader(&work.id, id)).flatten();
    value.insert("question", can_answer.then(|| question.key(&task)).into());
    value.insert("reader", reader.into());
    value.insert("answer", question.answer.map(|answer| answer.value()).into());
    value.insert("work", Value::Object(Object::new().with("id", work.id.as_str()).with("title", work.title.as_str())));
    value.insert("sketch", sketch_value(&root, &work.sketch(id))?);
    value.insert("files", Value::Array(files));
    Ok(value)
}

fn sketch_value(root: &Path, path: &Path) -> Outcome<Value> {
    let text = match fs::read(path) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Value::Null),
        Err(e) => return Err(failed("read", path, &e)),
    };
    let approved = approval_time(root, path, &text)?;
    let saved = fs::metadata(path).ok().as_ref().and_then(seconds_since_1970).map(|time| Value::Int(time.into()));
    let text = String::from_utf8_lossy(&text);
    Ok(Value::Object(
        Object::new()
            .with("text", &*text)
            .with("long", text.lines().count() > LONG_SKETCH_LINES)
            .with("approved", approved.unwrap_or(Value::Null))
            .with("saved", saved.unwrap_or(Value::Null)),
    ))
}

/// When a person approved exactly this `text` of `sketch`. All sketches share
/// one ledger, so its newest entry can be about another sketch. A `consumed`
/// entry is skipped, because `consume-doc` writes one whether or not there was
/// an approval.
fn approval_time(root: &Path, sketch: &Path, text: &[u8]) -> Outcome<Option<Value>> {
    let entries = ledger::read_entries(&os::path_bytes(&root.join(".git").join(ledger::LEDGER_NAME))).map_err(|e| e.message())?;
    let sketch = os::realpath(&os::path_bytes(sketch));
    let newest = entries.iter().rev().find_map(|entry| {
        let document = request::encode_path(entry.get("document")?.as_pystr()?).ok()?;
        let consumed = entry.get("state").is_some_and(|state| state.is_str("consumed"));
        (!consumed && os::realpath(&document) == sketch).then_some((entry, document))
    });
    let Some((entry, document)) = newest else { return Ok(None) };
    let Some(criterion) = entry.get("criterion").and_then(Value::as_pystr) else { return Ok(None) };
    let fingerprint = ledger::text_fingerprint(&document, text, criterion).map_err(|e| e.message())?;
    let (approved, _) = ledger::approval_state(Some(entry), &fingerprint);
    Ok(entry.get("ts").filter(|_| approved).cloned())
}

const KEY_STAYS: &str = "This file has text that looks like a key or a token, so senpai does not send it to a phone. Read it on your computer.";

fn hides_key(text: &str, visitor: html::Visitor) -> bool {
    visitor != html::Visitor::Computer && keys::has_key(text)
}

pub(crate) fn is_markdown(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.ends_with(".md") || name.ends_with(".markdown")
}

pub(crate) fn seconds_since_1970(file: &fs::Metadata) -> Option<u64> {
    Some(file.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs())
}

pub(crate) type Refusal = (u16, String);

pub(crate) fn read_text(mut file: fs::File, path: &Path, visitor: html::Visitor) -> Result<Object, Refusal> {
    let mut bytes = Vec::new();
    let unread = |e: std::io::Error| (500, failed("read", path, &e));
    let changed = seconds_since_1970(&file.metadata().map_err(unread)?);
    file.by_ref().take(MAX_TEXT_BYTES + 1).read_to_end(&mut bytes).map_err(unread)?;
    if bytes.len() as u64 > MAX_TEXT_BYTES {
        return Err((413, "This file is larger than 1 MB, so it does not open here. Open it in an editor on your computer.".into()));
    }
    let text = String::from_utf8_lossy(&bytes);
    if hides_key(&text, visitor) {
        return Err((403, KEY_STAYS.into()));
    }
    Ok(Object::new().with("text", &*text).with("path", path.to_string_lossy().as_ref()).with("changed", changed.map_or(Value::Null, |time| Value::Int(time.into()))))
}

fn task_text(work: &str, task: &str, name: &str, visitor: html::Visitor) -> Result<Object, Refusal> {
    let gone = |error| (404, error);
    let (_, work, id) = find(work, task).map_err(gone)?;
    let path = work.files(id).join(name);
    if !is_markdown(name) || !visible_names(&work.files(id)).map_err(gone)?.iter().any(|known| known == name) {
        return Err((404, format!("This task has no Markdown file with the name {name}.")));
    }
    let task = work.task(id).map_err(gone)?;
    let file = fs::File::open(&path).map_err(|e| gone(failed("read", &path, &e)))?;
    Ok(read_text(file, &path, visitor)?
        .with("name", name)
        .with("task", Value::Object(Object::new().with("id", id).with("name", task.name)))
        .with("work", Value::Object(Object::new().with("id", work.id.as_str()).with("title", work.title.as_str()))))
}

fn read_file(work: &str, task: &str, name: &str) -> Outcome<(Vec<u8>, &'static str)> {
    let (_, work, id) = find(work, task)?;
    let folder = work.files(id);
    if !visible_names(&folder)?.iter().any(|known| known == name) {
        return Err(format!("no file {name:?}"));
    }
    let path = folder.join(name);
    Ok((fs::read(&path).map_err(|e| failed("read", &path, &e))?, content_type(name)))
}

fn content_type(name: &str) -> &'static str {
    let extension = name.rsplit_once('.').map(|(_, extension)| extension.to_ascii_lowercase());
    match extension.as_deref().unwrap_or_default() {
        "html" | "htm" => "text/html; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "css" => "text/css; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "md" | "txt" | "log" | "json" | "jsonl" | "csv" | "yaml" | "yml" | "diff" | "patch" | "sql" => "text/plain; charset=utf-8",
        _ => UNKNOWN_KIND,
    }
}

fn percent_encode(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (byte as char).to_string(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_logos_can_stand_in_the_script_of_the_page() {
        let logos = json::loads_str(LOGOS).unwrap();
        let logos = logos.as_object().unwrap();
        assert!(!logos.is_empty() && !LOGOS.contains('<'));
        assert!(logos.iter().all(|(_, shape)| shape.as_pystr().is_some()));
    }
}
