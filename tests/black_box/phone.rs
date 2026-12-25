use std::sync::Mutex;
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;

use p256::ecdsa::SigningKey;

use crate::address::ActivatedService;
use crate::phone_acts::{FaceId, UNLOCKED};
use crate::support::*;
use crate::work::Desk;

pub const TESTS: &[(&str, fn())] = &[
    ("a_phone_without_a_code_sees_nothing", a_phone_without_a_code_sees_nothing),
    ("a_code_adds_a_phone_once", a_code_adds_a_phone_once),
    ("wrong_codes_end_the_code", wrong_codes_end_the_code),
    ("a_removed_phone_sees_nothing", a_removed_phone_sees_nothing),
    ("a_phone_without_face_id_opens_nothing", a_phone_without_face_id_opens_nothing),
    ("a_file_of_a_task_needs_an_address_of_its_phone", a_file_of_a_task_needs_an_address_of_its_phone),
    ("a_phone_gets_no_attached_markdown_with_a_key", a_phone_gets_no_attached_markdown_with_a_key),
    ("a_phone_reads_the_documents_without_a_key", a_phone_reads_the_documents_without_a_key),
    ("a_look_from_a_phone_changes_nothing_on_the_computer", a_look_from_a_phone_changes_nothing_on_the_computer),
    ("the_two_doors_do_not_share_a_key", the_two_doors_do_not_share_a_key),
    ("a_damaged_list_of_phones_lets_nobody_in", a_damaged_list_of_phones_lets_nobody_in),
    ("a_phone_that_reads_nothing_does_not_open_a_review", a_phone_that_reads_nothing_does_not_open_a_review),
    ("a_failed_setup_leaves_nothing", a_failed_setup_leaves_nothing),
    ("a_computer_with_a_new_name_needs_a_new_setup", a_computer_with_a_new_name_needs_a_new_setup),
    ("a_removal_waits_for_other_changes", a_removal_waits_for_other_changes),
    ("an_address_that_another_program_took_forgets_the_phones", an_address_that_another_program_took_forgets_the_phones),
    ("a_list_that_cannot_be_read_stops_the_address", a_list_that_cannot_be_read_stops_the_address),
    ("a_phone_door_that_another_program_took_forgets_the_phones", a_phone_door_that_another_program_took_forgets_the_phones),
    ("a_phone_needs_a_safe_tailscale_address", a_phone_needs_a_safe_tailscale_address),
    ("the_page_can_use_another_port", the_page_can_use_another_port),
    ("a_port_that_is_not_free_stays_as_it_is", a_port_that_is_not_free_stays_as_it_is),
    ("a_page_of_another_program_on_the_port_for_phones_stays", a_page_of_another_program_on_the_port_for_phones_stays),
    ("a_list_without_phones_gets_no_advice_that_senpai_refuses", a_list_without_phones_gets_no_advice_that_senpai_refuses),
    ("phones_keep_their_port", phones_keep_their_port),
    ("a_removal_ends_only_the_page_for_phones", a_removal_ends_only_the_page_for_phones),
    ("a_removal_with_a_damaged_list_and_no_door_leaves_tailscale_as_it_is", a_removal_with_a_damaged_list_and_no_door_leaves_tailscale_as_it_is),
    ("a_removal_with_no_door_leaves_tailscale_as_it_is", a_removal_with_no_door_leaves_tailscale_as_it_is),
    ("the_end_of_the_address_with_no_door_leaves_tailscale_as_it_is", the_end_of_the_address_with_no_door_leaves_tailscale_as_it_is),
    ("a_removal_with_no_door_and_no_page_on_its_port_is_silent", a_removal_with_no_door_and_no_page_on_its_port_is_silent),
    ("an_add_without_the_door_refuses_a_page_that_uses_its_port", an_add_without_the_door_refuses_a_page_that_uses_its_port),
    ("a_removal_forgets_the_phones_when_the_service_hangs", a_removal_forgets_the_phones_when_the_service_hangs),
    ("a_removal_that_failed_ends_a_code_that_waits", a_removal_that_failed_ends_a_code_that_waits),
    ("a_code_from_before_a_removal_stays_dead", a_code_from_before_a_removal_stays_dead),
    ("a_removal_that_is_not_complete_refuses_an_add", a_removal_that_is_not_complete_refuses_an_add),
    ("an_add_that_a_removal_overtook_gives_no_code", an_add_that_a_removal_overtook_gives_no_code),
    ("the_end_of_the_address_ends_the_page_that_the_service_holds", the_end_of_the_address_ends_the_page_that_the_service_holds),
    ("a_socket_without_an_address_is_no_door", a_socket_without_an_address_is_no_door),
    ("a_list_with_a_wrong_port_lets_nobody_in", a_list_with_a_wrong_port_lets_nobody_in),
    ("wrong_arguments_are_refused", wrong_arguments_are_refused),
    #[cfg(target_os = "macos")]
    ("launchd_opens_the_phone_door", launchd_opens_the_phone_door),
    #[cfg(target_os = "macos")]
    ("a_removal_forgets_the_phones_with_a_foreign_agent_file", a_removal_forgets_the_phones_with_a_foreign_agent_file),
    #[cfg(target_os = "macos")]
    ("a_setup_of_the_address_opens_no_door_for_phones", a_setup_of_the_address_opens_no_door_for_phones),
    #[cfg(target_os = "macos")]
    ("a_setup_says_when_another_program_has_the_port_for_phones", a_setup_says_when_another_program_has_the_port_for_phones),
    #[cfg(target_os = "macos")]
    ("the_port_stays_taken_until_the_sharing_ends", the_port_stays_taken_until_the_sharing_ends),
    #[cfg(target_os = "macos")]
    ("a_removal_ends_the_sharing_of_a_setup_that_is_not_complete", a_removal_ends_the_sharing_of_a_setup_that_is_not_complete),
    #[cfg(target_os = "macos")]
    ("an_address_that_was_down_forgets_the_phones", an_address_that_was_down_forgets_the_phones),
];

pub const HOST: &str = "desk.example.ts.net";
pub const NEEDS_FACE_ID: &str = "needs Face ID";

pub struct Tailscale(pub PathBuf);

impl Tailscale {
    pub fn new(desk: &Desk) -> Self {
        let dir = desk.tmp.path().join("tailscale");
        std::fs::create_dir(&dir).unwrap();
        let fake = Self(dir);
        fake.status(json!({"BackendState": "Running", "Self": {"DNSName": format!("{HOST}.")}, "CertDomains": [HOST]}));
        fake.serves(json!({}));
        let exe = shell_quote(&std::env::current_exe().unwrap().to_string_lossy());
        let body = r#"#!/bin/sh
cd "$(dirname "$0")" || exit 1
echo "$*" >> calls
if [ -e hangs ]; then sleep 60 & echo $! > hanging; wait; fi
if [ -e fails ]; then
  case "$*" in $(cat fails)) echo "tailscaled does not answer" >&2; exit 1 ;; esac
fi
case "$*" in
  "status --json")
    echo "$TAILSCALE_BE_CLI" > as-command
    if [ -e leaves ]; then sleep 60 & echo $! > hanging; fi
    cat status.json ;;
  "serve status --json") cat serve.json ;;
  "serve --bg --https="*" http://127.0.0.1:"*)
    if [ -e slow ]; then touch serving; sleep 2; fi
    if [ -e asks ]; then echo $$ > asking; exec sleep 60; fi
    exec EXE ROLE "$@" ;;
  "serve --https="*" off") exec EXE ROLE "$@" ;;
  *) echo "unexpected: $*" >&2; exit 1 ;;
esac
"#;
        script(&fake.0.join("tailscale"), &body.replace("EXE", &exe).replace("ROLE", &format!("{}tailscale", crate::fakes::ROLE_FLAG)));
        fake
    }

    /// The program of the Tailscale app comes with a script like this one.
    pub fn is_started_by_a_script(&self) {
        std::fs::rename(self.0.join("tailscale"), self.0.join("real")).unwrap();
        script(&self.0.join("tailscale"), "#!/bin/sh\n\"$(dirname \"$0\")/real\" \"$@\"\n");
    }

    pub fn asks_the_person(&self) {
        write(&self.0.join("asks"), "");
    }

    pub fn is_asking(&self) -> bool {
        let pid: libc::pid_t = wait_for(10.0, "the question", || std::fs::read_to_string(self.0.join("asking")).ok()?.trim().parse().ok());
        // SAFETY: signal 0 only asks if the process exists.
        unsafe { libc::kill(pid, 0) == 0 }
    }

    /// The commands that match the shell pattern `calls` fail from now on.
    pub fn fails(&self, calls: Option<&str>) {
        let file = self.0.join("fails");
        match calls {
            Some(calls) => write(&file, calls),
            None => std::fs::remove_file(file).unwrap(),
        }
    }

    pub fn status(&self, value: Value) {
        write(&self.0.join("status.json"), &value.to_string());
    }

    pub fn serves(&self, value: Value) {
        write(&self.0.join("serve.json"), &value.to_string());
    }

    pub fn served(&self) -> String {
        read(&self.0.join("serve.json"))
    }

    pub fn phone(&self, desk: &Desk, args: &[&str]) -> Run {
        run(self.command(desk, &[&["phone"], args].concat()))
    }

    pub fn command<'a>(&self, desk: &Desk, args: &[&str]) -> &'a mut Command {
        let path = format!("{}:/usr/bin:/bin", self.0.display());
        let command = Box::leak(Box::new(desk.command(args)));
        command.env("PATH", path).env("HOME", desk.tmp.path()).env(NO_BROWSER_ENV, "1")
    }
}

