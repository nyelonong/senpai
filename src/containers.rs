use std::io::{ErrorKind, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::json::{self, Object, Value};
use crate::session::text_of;
use crate::work::Outcome;
use crate::os;

const DEFAULT_SOCKET: &str = "/var/run/docker.sock";
const LOCAL: &str = "unix://";
const ID_START: &str = "container-";
const READ_WAIT: Duration = Duration::from_secs(3);
const COMPOSE_SERVICE: &str = "com.docker.compose.service";
const COMPOSE_FOLDER: &str = "com.docker.compose.project.working_dir";

#[derive(Debug)]
pub(crate) struct Container {
    docker_id: String,
    pub name: String,
    pub image: String,
    pub service: Option<String>,
    pub folder: Option<PathBuf>,
    pub ports: Vec<u16>,
    pub started: u64,
    pub memory: u64,
    pub is_deleted_on_stop: bool,
}

struct Answer {
    status: u16,
    body: Vec<u8>,
}

impl Answer {
    fn parse(raw: &[u8]) -> Option<Self> {
        let end = raw.windows(4).position(|bytes| bytes == b"\r\n\r\n")?;
        let head = std::str::from_utf8(&raw[..end]).ok()?.to_ascii_lowercase();
        let status = head.split(' ').nth(1)?.parse().ok()?;
        let body = &raw[end + 4..];
        let is_chunked = head.lines().any(|line| line.starts_with("transfer-encoding:") && line.ends_with("chunked"));
        Some(Self { status, body: if is_chunked { join_chunks(body)? } else { body.to_vec() } })
    }

    fn value(&self) -> Option<Value> {
        json::loads_str(std::str::from_utf8(&self.body).ok()?).ok()
    }

    fn problem(&self) -> String {
        let said = self.value().and_then(|value| Some(text_of(value.as_object()?, "message")?.to_string()));
        format!("Docker answered: {}", said.unwrap_or_else(|| format!("status {}", self.status)))
    }
}

fn join_chunks(mut rest: &[u8]) -> Option<Vec<u8>> {
    let mut body = Vec::new();
    loop {
        let end = rest.windows(2).position(|bytes| bytes == b"\r\n")?;
        let size = std::str::from_utf8(&rest[..end]).ok()?.split(';').next()?.trim();
        let size = usize::from_str_radix(size, 16).ok()?;
        if size == 0 {
            return Some(body);
        }
        rest = &rest[end + 2..];
        body.extend_from_slice(rest.get(..size)?);
        rest = rest.get(size..)?.strip_prefix(b"\r\n")?;
    }
}

fn local_docker_socket() -> Option<PathBuf> {
    let set = |name| std::env::var(name).ok().filter(|value: &String| !value.is_empty());
    let address = match set("DOCKER_HOST") {
        Some(address) => address,
        None => {
            let folder = set("DOCKER_CONFIG").map(PathBuf::from).or_else(|| Some(PathBuf::from(set("HOME")?).join(".docker")));
            let read = |name: &str| json::loads_str(&std::fs::read_to_string(folder.as_ref()?.join(name)).ok()?).ok();
            let context = set("DOCKER_CONTEXT").or_else(|| Some(text_of(read("config.json")?.as_object()?, "currentContext")?.to_string()));
            match context.filter(|name| name != "default") {
                None => return Some(DEFAULT_SOCKET.into()),
                Some(name) => {
                    let details = read(&format!("contexts/meta/{:x}/meta.json", Sha256::digest(name)))?;
                    text_of(details.get("Endpoints")?.get("docker")?.as_object()?, "Host")?.to_string()
                }
            }
        }
    };
    address.strip_prefix(LOCAL).map(PathBuf::from)
}

fn ask(call: &str, wait: Duration) -> std::io::Result<Answer> {
    let mut stream = UnixStream::connect(local_docker_socket().ok_or(ErrorKind::NotFound)?)?;
    stream.set_read_timeout(Some(wait))?;
    stream.set_write_timeout(Some(wait))?;
    write!(stream, "{call} HTTP/1.1\r\nHost: docker\r\nConnection: close\r\nContent-Length: 0\r\n\r\n")?;
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw)?;
    Answer::parse(&raw).ok_or_else(|| ErrorKind::InvalidData.into())
}

