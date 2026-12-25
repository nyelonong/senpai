//! What a person changes about the folders on the page. Only a browser that is
//! signed in at this computer reaches this, as with a phone that is disconnected.

use super::folders;
use crate::config::{parse_folder, DocumentFolder};
use crate::html;
use crate::json::{self, Object, Value};

struct Asked(Object);

impl Asked {
    fn parse(body: &[u8]) -> Option<Self> {
        json::loads_str(std::str::from_utf8(body).ok()?).ok()?.as_object().cloned().map(Self)
    }

    fn folder(&self) -> Option<DocumentFolder> {
        parse_folder(&self.0.get("folder")?.as_pystr()?.display()).ok()
    }

    fn place(&self) -> Option<usize> {
        self.0.get("at")?.as_int()?.try_into().ok()
    }
}

pub(crate) fn serve_change(request: tiny_http::Request, action: &str, body: &[u8]) {
    let asked = Asked::parse(body);
    let folder = asked.as_ref().and_then(Asked::folder);
    let done = match (action, asked, folder) {
        ("stop", _, Some(folder)) => folders::stop(&folder).map(|at| Some(Object::new().with("at", at.map_or(Value::Null, Value::from)))),
        ("undo", Some(asked), Some(folder)) => folders::undo(folder, asked.place()).map(|()| None),
        ("stop" | "undo", ..) => return html::fail(request, 400, "give the full path of a folder"),
        _ => return html::fail(request, 404, "not found"),
    };
    match done {
        Ok(Some(answer)) => html::respond_json(request, answer),
        Ok(None) => html::respond(request, 204, Vec::new(), ""),
        Err(error) => html::fail(request, 500, &error),
    }
}