pub struct Phones {
    pub service: ActivatedService,
    pub host: String,
    pub tailscale: Tailscale,
    passkeys_and_live_keys: Mutex<HashMap<String, (SigningKey, String)>>,
}

impl Phones {
    pub fn new() -> Self {
        Self::of(Desk::new())
    }

    pub fn of(desk: Desk) -> Self {
        let tailscale = Tailscale::new(&desk);
        Self { service: ActivatedService::with_phone_door(desk), host: HOST.into(), tailscale, passkeys_and_live_keys: Mutex::default() }
    }

    pub fn at_port(port: u16) -> Self {
        let phones = Self::new();
        Self { host: format!("{HOST}:{port}"), ..phones }
    }

    fn port(&self) -> u16 {
        self.service.phone_door.as_ref().unwrap().local_addr().unwrap().port()
    }

    pub fn call_as(&self, headers: &[(&str, &str)], method: &str, path: &str, body: &str) -> Response {
        self.call_slowly(headers, method, path, body, || ())
    }

    pub fn call_slowly(&self, headers: &[(&str, &str)], method: &str, path: &str, body: &str, before_body: impl FnOnce()) -> Response {
        let mut text = format!("{method} {path} HTTP/1.1\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
        for (name, value) in headers {
            text.push_str(&format!("{name}: {value}\r\n"));
        }
        let cookie = headers.iter().find(|(name, _)| *name == "Cookie").map_or("", |(_, cookie)| cookie);
        if let Some((_, key)) = self.passkeys_and_live_keys.lock().unwrap().get(cookie).filter(|_| !headers.iter().any(|(name, _)| *name == UNLOCKED)) {
            text.push_str(&format!("{UNLOCKED}: {key}\r\n"));
        }
        http_in_parts(&format!("127.0.0.1:{}", self.port()), format!("{text}\r\n").as_bytes(), before_body, body.as_bytes())
    }

    pub fn call(&self, cookie: &str, method: &str, path: &str, body: &str) -> Response {
        self.call_as(&[("Host", &self.host), ("Tailscale-User-Login", "ada@example.com"), ("Cookie", cookie)], method, path, body)
    }

    pub fn get(&self, cookie: &str, path: &str) -> Response {
        self.call(cookie, "GET", path, "")
    }

    pub fn command(&self, args: &[&str]) -> Run {
        self.tailscale.phone(&self.service.desk, args)
    }

    pub fn new_code(&self, name: &str) -> String {
        let mut args = vec!["add", name];
        if let Some((_, port)) = self.host.split_once(':').filter(|_| !self.list().exists()) {
            args.extend(["--port", port]);
        }
        let done = self.command(&args);
        assert_eq!(done.code, EXIT_OK, "{done:?}");
        assert_eq!(done.json()["address"], json!(format!("https://{}/", self.host)));
        done.json()["code"].as_str().expect("a code").to_string()
    }

    pub fn send_code(&self, code: &str) -> Response {
        self.call("", "POST", "/phone/code", &json!({"code": code}).to_string())
    }

    pub fn add(&self, name: &str) -> String {
        let seed = 100 + self.passkeys_and_live_keys.lock().unwrap().len() as u8;
        FaceId::add(self, name, seed).cookie
    }

    pub fn keep_unlocked(&self, phone: &FaceId) {
        let key = phone.unlock(self);
        self.passkeys_and_live_keys.lock().unwrap().insert(phone.cookie.clone(), (phone.key.clone(), key));
    }

    pub fn unlock_again(&self) {
        let phones: Vec<_> = self.passkeys_and_live_keys.lock().unwrap().drain().map(|(cookie, (key, _))| FaceId { cookie, key }).collect();
        let is_added = |phone: &&FaceId| self.get(&phone.cookie, "/api/works").status != 401;
        phones.iter().filter(is_added).for_each(|phone| self.keep_unlocked(phone));
    }

    pub fn add_without_face_id(&self, name: &str) -> String {
        self.add_with_code(name).0
    }

    pub fn add_with_code(&self, name: &str) -> (String, String) {
        let code = self.new_code(name);
        let answer = self.send_code(&code);
        assert_eq!(answer.status, 204, "{}", answer.text());
        (answer.header("Set-Cookie").expect("a cookie").split(';').next().unwrap().to_string(), code)
    }

    pub fn list(&self) -> PathBuf {
        self.service.desk.home().join("phones")
    }
}

fn a_phone_without_a_code_sees_nothing() {
    let phones = Phones::new();
    phones.new_code("pocket");
    for cookie in ["", "__Host-senpai=", "__Host-senpai=wrong"] {
        let page = phones.get(cookie, "/");
        assert_eq!(page.status, 200);
        assert!(page.text().contains("Add this phone") && !page.text().contains("id=\"app\""), "{}", page.text());
        for path in ["/api/works", "/api/find/cups", "/inbox/api/items", "/api/running", "/inbox/api/works/build-with-ai/1"] {
            let refused = phones.get(cookie, path);
            assert_eq!(refused.status, 401, "{path}");
            assert!(!refused.text().contains("Build with AI"));
        }
    }
    let manifest = phones.get("", "/phone/manifest.json");
    assert_eq!((manifest.status, &manifest.json()["display"]), (200, &json!("standalone")));
    assert!(phones.get("", "/phone/icon.png").body.starts_with(b"\x89PNG"));
}

fn a_code_adds_a_phone_once() {
    let phones = Phones::new();
    let code = phones.new_code("pocket");
    assert!(code.len() == 6 && !code.contains(['0', 'O', '1', 'I', 'L']), "{code}");
    let answer = phones.send_code(&format!(" {} ", code.to_lowercase()));
    assert_eq!(answer.status, 204, "{}", answer.text());
    let cookie = answer.header("Set-Cookie").unwrap().to_string();
    for part in ["__Host-senpai=", "Secure", "HttpOnly", "SameSite=Strict", "Path=/", "Max-Age="] {
        assert!(cookie.contains(part), "{cookie}");
    }
    let cookie = cookie.split(';').next().unwrap();
    assert_eq!(phones.send_code(&code).status, 403, "a code works once");

    let known = phones.get(&format!("theme=dark; {cookie}"), "/api/works");
    assert!(known.status == 403 && known.text().contains(NEEDS_FACE_ID), "{}", known.text());
    let pocket = phones.add("tablet");
    assert_eq!(phones.get(&pocket, "/api/works").json()["works"][0]["title"], json!("Build with AI"));
    let page = phones.get(&pocket, "/").text();
    assert!(page.contains("id=\"app\"") && page.contains("data-phone") && page.contains("/phone/manifest.json"), "{page}");
    assert!(!phones.service.get("/", None).text().contains("<html lang=\"en\" data-phone"), "the page of the computer stays the same");

    use std::os::unix::fs::PermissionsExt;
    assert_eq!(std::fs::metadata(phones.list()).unwrap().permissions().mode() & 0o777, 0o600);
    let key = cookie.split_once('=').unwrap().1;
    assert!(!read(&phones.list()).contains(key), "the file does not hold the key itself");
    let listed = phones.command(&["list"]);
    assert_eq!(listed.json()["phones"][0]["name"], json!("pocket"));
    assert!(!listed.stdout.contains("key"), "{listed:?}");
    assert_eq!(phones.command(&["add", "pocket"]).code, EXIT_ERROR, "a name is for one phone");
}

fn wrong_codes_end_the_code() {
    let phones = Phones::new();
    let code = phones.new_code("pocket");
    for wrong in ["", "222222", "2222222222", "é", "333333"] {
        assert_eq!(phones.send_code(wrong).status, 403, "{wrong}");
    }
    assert_eq!(phones.send_code(&code).status, 403, "nobody can try codes until one works");
    let old = phones.new_code("pocket");
    let new = phones.new_code("pocket");
    assert_eq!(phones.send_code(&old).status, 403, "a new code replaces the old one");
    assert_eq!(phones.send_code(&new).status, 204);
    for body in ["", "[]", "{}", "{\"code\": 5}"] {
        assert_eq!(phones.call("", "POST", "/phone/code", body).status, 400, "{body}");
    }
}

fn a_removed_phone_sees_nothing() {
    let mut phones = Phones::new();
    let (lost, kept) = (phones.add("lost"), phones.add("kept"));
    assert_eq!(phones.command(&["remove", "lost"]).code, EXIT_OK);
    assert_eq!(phones.get(&lost, "/api/works").status, 401, "at once, while the service runs");
    assert_eq!(phones.get(&kept, "/api/works").status, 200);
    let unknown = phones.command(&["remove", "lost"]);
    assert!(unknown.code == EXIT_ERROR && unknown.stderr.contains("kept"), "{unknown:?}");
    phones.service.stop();
    phones.service.start();
    phones.unlock_again();
    assert_eq!(phones.get(&kept, "/api/works").status, 200, "a restart keeps the phones");
}

fn a_file_of_a_task_needs_an_address_of_its_phone() {
    let phones = Phones::new();
    let (lost, kept) = (phones.add("lost"), phones.add("kept"));
    let desk = &phones.service.desk;
    let drawing = desk.tmp.path().join("drawing.html");
    write(&drawing, "<p>cups</p>");
    desk.ok(&["task", "add", "Cups"]);
    desk.ok(&["task", "attach", "1", drawing.to_str().unwrap()]);
    let url = |page: Response| page.json()["files"][0]["url"].as_str().expect("a file").to_string();
    let task = "/api/works/build-with-ai/1";
    let of_computer = url(phones.service.get(task, Some(&phones.service.sign_in())));
    let (of_lost, of_kept) = (url(phones.get(&lost, task)), url(phones.get(&kept, task)));
    let is_shown = |url: &str| phones.get("", url).text().contains("cups");
    assert!(is_shown(&of_lost) && is_shown(&of_kept), "a sandboxed file loads its images and scripts without the cookie");
    assert!(!is_shown(&of_computer) && !phones.get(&kept, &of_computer).text().contains("cups"));
    assert_eq!(phones.command(&["remove", "lost"]).code, EXIT_OK);
    assert!(!is_shown(&of_lost) && is_shown(&of_kept));
}

fn a_phone_gets_no_attached_markdown_with_a_key() {
    let phones = Phones::new();
    let cookie = phones.add("pocket");
    let desk = &phones.service.desk;
    let key = ["-----BEGIN ", "PRIVATE KEY-----"].concat();
    for (name, text) in [("cups.md", "Sell cups.\n"), ("server.md", &format!("Sell cups.\n\n{key}\nabc\n"))] {
        write(&desk.tmp.path().join(name), text);
    }
    desk.ok(&["task", "add", "Cups"]);
    desk.ok(&["task", "attach", "1", "cups.md", "server.md"]);
    let task = "/api/works/build-with-ai/1";
    let signed_in = phones.service.sign_in();
    for (name, on_phone) in [("cups.md", 200), ("server.md", 403)] {
        let address = format!("{task}/{name}");
        assert_eq!(phones.service.get(&address, None).status, 401, "{name}");
        assert!(phones.service.get(&address, Some(&signed_in)).text().contains("Sell cups."), "{name}");
        assert_eq!(phones.get("", &address).status, 401, "{name}");
        let files = phones.get(&cookie, task).json()["files"].clone();
        let raw = files.as_array().unwrap().iter().find(|file| file["name"] == name).unwrap()["url"].as_str().unwrap().to_string();
        for answer in [phones.get(&cookie, &address), phones.get("", &raw)] {
            assert_eq!((answer.status, answer.text().contains("Sell cups.")), (on_phone, on_phone == 200), "{name}");
            assert_eq!(answer.text().contains("your computer"), on_phone == 403, "{}", answer.text());
        }
    }
}

fn a_phone_reads_the_documents_without_a_key() {
    let mut phones = Phones::new();
    let desk = &phones.service.desk;
    let notes = desk.tmp.path().join("notes");
    let token = ["gh", "p_a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8"].concat();
    write(&notes.join("cups.md"), "# Cups\n\nSell cups.\n");
    write(&notes.join("server.md"), &format!("# {token}\n\nSell cups.\n"));
    desk.configure(&format!("folders: [\"{}\"]\n", notes.display()));
    phones.service.stop();
    phones.service.start();
    let (cookie, key) = (phones.add("pocket"), phones.service.sign_in());
    let address = |name: &str| format!("/api/documents{}/{name}", notes.display());
    for path in ["/api/documents".to_string(), address("cups.md")] {
        assert_eq!((phones.get("", &path).status, phones.service.get(&path, None).status), (401, 401), "{path}");
        assert_eq!(phones.call(&cookie, "POST", &path, "{}").status, 403, "{path}");
    }
    let list = phones.get(&cookie, "/api/documents");
    assert!(list.status == 200 && list.text().contains("\"title\":\"Cups\"") && !list.text().contains(&token), "{}", list.text());
    assert!(phones.service.get("/api/documents", Some(&key)).text().contains(&token));
    assert!(phones.get(&cookie, &address("cups.md")).text().contains("Sell cups."));
    let refused = phones.get(&cookie, &address("server.md"));
    assert!(refused.status == 403 && refused.text().contains("your computer") && !refused.text().contains("Sell cups."), "{}", refused.text());
    assert_eq!(phones.service.get(&address("server.md"), Some(&key)).status, 200);
    let search = "/api/search?q=sell%20cups";
    assert_eq!((phones.get("", search).status, phones.service.get(search, None).status), (401, 401));
    assert_eq!(phones.call(&cookie, "POST", search, "{}").status, 403);
    let found = phones.get(&cookie, search);
    assert!(found.status == 200 && found.json()["total"] == 1 && !found.text().contains("server.md") && !found.text().contains(&token), "{}", found.text());
    assert_eq!(phones.service.get(search, Some(&key)).json()["total"], 2);
}

pub fn waiting_review(phones: &Phones) -> (std::process::Child, String, String) {
    let desk = &phones.service.desk;
    let note = desk.tmp.path().join("plan.md");
    write(&note, "# Plan\n\nSell cups.\n");
    let mut command = desk.command(&["review-doc", "--criterion", "approve the plan", "--doc"]);
    let review = spawn(command.arg(&note).env(INBOX_ENV, "1").env(REVIEWER_ENV, "html").env(NO_BROWSER_ENV, "1"));
    let key = phones.service.sign_in();
    let path = wait_for(10.0, "the review", || {
        phones.service.get("/inbox/api/items", Some(&key)).json()["items"][0]["url"].as_str().map(str::to_string)
    });
    (review, path, key)
}

fn a_phone_without_face_id_opens_nothing() {
    let phones = Phones::new();
    let cookie = phones.add_without_face_id("pocket");
    let (mut review, path, key) = waiting_review(&phones);
    for page in ["/", "/inbox/", path.as_str(), "/phone/again"] {
        let page = phones.get(&cookie, page).text();
        assert!(page.contains("<h1>This phone needs Face ID</h1>") && !page.contains("id=\"app\""), "{page}");
    }
    let unlocked = phones.add("tablet");
    assert!(phones.get(&unlocked, &format!("{path}api/doc")).text().contains("Sell cups."));
    assert_eq!(phones.get("", &format!("{path}api/doc")).status, 401, "the address of a review is not enough");
    for path in ["/inbox/api/items", "/api/works", "/api/phones", &format!("{path}api/doc")] {
        let refused = phones.get(&cookie, path);
        assert!(refused.status == 403 && refused.text().contains(NEEDS_FACE_ID), "{path}: {}", refused.text());
    }

    let approve = json!({"decision": "approve", "annotations": []}).to_string();
    for (path, body) in [
        (format!("{path}api/doc-decision"), approve.as_str()),
        (format!("{path}api/decision"), approve.as_str()),
        (format!("{path}api/closing?page=1"), ""),
        ("/inbox/api/answer".into(), "{}"),
        ("/api/running/stop".into(), "{}"),
        ("/api/running/keep".into(), "{}"),
    ] {
        let refused = phones.call(&cookie, "POST", &path, body);
        assert_eq!(refused.status, 403, "{path}");
        assert!(refused.text().contains(NEEDS_FACE_ID), "{}", refused.text());
    }
    std::thread::sleep(std::time::Duration::from_secs(1));
    assert!(review.try_wait().unwrap().is_none(), "the review still waits");
    assert_eq!(phones.service.get("/inbox/api/items", Some(&key)).json()["items"].as_array().unwrap().len(), 1);
    review.kill().unwrap();
    review.wait().unwrap();
}

fn a_look_from_a_phone_changes_nothing_on_the_computer() {
    let phones = Phones::new();
    let cookie = phones.add("pocket");
    let bin = phones.service.desk.tmp.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    for opener in ["open", "xdg-open"] {
        script(&bin.join(opener), "#!/bin/sh\n");
    }
    let look = || ["visible", "hidden", "review"].map(|state| assert_eq!(phones.get(&cookie, &format!("/api/works?page={state}")).status, 200));
    look();
    let path = format!("{}:/usr/bin:/bin", bin.display());
    let open = || run(phones.service.desk.command(&["open"]).env(NO_BROWSER_ENV, "0").env("PATH", &path)).stderr;
    assert_eq!(open(), "", "a page on a phone is not the page on the computer");
    assert_eq!(phones.get(&cookie, "/api/closed").status, 204);
    assert!(open().contains("already open"), "and it does not close that one");

    let key = phones.service.sign_in();
    assert_eq!(phones.service.get("/api/closed", Some(&key)).status, 204);
    look();
    let desk = &phones.service.desk;
    let (note, opened) = (desk.tmp.path().join("plan.md"), desk.tmp.path().join("opened"));
    write(&note, "# Plan\n");
    for opener in ["open", "xdg-open", "osascript"] {
        script(&bin.join(opener), &format!("#!/bin/sh\necho \"$0 $1\" >> '{}'\n", opened.display()));
    }
    let mut command = desk.command(&["review-doc", "--criterion", "approve the plan", "--doc"]);
    command.arg(&note).env(INBOX_ENV, "1").env(REVIEWER_ENV, "html").env(NO_BROWSER_ENV, "0").env("PATH", &path);
    let mut review = spawn(&mut command);
    let shown = wait_for(10.0, "the review", || std::fs::read_to_string(&opened).ok().filter(|text| text.ends_with('\n')));
    assert!(shown.contains("open http://"), "the inbox on a phone is not the one on the computer: {shown}");
    review.kill().unwrap();
    review.wait().unwrap();
}

fn a_phone_that_reads_nothing_does_not_open_a_review() {
    let phones = Phones::new();
    let cookie = phones.add_without_face_id("pocket");
    let desk = &phones.service.desk;
    let note = desk.tmp.path().join("plan.md");
    write(&note, "# Plan\n");
    let mut command = desk.command(&["review-doc", "--criterion", "approve the plan", "--doc"]);
    command.arg(&note).env(INBOX_ENV, "1").env(REVIEWER_ENV, "html").env(NO_BROWSER_ENV, "1").env(IDLE_ENV, "2");
    let review = spawn(&mut command);
    let key = phones.service.sign_in();
    let path = wait_for(10.0, "the review", || {
        phones.service.get("/inbox/api/items", Some(&key)).json()["items"][0]["url"].as_str().map(str::to_string)
    });
    let unlocked = phones.add("tablet");
    assert_eq!(phones.get(&unlocked, &path).status, 200, "the page holds nothing of the review");
    assert_eq!(phones.get(&cookie, &format!("{path}api/doc")).status, 403);
    assert_ne!(finish(review, 15).code, EXIT_OK, "nobody opened it on the computer, so it ends");
}

fn a_failed_setup_leaves_nothing() {
    let phones = Phones::new();
    phones.tailscale.fails(Some("serve --bg*"));
    let failed = phones.command(&["add"]);
    assert!(failed.code == EXIT_ERROR && failed.stderr.contains("does not answer"), "{failed:?}");
    assert!(!phones.list().exists());
    phones.tailscale.fails(None);
    phones.add("pocket");
    let before = read(&phones.list());
    phones.tailscale.serves(json!({}));
    phones.tailscale.fails(Some("serve --bg*"));
    assert_eq!(phones.command(&["add", "tablet"]).code, EXIT_ERROR);
    assert_eq!(read(&phones.list()), before, "the phones from before stay");
}

fn a_computer_with_a_new_name_needs_a_new_setup() {
    let phones = Phones::new();
    phones.add("pocket");
    let before = read(&phones.list());
    phones.tailscale.status(json!({"BackendState": "Running", "Self": {"DNSName": "shop.example.ts.net."}, "CertDomains": ["shop.example.ts.net"]}));
    let refused = phones.command(&["add", "tablet"]);
    assert!(refused.code == EXIT_ERROR && refused.stderr.contains("senpai phone remove --all"), "{refused:?}");
    assert_eq!(read(&phones.list()), before);
}

fn a_removal_waits_for_other_changes() {
    let phones = Phones::new();
    phones.add("pocket");
    let lock = std::fs::File::create(phones.list().with_extension("lock")).unwrap();
    // SAFETY: flock on a descriptor that `lock` owns.
    assert_eq!(unsafe { libc::flock(std::os::fd::AsRawFd::as_raw_fd(&lock), libc::LOCK_EX) }, 0);
    assert_eq!(phones.command(&["remove", "--all"]).code, EXIT_ERROR);
    assert!(phones.list().exists(), "the other change would write the phones back");
    drop(lock);
    assert_eq!(phones.command(&["remove", "--all"]).code, EXIT_OK);
    assert!(!phones.list().exists());
}

fn a_list_that_cannot_be_read_stops_the_address() {
    use std::os::unix::fs::PermissionsExt;
    let mut phones = Phones::new();
    phones.add("pocket");
    phones.service.stop();
    phones.service.phone_door = None;
    let mode = |mode| std::fs::set_permissions(phones.list(), std::fs::Permissions::from_mode(mode)).unwrap();
    mode(0o000);
    phones.service.start();
    wait_for(10.0, "the notice", || phones.service.get("/", None).text().contains("not safe").then_some(()));
    let mode = |mode| std::fs::set_permissions(phones.list(), std::fs::Permissions::from_mode(mode)).unwrap();
    mode(0o600);
}

fn an_address_that_another_program_took_forgets_the_phones() {
    let mut phones = Phones::new();
    let cookie = phones.add("pocket");
    phones.service.stop();
    let (door, second) = (phones.service.phone_door.take(), phones.service.listeners.pop().unwrap());
    phones.service.start();
    wait_for(10.0, "the notice", || phones.service.get("/", None).text().contains("not safe").then_some(()));
    phones.service.stop();
    phones.service.phone_door = door;
    phones.service.listeners.push(second);
    phones.service.start();
    assert_eq!(phones.get(&cookie, "/api/works").status, 401, "that program can have the key of the phone");
}

fn the_two_doors_do_not_share_a_key() {
    let phones = Phones::new();
    let cookie = phones.add("pocket");
    let key = phones.service.sign_in();
    let user = ("Tailscale-User-Login", "ada@example.com");
    let ask = |headers: &[(&str, &str)]| phones.call_as(headers, "GET", "/api/works", "").status;
    assert_eq!(ask(&[("Host", HOST), user, ("Cookie", &cookie)]), 200);
    assert_eq!(ask(&[("Host", HOST), user, ("X-Senpai-Key", &key)]), 401);
    assert_eq!(ask(&[("Host", HOST), ("Cookie", &cookie)]), 404, "Tailscale names the person only inside the private network");
    let computer = phones.service.host();
    for host in [computer.as_str(), "127.0.0.1", "example.com", "desk.example.ts.net:8443"] {
        assert_eq!(ask(&[("Host", host), user, ("Cookie", &cookie), ("X-Senpai-Key", &key)]), 404, "{host}");
    }
    let service = &phones.service;
    for host in [computer.as_str(), HOST] {
        assert_ne!(service.call("GET", host, "/api/works", None, &[user, ("Cookie", &cookie)], "").status, 200, "{host}");
    }
    let inbox = service.desk.ok(&["inbox", "--json"])["inbox"].as_str().unwrap().to_string();
    let path = split_url(&inbox).1;
    assert!(phones.get("", &path).text().contains("Add this phone"));
    assert_eq!(phones.get(&cookie, &format!("{path}api/works")).status, 404, "the address with a token is only for the computer");
}

fn a_damaged_list_of_phones_lets_nobody_in() {
    let phones = Phones::new();
    let cookie = phones.add("pocket");
    let good = read(&phones.list());
    for bad in ["", "{", "[]", "{\"host\": \"desk.example.ts.net\"}", "{\"host\": 5, \"phones\": []}"] {
        write(&phones.list(), bad);
        assert_eq!(phones.get(&cookie, "/api/works").status, 404, "{bad}");
        let refused = phones.command(&["add", "tablet"]);
        assert!(refused.code == EXIT_ERROR && refused.stderr.contains("phones"), "{refused:?}");
        assert_eq!(read(&phones.list()), bad, "it is not replaced");
    }
    write(&phones.list(), &good);
    assert_eq!(phones.get(&cookie, "/api/works").status, 200);
}

fn a_phone_door_that_another_program_took_forgets_the_phones() {
    let mut phones = Phones::new();
    let cookie = phones.add("pocket");
    let door = phones.service.phone_door.take();
    phones.service.stop();
    phones.service.start();
    wait_for(10.0, "the service", || (phones.service.get("/", None).status == 200).then_some(()));
    phones.service.phone_door = door;
    phones.service.stop();
    phones.service.start();
    assert_eq!(phones.get(&cookie, "/api/works").status, 401, "that program can have the key of the phone");
}

fn a_phone_needs_a_safe_tailscale_address() {
    let phones = Phones::new();
    let refused = |reason: &str| {
        let done = phones.command(&["add"]);
        assert_eq!(done.code, EXIT_ERROR, "{done:?}");
        assert!(done.stderr.contains(reason), "{reason}: {done:?}");
        assert!(!phones.list().exists(), "nothing is written");
    };
    let own = json!({"DNSName": format!("{HOST}.")});
    phones.tailscale.status(json!({"BackendState": "Stopped", "Self": own, "CertDomains": [HOST]}));
    refused("tailscale up");
    phones.tailscale.status(json!({"BackendState": "Running", "Self": own, "CertDomains": null}));
    refused("HTTPS");
    phones.tailscale.status(json!({"BackendState": "Running", "Self": own, "CertDomains": [HOST]}));
    let other = json!({"TCP": {"443": {"HTTPS": true}}, "Web": {"desk.example.ts.net:443": {"Handlers": {"/": {"Proxy": "http://127.0.0.1:3000"}}}}});
    phones.tailscale.serves(other.clone());
    refused("443");
    assert_eq!(phones.tailscale.served(), other.to_string(), "the other page stays");
    let own_door = format!("http://127.0.0.1:{}", phones.port());
    phones.tailscale.serves(json!({"TCP": {"443": {"HTTPS": true}}, "Web": {"desk.example.ts.net:443": {"Handlers": {"/": {"Proxy": own_door}}}}, "AllowFunnel": {"desk.example.ts.net:443": true}}));
    refused("internet");
    std::fs::remove_file(phones.tailscale.0.join("tailscale")).unwrap();
    refused("Tailscale");
}

fn shop_at(port: u16) -> Value {
    json!({"TCP": {port.to_string(): {"HTTPS": true}}, "Web": {format!("{HOST}:{port}"): {"Handlers": {"/": {"Proxy": "http://127.0.0.1:3000"}}}}})
}

fn the_page_can_use_another_port() {
    let phones = Phones::at_port(8443);
    phones.tailscale.serves(shop_at(443));
    let refused = phones.command(&["add", "pocket"]);
    assert!(refused.code == EXIT_ERROR && refused.stderr.contains("443") && refused.stderr.contains("--port"), "{refused:?}");
    assert!(!phones.list().exists());

    let cookie = phones.add("pocket");
    let shared: Value = serde_json::from_str(&phones.tailscale.served()).unwrap();
    let site = |port: u16| shared["Web"][format!("{HOST}:{port}")]["Handlers"]["/"]["Proxy"].clone();
    assert_eq!((site(443), site(8443)), (json!("http://127.0.0.1:3000"), json!(format!("http://127.0.0.1:{}", phones.port()))));
    assert_eq!(phones.command(&["list"]).json()["address"], json!(format!("https://{HOST}:8443/")));
    assert_eq!(phones.get("", "/phone/manifest.json").json()["start_url"], json!("/"));

    let ask = |host: &str| phones.call_as(&[("Host", host), ("Tailscale-User-Login", "ada"), ("Cookie", &cookie)], "GET", "/api/works", "").status;
    assert_eq!(ask(&format!("{HOST}:8443")), 200);
    for host in [HOST.to_string(), format!("{HOST}:443"), format!("{HOST}:8444"), format!("{HOST}:08443"), "shop.example.ts.net:8443".into()] {
        assert_eq!(ask(&host), 404, "{host}");
    }
}

fn a_port_that_is_not_free_stays_as_it_is() {
    let phones = Phones::new();
    let site = format!("{HOST}:8443");
    let own_door = json!({"Handlers": {"/": {"Proxy": format!("http://127.0.0.1:{}", phones.port())}}});
    for (what, shared, reason) in [
        ("another page", shop_at(8443), "another page on port 8443"),
        ("a page of a program that runs now", json!({"Foreground": {"session": shop_at(8443)}}), "another page on port 8443"),
        ("no page", json!({"TCP": {"8443": {"TCPForward": "127.0.0.1:22"}}}), "another page on port 8443"),
        ("a page without TLS", json!({"TCP": {"8443": {"HTTP": true}}, "Web": {&site: own_door}}), "another page on port 8443"),
        ("the internet", json!({"TCP": {"8443": {"HTTPS": true}}, "Web": {&site: own_door}, "AllowFunnel": {&site: true}}), "tailscale funnel --https=8443 off"),
    ] {
        phones.tailscale.serves(shared.clone());
        let refused = phones.command(&["add", "pocket", "--port", "8443"]);
        assert!(refused.code == EXIT_ERROR && refused.stderr.contains(reason), "{what}: {refused:?}");
        assert_eq!(phones.tailscale.served(), shared.to_string(), "{what}");
        assert!(!phones.list().exists(), "{what}");
    }
}

fn without_door() -> (Phones, std::net::TcpListener, u16) {
    let mut phones = Phones::new();
    phones.service.stop();
    let program = phones.service.phone_door.take().unwrap();
    phones.service.start();
    wait_for(10.0, "the service", || (phones.service.get("/", None).status == 200).then_some(()));
    let door = program.local_addr().unwrap().port();
    write(&phones.service.desk.home().join("address"), &format!("{}\n", door - 1));
    (phones, program, door)
}

pub fn page_of_program(port: u16, door: u16) -> Value {
    let mut shared = shop_at(port);
    shared["Web"][format!("{HOST}:{port}")]["Handlers"]["/"]["Proxy"] = json!(format!("http://127.0.0.1:{door}"));
    shared
}

fn a_page_of_another_program_on_the_port_for_phones_stays() {
    let (phones, _program, door) = without_door();
    for (shared_at, args) in [(443, &["add"][..]), (8443, &["add", "--port", "8443"]), (9000, &["add", "--port", "8443"])] {
        let shared = page_of_program(shared_at, door);
        phones.tailscale.serves(shared.clone());
        let refused = phones.command(args);
        assert_eq!(serde_json::from_str::<Value>(&phones.tailscale.served()).unwrap(), shared, "{args:?}: {refused:?}");
        assert!(refused.code == EXIT_ERROR && refused.stderr.contains(&format!("port {door}")) && refused.stderr.contains("senpai address --port"), "{refused:?}");
        assert!(!phones.list().exists(), "{args:?}");
    }
}

fn a_list_without_phones_gets_no_advice_that_senpai_refuses() {
    let (phones, _program, door) = without_door();
    phones.tailscale.serves(page_of_program(443, door));
    write(&phones.list(), &json!({"host": HOST, "phones": []}).to_string());
    let refused = phones.command(&["add"]);
    assert!(refused.code == EXIT_ERROR && refused.stderr.contains("end that page, and try again"), "{refused:?}");
}

fn list_at(port: u16) -> String {
    let phone = json!({"name": "pocket", "key": "0", "added": "2026-01-01T00:00:00Z"});
    let host = if port == 443 { HOST.to_string() } else { format!("{HOST}:{port}") };
    json!({"host": host, "phones": [phone]}).to_string()
}

fn ends_without_the_door(list: &str, args: &[&str]) {
    let (phones, _program, door) = without_door();
    let shared = page_of_program(9000, door);
    phones.tailscale.serves(shared.clone());
    write(&phones.list(), list);
    let done = run(phones.tailscale.command(&phones.service.desk, args));
    assert_eq!(serde_json::from_str::<Value>(&phones.tailscale.served()).unwrap(), shared, "{done:?}");
    assert!(done.code == EXIT_ERROR && done.stderr.contains("`tailscale serve --https=9000 off`"), "{done:?}");
    assert!(!done.stderr.contains("serve reset"), "{done:?}");
    assert!(!phones.list().exists(), "nobody keeps access");
}

fn a_removal_with_a_damaged_list_and_no_door_leaves_tailscale_as_it_is() {
    ends_without_the_door("{", &["phone", "remove", "--all"]);
}

fn a_removal_with_no_door_leaves_tailscale_as_it_is() {
    ends_without_the_door(&list_at(9000), &["phone", "remove", "--all"]);
}

fn the_end_of_the_address_with_no_door_leaves_tailscale_as_it_is() {
    ends_without_the_door(&list_at(9000), &["address", "--remove"]);
}

fn a_removal_with_no_door_and_no_page_on_its_port_is_silent() {
    let (phones, _program, _door) = without_door();
    phones.tailscale.serves(shop_at(9000));
    write(&phones.list(), &list_at(9000));
    let removed = phones.command(&["remove", "--all"]);
    assert_eq!(removed.code, EXIT_OK, "{removed:?}");
    assert_eq!(serde_json::from_str::<Value>(&phones.tailscale.served()).unwrap(), shop_at(9000));
    assert!(!phones.list().exists());
}

fn an_add_without_the_door_refuses_a_page_that_uses_its_port() {
    let (phones, _program, door) = without_door();
    for (list_port, shared_at) in [(443, 443), (443, 9000), (9000, 9000)] {
        let shared = page_of_program(shared_at, door);
        phones.tailscale.serves(shared.clone());
        let list = list_at(list_port);
        write(&phones.list(), &list);
        let refused = phones.command(&["add", "tablet"]);
        assert!(refused.code == EXIT_ERROR && refused.stderr.contains(&format!("port {door}")) && refused.stderr.contains("tailscale serve status"), "{refused:?}");
        assert_eq!(serde_json::from_str::<Value>(&phones.tailscale.served()).unwrap(), shared);
        assert_eq!(read(&phones.list()), list);
    }
}

const REMOVALS: [&[&str]; 2] = [&["phone", "remove", "--all"], &["address", "--remove"]];

fn a_removal_forgets_the_phones_when_the_service_hangs() {
    for args in REMOVALS {
        let phones = Phones::new();
        let cookie = phones.add("pocket");
        let code = phones.new_code("lost");
        phones.service.signal(libc::SIGSTOP);
        let removing = spawn(phones.tailscale.command(&phones.service.desk, args));
        wait_for(4.0, "the end of the access", || (!read(&phones.list()).contains("pocket")).then_some(()));
        let removed = finish(removing, 30);
        phones.service.signal(libc::SIGCONT);
        assert!(removed.code == EXIT_ERROR && removed.stderr.contains("no phone has access") && removed.stderr.contains("does not answer"), "{args:?}: {removed:?}");
        assert_eq!(phones.get(&cookie, "/api/works").status, 404, "{args:?}");
        let refused = phones.command(&["add", "mine"]);
        assert!(refused.code == EXIT_ERROR && refused.stderr.contains("senpai phone remove --all"), "{args:?}: {refused:?}");
        assert_ne!(phones.send_code(&code).status, 204, "{args:?}");
        let again = run(phones.tailscale.command(&phones.service.desk, args));
        assert_eq!((again.code, phones.tailscale.served().trim()), (EXIT_OK, "{}"), "{args:?}: {again:?}");
        assert!(!phones.list().exists());
    }
}

fn a_removal_that_failed_ends_a_code_that_waits() {
    let phones = Phones::new();
    let code = phones.new_code("pocket");
    phones.tailscale.fails(Some("serve*"));
    assert_eq!(phones.command(&["remove", "--all"]).code, EXIT_ERROR);
    assert_ne!(phones.send_code(&code).status, 204, "a phone could join after the removal");
    let refused = phones.command(&["add", "tablet"]);
    assert!(refused.code == EXIT_ERROR && refused.stderr.contains("senpai phone remove --all"), "{refused:?}");
    phones.tailscale.fails(None);
    assert_eq!(phones.command(&["remove", "--all"]).code, EXIT_OK);
    phones.add("tablet");
}

fn slow_add(phones: &Phones, name: &str) -> std::process::Child {
    let serving = phones.tailscale.0.join("serving");
    let _ = std::fs::remove_file(&serving);
    write(&phones.tailscale.0.join("slow"), "");
    let adding = spawn(phones.tailscale.command(&phones.service.desk, &["phone", "add", name]));
    wait_for(10.0, "the sharing", || serving.exists().then_some(()));
    adding
}

fn a_code_from_before_a_removal_stays_dead() {
    let phones = Phones::new();
    let code = phones.new_code("lost");
    assert_eq!(phones.command(&["remove", "--all"]).code, EXIT_OK);
    let mut adding = slow_add(&phones, "mine");
    assert_ne!(phones.send_code(&code).status, 204, "the service still runs, but the removal ended its code");
    adding.kill().unwrap();
    adding.wait().unwrap();
    assert_ne!(phones.send_code(&code).status, 204);
}

fn a_removal_that_is_not_complete_refuses_an_add() {
    let mut phones = Phones::new();
    let code = phones.new_code("lost");
    write(&phones.service.desk.home().join("address"), &format!("{}\n", phones.service.port()));
    let (mut review, ..) = waiting_review(&phones);
    let remove = |phones: &Phones| run(phones.tailscale.command(&phones.service.desk, &["address", "--remove"]));
    let removed = remove(&phones);
    assert!(removed.code == EXIT_ERROR && removed.stderr.contains("no phone has access") && removed.stderr.contains("waiting"), "{removed:?}");
    let refused = phones.command(&["add", "mine"]);
    assert!(refused.code == EXIT_ERROR && refused.stderr.contains("senpai phone remove --all"), "{refused:?}");
    assert_ne!(phones.send_code(&code).status, 204);
    review.kill().unwrap();
    review.wait().unwrap();
    let again = wait_for(10.0, "the end of the review", || Some(remove(&phones)).filter(|again| again.code == EXIT_OK));
    assert!(!phones.list().exists(), "{again:?}");
    phones.service.stop();
    phones.service.start();
    phones.add("mine");
}

fn an_add_that_a_removal_overtook_gives_no_code() {
    let phones = Phones::new();
    let adding = slow_add(&phones, "pocket");
    let removed = phones.command(&["remove", "--all"]);
    let added = finish(adding, 15);
    assert!(added.code == EXIT_ERROR && added.stdout.is_empty() && added.stderr.contains("removal"), "{added:?}");
    assert_eq!((removed.code, phones.tailscale.served().trim()), (EXIT_OK, "{}"), "{removed:?}");
    assert!(!phones.list().exists());
}

fn the_end_of_the_address_ends_the_page_that_the_service_holds() {
    for has_address_file in [false, true] {
        let mut phones = Phones::at_port(8443);
        phones.tailscale.serves(shop_at(443));
        let cookie = phones.add("pocket");
        if has_address_file {
            write(&phones.service.desk.home().join("address"), &format!("{}\n", phones.service.port()));
        }
        let removed = run(phones.tailscale.command(&phones.service.desk, &["address", "--remove"]));
        assert_eq!((removed.code, removed.json()), (EXIT_OK, json!({"state": "missing"})), "{removed:?}");
        assert_eq!(serde_json::from_str::<Value>(&phones.tailscale.served()).unwrap(), shop_at(443));
        assert!(!phones.list().exists());
        phones.service.stop();
        phones.service.start();
        assert_eq!(phones.get(&cookie, "/api/works").status, 404);
    }
}

fn a_socket_without_an_address_is_no_door() {
    use std::os::fd::FromRawFd;
    let mut phones = Phones::new();
    let cookie = phones.add("pocket");
    phones.service.stop();
    // SAFETY: `socket` returns a new descriptor that nothing else owns.
    let unbound = unsafe { std::net::TcpListener::from_raw_fd(libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0)) };
    let other = std::net::TcpListener::bind("0.0.0.0:0").unwrap();
    for socket in [unbound, other] {
        let door = phones.service.phone_door.replace(socket);
        phones.service.start();
        wait_for(10.0, "the service", || (phones.service.get("/", None).status == 200).then_some(()));
        phones.tailscale.serves(json!({}));
        let refused = phones.command(&["add", "tablet"]);
        assert_eq!((refused.code, phones.tailscale.served().trim()), (EXIT_ERROR, "{}"), "{refused:?}");
        phones.service.stop();
        phones.service.phone_door = door;
    }
    phones.service.start();
    assert_eq!(phones.get(&cookie, "/api/works").status, 401, "another program can hold the port, and the key with it");
}