#[derive(Default)]
pub(crate) struct Listing {
    pub containers: Vec<Container>,
    pub problems: Vec<String>,
}

pub(crate) fn list() -> Listing {
    let listed = match ask("GET /containers/json", READ_WAIT) {
        Err(e) if [ErrorKind::NotFound, ErrorKind::ConnectionRefused].contains(&e.kind()) => return Listing::default(),
        answer => answer.map_err(|e| no_answer(&e)).and_then(|answer| match answer.value() {
            Some(Value::Array(listed)) if answer.status == 200 => Ok(listed),
            _ => Err(answer.problem()),
        }),
    };
    let listed = match listed {
        Ok(listed) => listed,
        Err(problem) => return Listing { problems: vec![format!("Containers are not in the list. {problem}")], ..Listing::default() },
    };
    let mut listing = Listing::default();
    std::thread::scope(|scope| {
        let listed = listed.iter().filter_map(Value::as_object).filter_map(|listed| Some((listed, text_of(listed, "Id")?)));
        let readers = listed.map(|(listed, docker_id)| (name(listed, docker_id), scope.spawn(move || read(listed, docker_id)))).collect::<Vec<_>>();
        for (name, reader) in readers {
            match reader.join().unwrap_or_else(|_| Err("It could not be read.".to_string())) {
                Ok(container) => listing.containers.extend(container),
                Err(problem) => listing.problems.push(format!("The container {name} is not in the list. {problem}")),
            }
        }
    });
    listing
}

fn no_answer(error: &std::io::Error) -> String {
    format!("Docker did not answer: {error}")
}

struct Details {
    started: u64,
    is_deleted_on_stop: bool,
}

impl Details {
    fn read(docker_id: &str) -> Outcome<Option<Self>> {
        let answer = ask(&format!("GET /containers/{docker_id}/json"), READ_WAIT).map_err(|e| no_answer(&e))?;
        if answer.status == 404 {
            return Ok(None);
        }
        let value = answer.value().filter(|_| answer.status == 200).ok_or_else(|| answer.problem())?;
        let state = value.get("State").and_then(Value::as_object).ok_or("Docker did not give its state.")?;
        if !matches!(state.get("Running"), Some(Value::Bool(true))) {
            return Ok(None);
        }
        let started = text_of(state, "StartedAt").and_then(os::parse_utc).ok_or("Docker did not give the time of its start.")?;
        let is_deleted_on_stop = matches!(value.get("HostConfig").and_then(|host| host.get("AutoRemove")), Some(Value::Bool(true)));
        Ok(Some(Self { started, is_deleted_on_stop }))
    }
}

fn name<'a>(listed: &'a Object, docker_id: &'a str) -> &'a str {
    let name = listed.get("Names").and_then(Value::as_array).and_then(|names| names.first()?.as_pystr()?.as_str());
    name.unwrap_or(docker_id).trim_start_matches('/')
}

fn read(listed: &Object, docker_id: &str) -> Outcome<Option<Container>> {
    let Some(details) = Details::read(docker_id)? else { return Ok(None) };
    let stats = ask(&format!("GET /containers/{docker_id}/stats?stream=false&one-shot=true"), READ_WAIT).ok().and_then(|answer| answer.value());
    let label = |name| text_of(listed.get("Labels")?.as_object()?, name).map(str::to_string);
    let mut ports = listed.get("Ports").and_then(Value::as_array).map_or(Vec::new(), |ports| {
        ports.iter().filter_map(|port| u16::try_from(port.get("PublicPort")?.as_int()?).ok()).collect()
    });
    ports.sort_unstable();
    ports.dedup();
    Ok(Some(Container {
        docker_id: docker_id.to_string(),
        name: name(listed, docker_id).to_string(),
        image: image_name(text_of(listed, "Image").unwrap_or_default()).to_string(),
        service: label(COMPOSE_SERVICE),
        folder: label(COMPOSE_FOLDER).map(PathBuf::from),
        ports,
        started: details.started,
        memory: stats.as_ref().and_then(memory).unwrap_or(0),
        is_deleted_on_stop: details.is_deleted_on_stop,
    }))
}

