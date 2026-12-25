//! What the page checks before a phone can have an address.

use std::os::unix::process::CommandExt;
use std::process::Command;
use std::time::Duration;

use crate::json::{self, Object, Value};
use crate::phone::Phones;
use crate::phone_ask::{self, Asks};
use crate::{html, inbox, phone_page};

const CHECK_LIMIT: Duration = Duration::from_secs(8);
fn trouble(kind: &str, text: &str) -> Object {
    Object::new().with("trouble", kind).with("text", text)
}

/// The commands of Tailscale can hang, and `senpai phone` runs them without a
/// limit, so a process that can be ended looks for the service.
fn check(port: Option<u16>) -> Object {
    let Ok(exe) = std::env::current_exe() else { return trouble("other", "senpai did not find its own program.") };
    let mut command = Command::new(exe);
    command.args(["phone", "turn-on", "--check"]).process_group(0);
    if let Some(port) = port {
        command.args(["--port", &port.to_string()]);
    }
    if !phone_page::give_tailscale(&mut command) {
        return trouble("missing", "");
    }
    let printed = inbox::run_helper(&mut command, "Tailscale", CHECK_LIMIT);
    let answer = printed.map(|(_, printed)| json::loads_str(String::from_utf8_lossy(&printed).trim()).ok().and_then(|answer| answer.as_object().cloned()));
    match answer {
        Ok(Some(answer)) => answer,
        Ok(None) => trouble("other", "The check of Tailscale failed. Run `senpai phone add` in a terminal to see why."),
        Err(error) => trouble("other", &error),
    }
}

/// Reads the port that the person chose, and nothing for the usual one.
fn wanted_port(body: &[u8]) -> Result<Option<u16>, ()> {
    let sent = std::str::from_utf8(body).ok().and_then(|body| json::loads_str(body).ok()).ok_or(())?;
    match sent.as_object().ok_or(())?.get("port") {
        None | Some(Value::Null) => Ok(None),
        Some(port) => port.as_int().and_then(|port| port.try_into().ok()).filter(|port| *port > 0).map(Some).ok_or(()),
    }
}

const BAD_PORT: &str = "the port must be a number from 1 to 65535";

pub(crate) struct Computer<'a> {
    pub(crate) asks: &'a Asks,
    pub(crate) has_door: bool,
    pub(crate) waiting: usize,
}

impl Computer<'_> {
    /// The service gets the door for phones only by a restart, and a restart
    /// would end what waits.
    fn is_busy(&self) -> bool {
        !self.has_door && self.waiting > 0
    }

    pub(crate) fn open(&self, request: tiny_http::Request, body: &[u8]) {
        let Ok(port) = wanted_port(body) else { return html::fail(request, 400, BAD_PORT) };
        if let Err(error) = inbox::home().and_then(|home| Phones::read(&home)) {
            return html::fail(request, 500, &error.message());
        }
        let answer = check(port);
        let is = |name: &str| answer.get("state").is_some_and(|state| state.is_str(name));
        if is("ready") && self.has_door {
            return phone_ask::serve_open(self.asks, request);
        }
        let setup = match is("off") && self.is_busy() {
            true => Object::new().with("trouble", "busy").with("count", self.waiting),
            false => answer,
        };
        html::respond_json(request, Object::new().with("setup", setup));
    }
}