fn phones_keep_their_port() {
    for (port, other) in [(443, "8443"), (8443, "443"), (8443, "10000")] {
        let phones = if port == 443 { Phones::new() } else { Phones::at_port(port) };
        let cookie = phones.add("pocket");
        phones.add("tablet");
        assert_eq!(phones.command(&["add", "watch", "--port", &port.to_string()]).code, EXIT_OK);
        let saved: Value = serde_json::from_str(&read(&phones.list())).unwrap();
        assert_eq!(saved["host"], json!(phones.host), "a list from before has no port, and means 443");
        assert_eq!(saved.as_object().unwrap().len(), 2, "an older senpai would drop a new field, and then use port 443");
        let before = (read(&phones.list()), phones.tailscale.served());
        let refused = phones.command(&["add", "laptop", "--port", other]);
        assert!(refused.code == EXIT_ERROR && refused.stderr.contains(&format!("port {port}")) && refused.stderr.contains("senpai phone remove --all"), "{refused:?}");
        assert_eq!((read(&phones.list()), phones.tailscale.served()), before);
        assert_eq!(phones.get(&cookie, "/api/works").status, 200);
        phones.tailscale.serves(shop_at(port));
        let refused = phones.command(&["add", "laptop"]);
        assert!(refused.code == EXIT_ERROR && refused.stderr.contains("another page") && !refused.stderr.contains("--port"), "these phones cannot move: {refused:?}");
    }
}

