use std::net::TcpListener;
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::Child;

use crate::support::*;
use crate::work::Desk;

pub const TESTS: &[(&str, fn())] = &[
    ("a_browser_that_is_not_signed_in_sees_no_work", a_browser_that_is_not_signed_in_sees_no_work),
    ("a_sign_in_link_works_once", a_sign_in_link_works_once),
    ("a_review_has_the_menu_only_at_the_fixed_address", a_review_has_the_menu_only_at_the_fixed_address),
    ("a_review_that_ended_answers_without_a_key", a_review_that_ended_answers_without_a_key),
    ("a_sign_in_survives_a_restart", a_sign_in_survives_a_restart),
    ("the_sign_in_counts_only_at_the_fixed_address", the_sign_in_counts_only_at_the_fixed_address),
    ("an_answer_needs_the_key", an_answer_needs_the_key),
    ("the_fixed_address_replaces_an_idle_service", the_fixed_address_replaces_an_idle_service),
    ("the_fixed_address_waits_for_a_busy_service", the_fixed_address_waits_for_a_busy_service),
    ("half_of_the_address_is_refused", half_of_the_address_is_refused),
    ("open_says_how_to_sign_another_browser_in", open_says_how_to_sign_another_browser_in),
    ("a_serve_without_a_socket_is_refused", a_serve_without_a_socket_is_refused),
    ("without_an_address_nothing_is_written", without_an_address_nothing_is_written),
    ("wrong_arguments_are_refused", wrong_arguments_are_refused),
    #[cfg(target_os = "macos")]
    ("launchd_starts_the_service_when_the_address_is_opened", launchd_starts_the_service_when_the_address_is_opened),
    #[cfg(target_os = "macos")]
    ("an_address_that_cannot_work_is_not_set_up", an_address_that_cannot_work_is_not_set_up),
    #[cfg(target_os = "macos")]
    ("a_failed_change_keeps_the_old_address", a_failed_change_keeps_the_old_address),
    #[cfg(target_os = "macos")]
    ("a_taken_address_is_reported_and_gets_a_new_key", a_taken_address_is_reported_and_gets_a_new_key),
    #[cfg(target_os = "macos")]
    ("another_build_still_gets_its_service", another_build_still_gets_its_service),
];

pub struct ActivatedService {
    pub desk: Desk,
    pub listeners: Vec<TcpListener>,
    pub phone_door: Option<TcpListener>,
    pub program: PathBuf,
    child: Option<Child>,
}

fn both_loopbacks() -> Vec<TcpListener> {
    wait_for(5.0, "a port that is free on both", || {
        let first = TcpListener::bind("127.0.0.1:0").unwrap();
        let second = TcpListener::bind(("::1", first.local_addr().unwrap().port())).ok()?;
        Some(vec![first, second])
    })
}

impl ActivatedService {
    pub fn new() -> Self {
        Self::at(Desk::new(), None)
    }

    pub fn with_phone_door(desk: Desk) -> Self {
        Self::at(desk, Some(TcpListener::bind("127.0.0.1:0").unwrap()))
    }

    pub fn at(desk: Desk, phone_door: Option<TcpListener>) -> Self {
        let mut service = Self { desk, listeners: both_loopbacks(), phone_door, program: binary(), child: None };
        service.start();
        wait_for(10.0, "the service", || service.desk.home().join("senpai.sock").exists().then_some(()));
        service
    }

