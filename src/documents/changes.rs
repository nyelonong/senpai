//! What a person sees and changes about the folders on the page. Only a browser
//! that is signed in at this computer reaches this, as with a phone that is
//! disconnected.

use super::{folders, picker};
use crate::config::{parse_folder, DocumentFolder};
use crate::html;
use crate::json::{self, Object, Value};
use crate::work::Outcome;

enum Change {
    Add { at: String, only: Option<&'static str> },
    Stop(DocumentFolder),
    Undo { folder: DocumentFolder, at: Option<usize> },
}

impl Change {
    fn parse(action: &str, body: &[u8]) -> Option<Self> {
        let value = json::loads_str(std::str::from_utf8(body).ok()?).ok()?;
        let asked = value.as_object()?;
        let text = |name: &str| Some(asked.get(name)?.as_pystr()?.display());
        let folder = || parse_folder(&text("folder")?).ok();
        match action {
            "add" => {
                let only = match asked.get("only")? {
                    Value::Null => None,
                    only if only.as_pystr()?.display() == picker::DOCS => Some(picker::DOCS),
                    _ => return None,
                };
                Some(Self::Add { at: text("at")?, only })
            }
            "stop" => Some(Self::Stop(folder()?)),
            "undo" => Some(Self::Undo { folder: folder()?, at: asked.get("at").and_then(Value::as_int).and_then(|at| at.try_into().ok()) }),
            _ => None,
        }
    }

    fn apply(self) -> Outcome<Object> {
        match self {
            Self::Add { at, only } => picker::add(at, only),
            Self::Stop(folder) => folders::stop(&folder).map(|at| Object::new().with("at", at.map_or(Value::Null, Value::from))),
            Self::Undo { folder, at } => folders::undo(folder, at).map(|()| Object::new()),
        }
    }
}

fn reply(request: tiny_http::Request, answer: Outcome<Object>) {
    match answer {
        Ok(answer) => html::respond_json(request, answer),
        Err(error) => html::fail(request, 500, &error),
    }
}

pub(crate) fn serve_change(request: tiny_http::Request, action: &str, body: &[u8]) {
    match Change::parse(action, body) {
        Some(change) => reply(request, change.apply()),
        None => html::fail(request, 400, "the page did not say which folder to change; reload it"),
    }
}

pub(crate) fn serve_look(request: tiny_http::Request, look: &str) {
    let at = html::query_value(&html::split_target(request.url()).1, "at").unwrap_or_default();
    match look {
        "inside" => reply(request, picker::inside(at)),
        "count" => reply(request, picker::count(at)),
        _ => html::fail(request, 404, "not found"),
    }
}