fn a_removal_ends_only_the_page_for_phones() {
    let phones = Phones::at_port(8443);
    let mut shared = shop_at(443);
    shared["TCP"]["10000"] = json!({"TCPForward": "127.0.0.1:22"});
    phones.tailscale.serves(shared.clone());
    let served = || serde_json::from_str::<Value>(&phones.tailscale.served()).unwrap();

    phones.add("pocket");
    assert_eq!(phones.command(&["remove", "--all"]).code, EXIT_OK);
    assert_eq!(served(), shared);
    assert!(!phones.list().exists());

    phones.add("pocket");
    write(&phones.list(), "{");
    let removed = phones.command(&["remove", "--all"]);
    assert_eq!(removed.code, EXIT_OK, "{removed:?}");
    assert_eq!(served(), shared, "a damaged list does not hide the page");

    phones.add("pocket");
    phones.tailscale.serves(shop_at(8443));
    assert_eq!(phones.command(&["remove", "--all"]).code, EXIT_OK);
    assert_eq!(served(), shop_at(8443), "another page took the port");

    phones.tailscale.serves(json!({}));
    let program = phones.tailscale.0.join("tailscale");
    let away = phones.tailscale.0.join("away");
    for (list, advice) in [(None, "tailscale serve --https=8443 off"), (Some("{"), "tailscale serve status")] {
        phones.add("pocket");
        if let Some(damaged) = list {
            write(&phones.list(), damaged);
        }
        std::fs::rename(&program, &away).unwrap();
        let unsure = phones.command(&["remove", "--all"]);
        assert!(unsure.code == EXIT_ERROR && unsure.stderr.contains(advice), "{unsure:?}");
        std::fs::rename(&away, &program).unwrap();
        phones.tailscale.serves(json!({}));
    }
}