    pub fn start(&mut self) {
        let program = self.desk.command(&[]);
        let mut command = std::process::Command::new("/bin/sh");
        command.args(["-c", "LISTEN_PID=$$ LISTEN_FDS=$1 LISTEN_FDNAMES=$2 exec \"$0\" serve --activated"]).arg(&self.program);
        let mut names = vec!["senpai"; self.listeners.len()];
        names.extend(self.phone_door.iter().map(|_| "senpai-phone"));
        command.arg(names.len().to_string()).arg(names.join(":"));
        isolate(&mut command);
        command.env("HOME", self.desk.tmp.path());
        for (name, value) in program.get_envs() {
            if let Some(value) = value {
                command.env(name, value);
            }
        }
        command.env("PATH", format!("{}:/usr/bin:/bin", self.desk.tmp.path().join("bin").display()));
        command.env(TAILSCALE_ENV, self.desk.tmp.path().join("tailscale/tailscale"));
        let sockets: Vec<_> = self.listeners.iter().chain(&self.phone_door).map(AsRawFd::as_raw_fd).collect();
        // SAFETY: both calls are async-signal-safe and touch no Rust state. The
        // copies above 9 keep one socket from replacing another at 3, 4 and 5.
        unsafe {
            command.pre_exec(move || {
                let mut copies = [0; 3];
                for (copy, socket) in copies.iter_mut().zip(&sockets) {
                    *copy = libc::fcntl(*socket, libc::F_DUPFD_CLOEXEC, 10);
                }
                for (at, copy) in (3..).zip(&copies[..sockets.len()]) {
                    if libc::dup2(*copy, at) != at {
                        return Err(std::io::Error::last_os_error());
                    }
                }
                Ok(())
            });
        }
        self.child = Some(spawn(&mut command));
        // A command that runs before the service answers finds none.
        self.get("/", None);
    }

    pub fn port(&self) -> u16 {
        self.listeners[0].local_addr().unwrap().port()
    }

    pub fn host(&self) -> String {
        format!("senpai.localhost:{}", self.port())
    }

    pub fn call(&self, method: &str, host: &str, path: &str, key: Option<&str>, more: &[(&str, &str)], body: &str) -> Response {
        let mut text = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
        for (name, value) in key.map(|k| ("X-Senpai-Key", k)).iter().chain(more) {
            text.push_str(&format!("{name}: {value}\r\n"));
        }
        http_raw(&format!("127.0.0.1:{}", self.port()), format!("{text}\r\n{body}").as_bytes())
    }

    pub fn get(&self, path: &str, key: Option<&str>) -> Response {
        self.call("GET", &self.host(), path, key, &[], "")
    }

    pub fn post(&self, path: &str, key: Option<&str>) -> Response {
        self.call("POST", &self.host(), path, key, &[], "")
    }

    fn new_sign_in_path(&self) -> String {
        let done = run(self.desk.command(&["open"]).env(NO_BROWSER_ENV, "1"));
        assert_eq!(done.code, EXIT_OK, "{done:?}");
        let answer = done.json();
        assert_eq!(answer["address"], json!(format!("http://{}/", self.host())));
        let (host, path) = split_url(answer["url"].as_str().expect("a url"));
        assert_eq!(host, self.host());
        assert!(path.starts_with("/sign-in/"), "{path}");
        path
    }

    pub fn sign_in(&self) -> String {
        let answer = self.post(&self.new_sign_in_path(), None);
        assert_eq!(answer.status, 200, "{}", answer.text());
        answer.json()["key"].as_str().expect("a key").to_string()
    }

    pub fn signal(&self, signal: libc::c_int) {
        let pid = self.child.as_ref().unwrap().id() as libc::pid_t;
        // SAFETY: kill has no preconditions, and `child` keeps the pid from another process.
        assert_eq!(unsafe { libc::kill(pid, signal) }, 0);
    }

    pub fn stop(&mut self) {
        run(&mut self.desk.command(&["serve", "--stop"]));
        if let Some(child) = self.child.take() {
            finish(child, 10);
        }
    }
}