fn image_name(image: &str) -> &str {
    let name = image.rsplit('/').next().unwrap_or(image);
    name.split([':', '@']).next().unwrap_or(name)
}

/// The number that `docker stats` shows: without the files that Linux only caches.
fn memory(stats: &Value) -> Option<u64> {
    let stats = stats.get("memory_stats")?;
    let cached = stats.get("stats").and_then(|stats| stats.get("inactive_file")).and_then(Value::as_int).unwrap_or(0);
    u64::try_from(stats.get("usage")?.as_int()? - cached).ok()
}

pub(crate) fn is_id(id: &str) -> bool {
    id.starts_with(ID_START)
}

impl Container {
    /// With the time of its start, because a container keeps its Docker id when it starts again.
    pub(crate) fn id(&self) -> String {
        format!("{ID_START}{}-{}", self.docker_id, self.started)
    }
}

/// Whether it ended within `wait`, or `None` when that start of the container
/// does not run any more. Docker's own stop ends a slow container by force
/// after 10 seconds; `t=-1` leaves that choice to the person.
pub(crate) fn stop(id: &str, force: bool, wait: Duration) -> Outcome<Option<bool>> {
    let parts = id.strip_prefix(ID_START).and_then(|id| id.split_once('-'));
    let Some((docker_id, started)) = parts.filter(|(docker_id, _)| docker_id.chars().all(|c| c.is_ascii_alphanumeric())) else { return Ok(None) };
    if Details::read(docker_id)?.is_none_or(|details| details.started.to_string() != started) {
        return Ok(None);
    }
    let order = if force { "kill" } else { "stop?t=-1" };
    match ask(&format!("POST /containers/{docker_id}/{order}"), wait) {
        Ok(Answer { status: 204 | 304 | 404, .. }) => Ok(Some(true)),
        Ok(Answer { status: 409, .. }) if force => Ok(Some(true)),
        Ok(answer) => Err(answer.problem()),
        Err(e) if [ErrorKind::WouldBlock, ErrorKind::TimedOut].contains(&e.kind()) => Ok(Some(false)),
        Err(e) => Err(format!("it is not known whether the container stopped. {}", no_answer(&e))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_body_in_chunks_is_joined_and_a_cut_one_is_refused() {
        let head = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n";
        let body = |body: &str| Answer::parse(format!("{head}{body}").as_bytes()).map(|answer| String::from_utf8(answer.body).unwrap());
        assert_eq!(body("3\r\n[1,\r\nA;x=y\r\n2,3,4,5,6]\r\n0\r\n\r\n").unwrap(), "[1,2,3,4,5,6]");
        assert_eq!(body("0\r\n\r\n").unwrap(), "");
        for cut in ["", "3\r\n[1", "3\r\n[1,\r\n", "x\r\n"] {
            assert_eq!(body(cut), None, "{cut:?}");
        }
        assert_eq!(Answer::parse(b"HTTP/1.1 204 No Content\r\n\r\n").unwrap().status, 204);
    }

    #[test]
    fn an_image_is_known_by_its_last_name() {
        let names = ["postgres", "postgres:15-alpine", "localhost:5000/team/redis:7", "nginx@sha256:ab"].map(image_name);
        assert_eq!(names, ["postgres", "postgres", "redis", "nginx"]);
    }
}