fn a_list_with_a_wrong_port_lets_nobody_in() {
    let phones = Phones::at_port(8443);
    let cookie = phones.add("pocket");
    let good: Value = serde_json::from_str(&read(&phones.list())).unwrap();
    for port in [":443", ":0", ":", ":https", ":+8443", ":08443", ":65536", ":8443:8443"] {
        let mut list = good.clone();
        let host = format!("{HOST}{port}");
        list["host"] = json!(host);
        write(&phones.list(), &list.to_string());
        let headers = [("Host", host.as_str()), ("Tailscale-User-Login", "ada"), ("Cookie", &cookie)];
        assert_eq!(phones.call_as(&headers, "GET", "/api/works", "").status, 404, "{port}");
        let refused = phones.command(&["add", "tablet"]);
        assert!(refused.code == EXIT_ERROR && refused.stderr.contains("damaged"), "{refused:?}");
    }
}

fn wrong_arguments_are_refused() {
    let desk = Desk::new();
    let tailscale = Tailscale::new(&desk);
    for args in [&[][..], &["extra"], &["add", "a", "b"], &["add", ""], &["add", "a\nb"], &["add", "--all"], &["add", "--port"], &["add", "a", "--port"], &["list", "--port", "8443"], &["remove"], &["list", "x"]] {
        let refused = tailscale.phone(&desk, args);
        assert_eq!(refused.code, EXIT_ERROR, "{args:?}");
        assert!(refused.stderr.starts_with("usage: senpai phone"), "{refused:?}");
    }
    for name in ["till\u{202e}", "\u{2066}till", "\u{200f}till", "ti\u{061c}ll", "till\u{85}", "till\u{2028}"] {
        assert!(tailscale.phone(&desk, &["add", name]).stderr.starts_with("usage: senpai phone"), "{name:?}");
    }
    for port in ["", "0", "65536", "-1", "https", "8443.5"] {
        let refused = tailscale.phone(&desk, &["add", "pocket", "--port", port]);
        assert!(refused.code == EXIT_ERROR && refused.stderr.contains("from 1 to 65535"), "{port}: {refused:?}");
    }
    assert!(tailscale.phone(&desk, &["--help"]).stdout.contains("remove"));
    assert_eq!(tailscale.phone(&desk, &["list"]).json(), json!({"phones": []}));
    assert!(!desk.home().join("phones").exists());
}