impl Drop for ActivatedService {
    fn drop(&mut self) {
        if self.child.is_some() {
            self.signal(libc::SIGCONT);
        }
        let _ = run(&mut self.desk.command(&["serve", "--stop"]));
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn a_browser_that_is_not_signed_in_sees_no_work() {
    let service = ActivatedService::new();
    let forged = "A".repeat(43);
    for path in ["/api/works", "/api/works/build-with-ai/1", "/api/find/cups", "/api/works?page=visible", "/api/closed", "/api/items", "/inbox/api/items", "/work/api/works"] {
        for key in [None, Some(""), Some(forged.as_str())] {
            let refused = service.get(path, key);
            assert_eq!(refused.status, 401, "{path} {key:?}");
            assert!(refused.json()["error"].as_str().unwrap().contains("senpai open"), "it says what to do: {}", refused.text());
        }
    }
    let inbox = service.desk.ok(&["inbox", "--json"])["inbox"].as_str().unwrap().to_string();
    let token = split_url(&inbox).1.trim_matches('/').to_string();
    let secret = read(&service.desk.home().join("login"));
    for path in ["/", "/inbox/", "/sign-in/wrong", "/missing"] {
        let text = service.get(path, None).text();
        for private in ["Build with AI", token.as_str(), secret.as_str()] {
            assert!(!text.contains(private), "{path} holds {private}");
        }
    }
}

fn a_sign_in_link_works_once() {
    let service = ActivatedService::new();
    let path = service.new_sign_in_path();
    let page = service.get(&path, None);
    assert_eq!(page.status, 200);
    let policy = page.header("Content-Security-Policy").unwrap();
    assert!(policy.contains("script-src 'nonce-") && !policy.contains("unsafe-inline'; script") && policy.contains("frame-ancestors 'none'"), "{policy}");
    assert_eq!(service.get(&path, None).status, 200, "a preview of the link does not use it");
    let first = service.post(&path, None);
    assert_eq!(first.status, 200);
    let key = first.json()["key"].as_str().unwrap().to_string();
    assert_eq!(service.post(&path, None).status, 401, "the link is used");
    assert_eq!(service.post("/sign-in/wrong", None).status, 401);
    assert_ne!(service.new_sign_in_path(), path);

    let page = service.get("/", None);
    assert!(page.text().contains("const BASE = \"/\""), "the page keeps to the fixed address");
    assert!(!page.text().contains("__SENPAI_"));
    assert!(page.header("Content-Security-Policy").unwrap().contains("frame-ancestors 'none'"));
    let works = service.get("/api/works", Some(&key));
    assert_eq!(works.json()["works"][0]["title"], json!("Build with AI"));
    assert!(works.header("Set-Cookie").is_none(), "a cookie would go to every port");
    assert_eq!(service.get("/font/allo-latin-var.woff2", None).status, 200);
    assert_eq!(service.get("/missing", Some(&key)).status, 404);
}

fn a_review_has_the_menu_only_at_the_fixed_address() {
    let service = ActivatedService::new();
    let key = service.sign_in();
    let note = service.desk.home().join("plan.md");
    std::fs::write(&note, "# Plan\n").unwrap();
    let mut review = spawn(service.desk.command(&["review-doc", "--criterion", "approve the plan", "--doc"]).arg(&note).env(INBOX_ENV, "1").env(REVIEWER_ENV, "html"));
    let path = wait_for(10.0, "the review", || {
        service.get("/inbox/api/items", Some(&key)).json()["items"][0]["url"].as_str().map(str::to_string)
    });
    let menu = "<nav class=\"rail\"";
    let page = service.get(&path, None).text();
    assert!(page.contains(menu) && page.contains("href=\"/#/running\""), "{page}");
    assert!(!page.contains(&key), "the page of a review holds no key");
    let elsewhere = service.call("GET", &format!("127.0.0.1:{}", service.port()), &path, None, &[], "").text();
    assert!(elsewhere.contains("id=\"approve\"") && !elsewhere.contains(menu), "the links work only at the fixed address");
    review.kill().unwrap();
    review.wait().unwrap();
}

fn a_review_that_ended_answers_without_a_key() {
    let service = ActivatedService::new();
    let key = service.sign_in();
    let note = service.desk.home().join("plan.md");
    std::fs::write(&note, "# Plan\n").unwrap();
    let review = spawn(service.desk.command(&["review-doc", "--criterion", "approve the plan", "--doc"]).arg(&note).env(INBOX_ENV, "1").env(REVIEWER_ENV, "html"));
    let path = wait_for(10.0, "the review", || {
        service.get("/inbox/api/items", Some(&key)).json()["items"][0]["url"].as_str().map(str::to_string)
    });
    let approve = || service.call("POST", &service.host(), &format!("{path}api/doc-decision"), None, &[], r#"{"decision":"approve","annotations":[]}"#);
    assert_eq!(approve().status, 204);
    assert_eq!(service.get(&format!("{path}api/outcome"), None).json(), json!({"state": "recorded"}));
    assert_eq!(finish(review, 15).code, EXIT_OK);
    let late = approve();
    assert!(late.status == 409 && late.text().contains("no longer waiting"), "{} {}", late.status, late.text());
    assert_eq!(service.get("/wrong/api/outcome", None).json(), json!({"state": "unknown"}));
}

fn a_sign_in_survives_a_restart() {
    let mut service = ActivatedService::new();
    let key = service.sign_in();
    let secret = service.desk.home().join("login");
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(std::fs::metadata(&secret).unwrap().permissions().mode() & 0o777, 0o600);
    service.stop();
    service.start();
    assert_eq!(service.get("/api/works", Some(&key)).status, 200);
    service.stop();
    std::fs::remove_file(&secret).unwrap();
    service.start();
    assert_eq!(service.get("/api/works", Some(&key)).status, 401, "a new secret ends every sign-in");
}

fn the_sign_in_counts_only_at_the_fixed_address() {
    let service = ActivatedService::new();
    let key = service.sign_in();
    let port = service.port();
    let link = service.new_sign_in_path();
    for host in [format!("127.0.0.1:{port}"), format!("shop.localhost:{port}"), "example.com".into(), "senpai.localhost:1".into()] {
        assert_eq!(service.call("GET", &host, "/api/works", Some(&key), &[], "").status, 404, "{host}");
        assert_eq!(service.call("GET", &host, &link, None, &[], "").status, 404, "{host}");
    }
    let inbox = service.desk.ok(&["inbox", "--json"])["inbox"].as_str().unwrap().to_string();
    assert_eq!(get(&format!("{inbox}api/works")).status, 200, "the address with a token works as before");
}

fn an_answer_needs_the_key() {
    let service = ActivatedService::new();
    let key = service.sign_in();
    let mut command = service.desk.command(&["ask", "--question", "Which color?", "--option", "Blue"]);
    let asked = spawn(command.env(INBOX_ENV, "1").env(NO_BROWSER_ENV, "1"));
    let item = wait_for(10.0, "the question", || {
        service.get("/inbox/api/items", Some(&key)).json()["items"].as_array().unwrap().first().cloned()
    });
    assert_eq!(service.get("/api/works", Some(&key)).json()["waiting"], json!(1));
    assert_eq!(service.get("/inbox/", None).status, 200);
    let body = json!({"id": item["id"], "key": item["key"], "option": "Blue"}).to_string();
    let host = service.host();
    let send = |key: Option<&str>| service.call("POST", &host, "/inbox/api/answer", key, &[("Origin", "http://shop.localhost:3000")], &body).status;
    assert_eq!(send(None), 401);
    assert_eq!(service.call("OPTIONS", &host, "/inbox/api/answer", None, &[("Access-Control-Request-Headers", "x-senpai-key")], "").header("Access-Control-Allow-Origin"), None);
    assert_eq!(send(Some(&key)), 204);
    let done = finish(asked, 10);
    assert_eq!((done.code, &done.json()["option"]), (EXIT_OK, &json!("Blue")), "{done:?}");
}

fn the_fixed_address_replaces_an_idle_service() {
    let desk = Desk::new();
    let before = desk.ok(&["open"])["url"].clone();
    let mut service = ActivatedService { desk, listeners: both_loopbacks(), phone_door: None, program: binary(), child: None };
    service.start();
    assert_eq!(service.get("/", None).status, 200, "the new service answers");
    assert_ne!(json!(service.new_sign_in_path()), before);
}

fn the_fixed_address_waits_for_a_busy_service() {
    let desk = Desk::new();
    let mut command = desk.command(&["ask", "--question", "Which color?"]);
    let mut asked = spawn(command.env(INBOX_ENV, "1").env(NO_BROWSER_ENV, "1"));
    let waiting = || desk.ok(&["inbox", "--json"])["items"].as_array().unwrap().len();
    wait_for(10.0, "the question", || (waiting() == 1).then_some(()));
    let mut service = ActivatedService { desk, listeners: both_loopbacks(), phone_door: None, program: binary(), child: None };
    service.start();
    let refused = service.get("/", None);
    assert_eq!(refused.status, 503);
    assert!(refused.text().contains("waiting"), "{}", refused.text());
    assert_ne!(finish(service.child.take().unwrap(), 10).code, EXIT_OK);
    assert!(asked.try_wait().unwrap().is_none(), "the question still waits");
    let _ = asked.kill();
    let _ = asked.wait();
}

fn half_of_the_address_is_refused() {
    let desk = Desk::new();
    let mut listeners = both_loopbacks();
    listeners.pop();
    let login = desk.home().join("login");
    std::fs::create_dir_all(desk.home()).unwrap();
    std::fs::write(&login, "A".repeat(43)).unwrap();
    let mut service = ActivatedService { desk, listeners, phone_door: None, program: binary(), child: None };
    service.start();
    let refused = service.get("/", None);
    assert!(!login.exists(), "the other program can know the key");
    assert_eq!(refused.status, 503, "a program on ::1 would get the browsers");
    assert!(refused.text().contains("--port"), "{}", refused.text());
    assert_ne!(finish(service.child.take().unwrap(), 10).code, EXIT_OK);
    assert!(!service.desk.home().join("senpai.sock").exists());
}

fn open_says_how_to_sign_another_browser_in() {
    let service = ActivatedService::new();
    let bin = service.desk.tmp.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    for opener in ["open", "xdg-open"] {
        script(&bin.join(opener), "#!/bin/sh\n");
    }
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let open = || run(service.desk.command(&["open"]).env(NO_BROWSER_ENV, "0").env("PATH", &path));
    assert_eq!(open().stderr, "");
    let second = open();
    assert!(second.stderr.contains("another browser") && second.stderr.contains("url"), "{second:?}");
}

fn a_serve_without_a_socket_is_refused() {
    let desk = Desk::new();
    let done = run(&mut desk.command(&["serve", "--activated"]));
    assert_eq!(done.code, EXIT_ERROR);
    assert!(done.stderr.contains("senpai address"), "{done:?}");
    assert!(!desk.home().join("senpai.sock").exists() && !desk.home().join("login").exists());
}

pub fn address(desk: &Desk, args: &[&str]) -> Run {
    let mut command = desk.command(&[&["address"], args].concat());
    let path = format!("{}:/usr/bin:/bin", desk.tmp.path().join("tailscale").display());
    run(command.env("PATH", path).env("HOME", desk.tmp.path()).env(NO_BROWSER_ENV, "1"))
}

pub fn agent_file(desk: &Desk) -> Option<PathBuf> {
    let folder = std::fs::read_dir(desk.tmp.path().join("Library/LaunchAgents")).ok()?;
    folder.map(|entry| entry.unwrap().path()).next()
}

fn without_an_address_nothing_is_written() {
    let desk = Desk::new();
    let check = address(&desk, &["--check"]);
    assert_eq!((check.code, check.json()), (EXIT_NOT_APPROVED, json!({"state": "missing"})), "{check:?}");
    let remove = address(&desk, &["--remove"]);
    assert_eq!((remove.code, remove.json()), (EXIT_OK, json!({"state": "missing"})), "{remove:?}");
    assert!(agent_file(&desk).is_none() && !desk.home().join("address").exists());
    let opened = desk.ok(&["open"]);
    assert!(opened.get("address").is_none() && opened["url"].as_str().unwrap().ends_with("/work/"), "{opened}");
    run(&mut desk.command(&["serve", "--stop"]));
}

fn wrong_arguments_are_refused() {
    let desk = Desk::new();
    for args in [&["extra"][..], &["--port"], &["--port", "80"], &["--port", "x"], &["--port", "70000"], &["--check", "--remove"], &["--remove", "--port", "7000"]] {
        let refused = address(&desk, args);
        assert_eq!(refused.code, EXIT_ERROR, "{args:?}");
        assert!(refused.stderr.starts_with("usage: senpai address"), "{refused:?}");
    }
    assert!(address(&desk, &["--help"]).stdout.contains("--remove"));
    assert!(agent_file(&desk).is_none());
}

#[cfg(target_os = "macos")]
pub fn launchd() -> bool {
    // SAFETY: getuid has no preconditions.
    let domain = format!("gui/{}", unsafe { libc::getuid() });
    std::process::Command::new("launchctl").args(["print", &domain]).output().is_ok_and(|done| done.status.success())
}

/// The port after it is free too, for phones. The system gives ports from 49152
/// on to other tests at any time, so this one is below them.
#[cfg(target_os = "macos")]
pub fn free_port() -> String {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let is_free = |port: u16| ["127.0.0.1", "::1"].iter().all(|host| TcpListener::bind((*host, port)).is_ok());
    let ports = std::iter::repeat_with(|| 20000 + (std::process::id() * 64 + NEXT.fetch_add(2, Ordering::Relaxed)) % 20000);
    let mut ports = ports.map(|port| port as u16);
    ports.find(|port| is_free(*port) && is_free(port + 1)).unwrap().to_string()
}

#[cfg(target_os = "macos")]
pub struct Installed(pub Desk);

#[cfg(target_os = "macos")]
impl Drop for Installed {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.0.tmp.path().join("tailscale/fails"));
        let removed = address(&self.0, &["--remove"]);
        assert!(removed.code == EXIT_OK || std::thread::panicking(), "{removed:?}");
    }
}

#[cfg(target_os = "macos")]
fn launchd_starts_the_service_when_the_address_is_opened() {
    if !launchd() {
        return;
    }
    let installed = Installed(Desk::new());
    let desk = &installed.0;
    let port = free_port();
    let done = address(desk, &["--port", &port]);
    assert_eq!(done.code, EXIT_OK, "{done:?}");
    let url = format!("http://senpai.localhost:{port}/");
    assert_eq!(done.json(), json!({"address": url, "state": "current"}));
    let check = address(desk, &["--check"]);
    assert_eq!((check.code, check.json()), (EXIT_OK, json!({"address": url, "state": "current"})));
    let socket = desk.home().join("senpai.sock");
    let sleeping = |what: &str| {
        run(&mut desk.command(&["serve", "--stop"]));
        assert!(!socket.exists(), "{what}");
    };
    sleeping("no service runs until someone needs it");

    let page = || http_raw(&format!("127.0.0.1:{port}"), format!("GET / HTTP/1.1\r\nHost: senpai.localhost:{port}\r\nConnection: close\r\n\r\n").as_bytes());
    assert_eq!(page().status, 200);
    assert!(socket.exists(), "opening the address started it");
    sleeping("it stops");
    assert_eq!(page().status, 200, "the address still works");
    sleeping("it stops again");

    let opened = desk.ok(&["open"]);
    assert_eq!(opened["address"], json!(url), "a command starts the same service");
    assert!(opened["url"].as_str().unwrap().starts_with(&format!("{url}sign-in/")));

    let again = address(desk, &[]);
    assert_eq!((again.code, again.json()["address"].clone()), (EXIT_OK, json!(url)), "it keeps the port: {again:?}");
    assert!(desk.home().join("login").exists(), "and the sign-ins");

    let agent = agent_file(desk).expect("an agent file");
    assert_eq!(address(desk, &["--remove"]).json(), json!({"state": "missing"}));
    assert!(!agent.exists() && !desk.home().join("address").exists() && !desk.home().join("login").exists());
    assert!(std::net::TcpStream::connect(format!("127.0.0.1:{port}")).is_err(), "nothing listens");
    assert!(desk.ok(&["open"]).get("address").is_none(), "senpai works as before");
    run(&mut desk.command(&["serve", "--stop"]));
}

#[cfg(target_os = "macos")]
fn an_address_that_cannot_work_is_not_set_up() {
    if !launchd() {
        return;
    }
    let installed = Installed(Desk::new());
    let desk = &installed.0;
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    let busy = address(desk, &["--port", &taken.local_addr().unwrap().port().to_string()]);
    assert_eq!(busy.code, EXIT_ERROR);
    assert!(busy.stderr.contains("--port"), "it says what to do: {busy:?}");

    let mut command = desk.command(&["ask", "--question", "Which color?"]);
    let mut asked = spawn(command.env(INBOX_ENV, "1").env(NO_BROWSER_ENV, "1"));
    wait_for(10.0, "the question", || (!desk.ok(&["inbox", "--json"])["items"].as_array().unwrap().is_empty()).then_some(()));
    let waiting = address(desk, &["--port", &free_port()]);
    assert_eq!(waiting.code, EXIT_ERROR);
    assert!(waiting.stderr.contains("waiting"), "{waiting:?}");
    assert!(asked.try_wait().unwrap().is_none(), "the question still waits");
    let _ = asked.kill();
    let _ = asked.wait();
    assert!(agent_file(desk).is_none() && !desk.home().join("address").exists());

    let port = free_port();
    assert_eq!(address(desk, &["--port", &port]).code, EXIT_OK);
    let agent = agent_file(desk).unwrap();
    write(&agent, "<plist>mine</plist>");
    let foreign = address(desk, &[]);
    assert_eq!(foreign.code, EXIT_ERROR);
    assert_eq!(read(&agent), "<plist>mine</plist>", "{foreign:?}");
    std::fs::remove_file(&agent).unwrap();
    assert_eq!(address(desk, &["--check"]).json()["state"], json!("stale"));
}

#[cfg(target_os = "macos")]
fn a_failed_change_keeps_the_old_address() {
    if !launchd() {
        return;
    }
    let installed = Installed(Desk::new());
    let desk = &installed.0;
    let port = free_port();
    assert_eq!(address(desk, &["--port", &port]).code, EXIT_OK);
    let login = read(&desk.home().join("login"));
    let still_works = || {
        let check = address(desk, &["--check"]);
        assert_eq!(check.json(), json!({"address": format!("http://senpai.localhost:{port}/"), "state": "current"}));
        assert_eq!(read(&desk.home().join("login")), login);
        assert_eq!(get(&format!("http://127.0.0.1:{port}/senpai-diagram/")).status, 200);
    };
    let taken = TcpListener::bind("[::1]:0").unwrap();
    let refused = address(desk, &["--port", &taken.local_addr().unwrap().port().to_string()]);
    assert_eq!(refused.code, EXIT_ERROR, "a port that is taken only on ::1: {refused:?}");
    still_works();

    let command = |args: &[&str]| {
        let mut command = desk.command(args);
        command.env("HOME", desk.tmp.path()).env(NO_BROWSER_ENV, "1").env(INBOX_ENV, "1");
        command
    };
    for pause in [0, 40, 80, 120] {
        let again = spawn(&mut command(&["address"]));
        std::thread::sleep(std::time::Duration::from_millis(pause));
        let mut asked = spawn(&mut command(&["ask", "--question", "Which color?"]));
        let again = finish(again, 30);
        assert!(again.code == EXIT_OK || again.stderr.contains("waiting"), "{again:?}");
        wait_for(15.0, "the question", || (!desk.ok(&["inbox", "--json"])["items"].as_array().unwrap().is_empty()).then_some(()));
        still_works();
        let _ = asked.kill();
        let _ = asked.wait();
        wait_for(5.0, "an empty inbox", || desk.ok(&["inbox", "--json"])["items"].as_array().unwrap().is_empty().then_some(()));
    }
}

#[cfg(target_os = "macos")]
fn another_build_still_gets_its_service() {
    if !launchd() {
        return;
    }
    let installed = Installed(Desk::new());
    let desk = &installed.0;
    assert_eq!(address(desk, &["--port", &free_port()]).code, EXIT_OK);
    let other = desk.tmp.path().join("senpai-other");
    // A copy made by the system keeps the time of the file, which is the build ID.
    std::fs::write(&other, std::fs::read(binary()).unwrap()).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&other, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut command = std::process::Command::new(&other);
    command.arg("inbox");
    isolate(&mut command);
    let done = run(command.env(HOME_ENV, desk.home()).env(NO_BROWSER_ENV, "1"));
    assert_eq!((done.code, &done.json()["pending"]), (EXIT_OK, &json!(0)), "{done:?}");
    assert!(desk.ok(&["open"]).get("address").is_some(), "the build of the address gets the address back");
}

#[cfg(target_os = "macos")]
fn a_taken_address_is_reported_and_gets_a_new_key() {
    if !launchd() {
        return;
    }
    let cases: [&'static [&str]; 2] = [&["::1"], &["::1", "127.0.0.1"]];
    let runs = cases.map(|hosts| std::thread::spawn(move || take_the_address(hosts)));
    for run in runs {
        run.join().unwrap();
    }
}

#[cfg(target_os = "macos")]
fn take_the_address(hosts: &[&str]) {
    let installed = Installed(Desk::new());
    let desk = &installed.0;
    let port = free_port();
    assert_eq!(address(desk, &["--port", &port]).code, EXIT_OK);
    let login = desk.home().join("login");
    let key = read(&login);
    assert_eq!(address(desk, &[]).code, EXIT_OK);
    assert_eq!(read(&login), key, "a setup of an address that works signs nobody out");

    let folder = desk.tmp.path().join("Library/LaunchAgents");
    let agent = std::fs::read_dir(folder).unwrap().next().unwrap().unwrap().path();
    let launchctl = |action: &str| {
        // SAFETY: getuid has no preconditions.
        let domain = format!("gui/{}", unsafe { libc::getuid() });
        std::process::Command::new("/bin/launchctl").args([action, &domain, agent.to_str().unwrap()]).output().unwrap();
    };
    launchctl("bootout");
    let port_number: u16 = port.parse().unwrap();
    let taken = wait_for(10.0, "the port", || hosts.iter().map(|host| TcpListener::bind((*host, port_number)).ok()).collect::<Option<Vec<_>>>());
    launchctl("bootstrap");

    let url = format!("http://senpai.localhost:{port}/");
    let check = address(desk, &["--check"]);
    assert_eq!((check.code, check.json()), (EXIT_NOT_APPROVED, json!({"address": url, "state": "blocked"})), "{hosts:?}");
    let refused = address(desk, &[]);
    assert_eq!(refused.code, EXIT_ERROR);
    assert!(refused.stderr.contains("another program uses port") && !refused.stderr.contains("as before"), "{refused:?}");
    assert!(!login.exists(), "{hosts:?}: the other program can know the key");

    drop(taken);
    let again = address(desk, &[]);
    assert_eq!((again.code, again.json()), (EXIT_OK, json!({"address": url, "state": "current"})), "{again:?}");
    assert_ne!(read(&login), key);
}