#[cfg(target_os = "macos")]
fn ask_door(door: u16, method: &str, path: &str, cookie: &str, body: &str) -> Response {
    let ask = format!(
        "{method} {path} HTTP/1.1\r\nHost: {HOST}\r\nTailscale-User-Login: ada\r\nCookie: {cookie}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    http_raw(&format!("127.0.0.1:{door}"), ask.as_bytes())
}

#[cfg(target_os = "macos")]
const KNOWN: u16 = 403;

/// Sets the address up on a free port, adds a phone there and returns the
/// port for phones with the cookie of that phone.
#[cfg(target_os = "macos")]
fn add_at_address(desk: &Desk, tailscale: &Tailscale) -> (u16, String) {
    let port = crate::address::free_port();
    assert_eq!(crate::address::address(desk, &["--port", &port]).code, EXIT_OK);
    let done = tailscale.phone(desk, &["add"]);
    assert_eq!(done.code, EXIT_OK, "{done:?}");
    let door = port.parse::<u16>().unwrap() + 1;
    let answer = ask_door(door, "POST", "/phone/code", "", &json!({"code": done.json()["code"]}).to_string());
    assert_eq!(answer.status, 204, "{}", answer.text());
    let cookie = answer.header("Set-Cookie").unwrap().split(';').next().unwrap().to_string();
    assert_eq!(ask_door(door, "GET", "/api/works", &cookie, "").status, KNOWN);
    (door, cookie)
}

#[cfg(target_os = "macos")]
fn a_removal_forgets_the_phones_with_a_foreign_agent_file() {
    use crate::address::{agent_file, launchd, Installed};
    if !launchd() {
        return;
    }
    let installed = Installed(Desk::new());
    let desk = &installed.0;
    let tailscale = Tailscale::new(desk);
    for args in REMOVALS {
        let (door, cookie) = add_at_address(desk, &tailscale);
        let agent = agent_file(desk).unwrap();
        let own = read(&agent);
        write(&agent, "<plist>mine</plist>");
        let removed = run(tailscale.command(desk, args));
        assert!(removed.code == EXIT_ERROR && removed.stderr.contains("no phone has access") && removed.stderr.contains("was not written by senpai"), "{args:?}: {removed:?}");
        assert_eq!(read(&agent), "<plist>mine</plist>");
        assert_eq!(tailscale.served().trim(), "{}", "{args:?}: the service still knows its port");
        assert_ne!(ask_door(door, "GET", "/api/works", &cookie, "").status, KNOWN, "{args:?}");
        write(&agent, &own);
        let again = run(tailscale.command(desk, args));
        assert_eq!(again.code, EXIT_OK, "{args:?}: {again:?}");
        assert!(std::net::TcpStream::connect(("127.0.0.1", door)).is_err());
        assert_eq!(crate::address::address(desk, &["--remove"]).code, EXIT_OK);
    }
}

#[cfg(target_os = "macos")]
fn a_setup_of_the_address_opens_no_door_for_phones() {
    use crate::address::{address, agent_file, free_port, launchd, Installed};
    if !launchd() {
        return;
    }
    let installed = Installed(Desk::new());
    let desk = &installed.0;
    let tailscale = Tailscale::new(desk);
    let port = free_port();
    assert_eq!(address(desk, &["--port", &port]).code, EXIT_OK);
    let door = port.parse::<u16>().unwrap() + 1;
    let shared = page_of_program(443, door);
    let is_untouched = || serde_json::from_str::<Value>(&tailscale.served()).unwrap() == shared;
    let list = desk.home().join("phones");
    for text in [list_at(443), "{".into()] {
        tailscale.serves(shared.clone());
        write(&list, &text);
        let again = address(desk, &[]);
        assert_eq!((again.code, &again.json()["state"]), (EXIT_OK, &json!("current")), "{again:?}");
        assert!(again.stderr.contains("senpai phone add"), "{again:?}");
        assert!(!read(&agent_file(desk).unwrap()).contains("phone"), "nobody checked who uses that port");
        assert_eq!(address(desk, &["--check"]).json()["state"], json!("current"));
        let refused = tailscale.phone(desk, &["add", "tablet"]);
        assert!(refused.code == EXIT_ERROR && is_untouched(), "{refused:?}");
        let removed = tailscale.phone(desk, &["remove", "--all"]);
        assert!(removed.code == EXIT_ERROR && removed.stderr.contains("`tailscale serve --https=443 off`"), "{removed:?}");
        assert!(is_untouched() && !list.exists());
    }
}

#[cfg(target_os = "macos")]
fn a_setup_says_when_another_program_has_the_port_for_phones() {
    use crate::address::{address, agent_file, free_port, launchd, Installed};
    if !launchd() {
        return;
    }
    let installed = Installed(Desk::new());
    let desk = &installed.0;
    let tailscale = Tailscale::new(desk);
    let port = free_port();
    assert_eq!(address(desk, &["--port", &port]).code, EXIT_OK);
    assert_eq!(tailscale.phone(desk, &["add"]).code, EXIT_OK);
    assert!(!address(desk, &[]).stderr.contains("your phones"));
    let door = port.parse::<u16>().unwrap() + 1;
    // SAFETY: getuid has no preconditions.
    let domain = format!("gui/{}", unsafe { libc::getuid() });
    Command::new("/bin/launchctl").args(["bootout", &domain]).arg(agent_file(desk).unwrap()).output().unwrap();
    let program = wait_for(10.0, "the port", || std::net::TcpListener::bind(("127.0.0.1", door)).ok());
    let again = address(desk, &[]);
    assert!(again.code == EXIT_OK && again.stderr.contains("your phones cannot open the page"), "{again:?}");
    let shared = tailscale.served();
    let refused = tailscale.phone(desk, &["add", "tablet"]);
    assert!(refused.code == EXIT_ERROR && refused.stderr.contains(&format!("port {door}")), "{refused:?}");
    let removed = tailscale.phone(desk, &["remove", "--all"]);
    assert!(removed.code == EXIT_ERROR && removed.stderr.contains("tailscale serve --https=443 off"), "{removed:?}");
    assert_eq!(tailscale.served(), shared, "that port belongs to the other program now");
    drop(program);
}

#[cfg(target_os = "macos")]
fn the_port_stays_taken_until_the_sharing_ends() {
    use crate::address::{address, agent_file, launchd, Installed};
    if !launchd() {
        return;
    }
    let installed = Installed(Desk::new());
    let desk = &installed.0;
    let tailscale = Tailscale::new(desk);
    let (door, cookie) = add_at_address(desk, &tailscale);
    let list = desk.home().join("phones");
    let is_taken = || std::net::TcpStream::connect(format!("127.0.0.1:{door}")).is_ok();

    tailscale.fails(Some("serve*"));
    for args in [&["phone", "remove", "--all"][..], &["phone", "remove", "--all"], &["address", "--remove"]] {
        let failed = run(tailscale.command(desk, args));
        assert!(failed.code == EXIT_ERROR && failed.stderr.contains("does not answer"), "{args:?}: {failed:?}");
        assert!(is_taken(), "{args:?}: Tailscale still sends requests there");
        assert_ne!(ask_door(door, "GET", "/api/works", &cookie, "").status, KNOWN, "{args:?}: the phone is out already");
    }
    tailscale.fails(None);
    let alone = tailscale.served();
    let mut beside: Value = serde_json::from_str(&alone).unwrap();
    beside["Web"]["desk.example.ts.net:443"]["Handlers"]["/shop"] = json!({"Proxy": "http://127.0.0.1:3000"});
    tailscale.serves(beside.clone());
    let failed = tailscale.phone(desk, &["remove", "--all"]);
    assert!(failed.code == EXIT_ERROR && failed.stderr.contains("tailscale serve status"), "{failed:?}");
    assert!(!failed.stderr.contains("serve reset"), "that ends the other pages too: {failed:?}");
    assert!(is_taken() && serde_json::from_str::<Value>(&tailscale.served()).unwrap() == beside, "the page beside it stays, and so does the port");
    write(&tailscale.0.join("serve.json"), &alone);
    write(&list, "{");
    let removed = tailscale.phone(desk, &["remove", "--all"]);
    assert_eq!(removed.code, EXIT_OK, "{removed:?}");
    assert_eq!(tailscale.served().trim(), "{}", "a damaged list does not hide the sharing");
    assert!(!list.exists() && !is_taken() && !read(&agent_file(desk).unwrap()).contains("phone"));

    assert_eq!(tailscale.phone(desk, &["add"]).code, EXIT_OK);
    assert_eq!(run(tailscale.command(desk, &["address", "--remove"])).code, EXIT_OK);
    assert_eq!(tailscale.served().trim(), "{}");
    assert!(!list.exists() && !is_taken());
    assert_eq!(address(desk, &["--check"]).json()["state"], json!("missing"));
}

#[cfg(target_os = "macos")]
fn a_removal_ends_the_sharing_of_a_setup_that_is_not_complete() {
    use crate::address::{launchd, Installed};
    if !launchd() {
        return;
    }
    let installed = Installed(Desk::new());
    let desk = &installed.0;
    let tailscale = Tailscale::new(desk);
    let (door, _) = add_at_address(desk, &tailscale);
    let is_taken = || std::net::TcpStream::connect(format!("127.0.0.1:{door}")).is_ok();

    tailscale.serves(json!({}));
    write(&tailscale.0.join("slow"), "");
    let adding = spawn(tailscale.command(desk, &["phone", "add", "tablet"]));
    wait_for(10.0, "the sharing", || tailscale.0.join("serving").exists().then_some(()));
    let removed = tailscale.phone(desk, &["remove", "--all"]);
    finish(adding, 15);
    assert_eq!(removed.code, EXIT_OK, "{removed:?}");
    assert!(tailscale.served().trim() == "{}" && !is_taken(), "a removal waits for a setup that runs: {}", tailscale.served());
    std::fs::remove_file(tailscale.0.join("slow")).unwrap();

    assert_eq!(tailscale.phone(desk, &["add"]).code, EXIT_OK);
    let program = tailscale.0.join("tailscale");
    let away = tailscale.0.join("away");
    std::fs::rename(&program, &away).unwrap();
    let unsure = tailscale.phone(desk, &["remove", "--all"]);
    assert!(unsure.code == EXIT_ERROR && unsure.stderr.contains("tailscale serve --https=443 off"), "{unsure:?}");
    assert!(!desk.home().join("phones").exists() && !is_taken(), "a computer without Tailscale can still end the setup");
    std::fs::rename(&away, &program).unwrap();
    tailscale.serves(json!({}));

    assert_eq!(tailscale.phone(desk, &["add"]).code, EXIT_OK);
    std::fs::remove_file(desk.home().join("address")).unwrap();
    let moved = crate::address::address(desk, &["--port", &crate::address::free_port()]);
    assert!(moved.code == EXIT_ERROR && moved.stderr.contains("senpai phone remove --all"), "{moved:?}");
    assert_eq!(tailscale.phone(desk, &["remove", "--all"]).code, EXIT_OK);
    assert_eq!(tailscale.served().trim(), "{}", "the entry of the system also knows the port");
    assert_eq!(read(&desk.home().join("address")).trim(), (door - 1).to_string());
}

#[cfg(target_os = "macos")]
fn an_address_that_was_down_forgets_the_phones() {
    use crate::address::{address, agent_file, launchd, Installed};
    if !launchd() {
        return;
    }
    let installed = Installed(Desk::new());
    let desk = &installed.0;
    let tailscale = Tailscale::new(desk);
    let (door, cookie) = add_at_address(desk, &tailscale);
    assert_eq!(address(desk, &[]).code, EXIT_OK);
    assert_eq!(ask_door(door, "GET", "/api/works", &cookie, "").status, KNOWN, "an address that works keeps its phones");
    // SAFETY: getuid has no preconditions.
    let domain = format!("gui/{}", unsafe { libc::getuid() });
    Command::new("/bin/launchctl").args(["bootout", &domain]).arg(agent_file(desk).unwrap()).output().unwrap();
    wait_for(10.0, "the free port", || std::net::TcpStream::connect(("127.0.0.1", door)).is_err().then_some(()));
    assert_eq!(address(desk, &[]).code, EXIT_OK);
    assert_eq!(ask_door(door, "GET", "/api/works", &cookie, "").status, 401, "another program could have the port, and the key with it");
}

#[cfg(target_os = "macos")]
fn launchd_opens_the_phone_door() {
    use crate::address::{address, agent_file, free_port, launchd, Installed};
    if !launchd() {
        return;
    }
    let installed = Installed(Desk::new());
    let desk = &installed.0;
    let tailscale = Tailscale::new(desk);
    let without = tailscale.phone(desk, &["add"]);
    assert!(without.code == EXIT_ERROR && without.stderr.contains("senpai address"), "{without:?}");
    run(&mut desk.command(&["serve", "--stop"]));

    let port = free_port();
    assert_eq!(address(desk, &["--port", &port]).code, EXIT_OK);
    let before = read(&agent_file(desk).unwrap());
    assert!(!before.contains("phone"), "without a phone there is no door for one");
    let done = tailscale.phone(desk, &["add"]);
    assert_eq!(done.code, EXIT_OK, "{done:?}");
    let door = port.parse::<u16>().unwrap() + 1;
    assert!(tailscale.served().contains(&format!("http://127.0.0.1:{door}\"")), "{}", tailscale.served());
    assert_eq!(address(desk, &["--check"]).json()["state"], json!("current"));
    run(&mut desk.command(&["serve", "--stop"]));
    let ask = format!("GET / HTTP/1.1\r\nHost: {HOST}\r\nTailscale-User-Login: ada\r\nConnection: close\r\n\r\n");
    let page = http_raw(&format!("127.0.0.1:{door}"), ask.as_bytes());
    assert!(page.text().contains("Add this phone"), "the system starts the service for a phone: {}", page.text());
    let moved = address(desk, &["--port", &free_port()]);
    assert!(moved.code == EXIT_ERROR && moved.stderr.contains("senpai phone remove --all"), "{moved:?}");

    let removed = tailscale.phone(desk, &["remove", "--all"]);
    assert_eq!(removed.code, EXIT_OK, "{removed:?}");
    assert_eq!(tailscale.served().trim(), "{}");
    assert_eq!(read(&agent_file(desk).unwrap()), before, "everything is as before");
    assert!(!desk.home().join("phones").exists());
    assert!(std::net::TcpStream::connect(format!("127.0.0.1:{door}")).is_err());
}
