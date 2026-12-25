use std::time::{Duration, Instant};

use crate::address::ActivatedService;
use crate::phone::{Phones, HOST};
use crate::phone_acts::FaceId;
use crate::support::*;

pub const TESTS: &[(&str, fn())] = &[
    ("a_computer_without_phones_has_an_empty_list", a_computer_without_phones_has_an_empty_list),
    ("the_page_tells_which_device_a_phone_is", the_page_tells_which_device_a_phone_is),
    ("a_device_that_tailscale_does_not_know_is_not_guessed", a_device_that_tailscale_does_not_know_is_not_guessed),
    ("only_a_look_at_the_page_asks_tailscale", only_a_look_at_the_page_asks_tailscale),
    ("a_tailscale_that_does_not_answer_stops_nothing", a_tailscale_that_does_not_answer_stops_nothing),
    ("a_tailscale_that_leaves_a_program_behind_ends_with_it", a_tailscale_that_leaves_a_program_behind_ends_with_it),
    ("the_last_use_is_written_once_a_day", the_last_use_is_written_once_a_day),
    ("a_removal_forgets_the_last_use", a_removal_forgets_the_last_use),
    ("a_damaged_list_is_shown_as_damaged", a_damaged_list_is_shown_as_damaged),
    ("only_the_computer_disconnects_a_phone", only_the_computer_disconnects_a_phone),
    ("a_disconnect_does_what_the_command_does", a_disconnect_does_what_the_command_does),
    ("a_disconnect_that_failed_changes_nothing", a_disconnect_that_failed_changes_nothing),
];

const POCKET: &str = "100.64.0.7";
const TABLET: &str = "100.64.0.8";
const IPHONE: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_7 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.1 Mobile/15E148 Safari/604.1";
const ANDROID: &str = "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) SamsungBrowser/28.0 Chrome/130.0.0.0 Mobile Safari/537.36";

fn network(phones: &Phones) {
    phones.tailscale.status(json!({
        "BackendState": "Running",
        "Self": {"DNSName": format!("{HOST}."), "OS": "macOS", "UserID": 1, "TailscaleIPs": ["100.64.0.1"]},
        "CertDomains": [HOST],
        "Peer": {
            "nodekey:a": {"HostName": "localhost", "DNSName": "iphone-15-plus.example.ts.net.", "OS": "iOS", "UserID": 1, "TailscaleIPs": [POCKET, "fd7a:115c:a1e0::7"]},
            "nodekey:b": {"HostName": "Sam's phone", "DNSName": "sams-phone.example.ts.net.", "OS": "android", "UserID": 2, "TailscaleIPs": [TABLET]},
        },
        "User": {"1": {"LoginName": "ada@example.com"}, "2": {"LoginName": "sam@example.com"}},
    }));
}

fn open_from(phones: &Phones, cookie: &str, ip: &str, agent: &str) {
    let headers = [("Host", phones.host.as_str()), ("Tailscale-User-Login", "ada@example.com"), ("Cookie", cookie), ("X-Forwarded-For", ip), ("User-Agent", agent)];
    assert_eq!(phones.call_as(&headers, "GET", "/api/works", "").status, 200);
}

fn start_again(phones: &mut Phones) -> String {
    phones.service.start();
    assert_eq!(phones.service.get("/", None).status, 200);
    phones.unlock_again();
    phones.service.sign_in()
}

fn listed(phones: &Phones, key: &str) -> Value {
    let answer = phones.service.get("/api/phones", Some(key));
    assert_eq!(answer.status, 200, "{}", answer.text());
    answer.json()
}

fn asked(phones: &Phones) -> usize {
    read(&phones.tailscale.0.join("calls")).lines().filter(|call| *call == "status --json").count()
}

fn a_computer_without_phones_has_an_empty_list() {
    let service = ActivatedService::new();
    let key = service.sign_in();
    assert_eq!(service.get("/api/works", Some(&key)).json()["phones"], json!({"added": []}));
    let (_, token) = split_url(service.desk.ok(&["inbox", "--json"])["inbox"].as_str().unwrap());
    let at_token = service.call("GET", &format!("127.0.0.1:{}", service.port()), &format!("{token}api/works"), None, &[], "");
    assert!(at_token.status == 200 && at_token.json().get("phones").is_none(), "that page cannot sign in, so it cannot add a phone");
    let page = service.get("/", None).text();
    let link = page.split("<a data-place=\"phones\"").nth(1).unwrap().split('>').next().unwrap();
    assert!(link.ends_with(" hidden"), "{link}");
    let list = service.get("/api/phones", Some(&key)).json();
    assert_eq!((&list["phones"], &list["set_up"], &list["problem"]), (&json!([]), &json!(false), &json!(null)));
    assert!(!service.desk.home().join("phones-seen").exists());
}

fn the_page_tells_which_device_a_phone_is() {
    let phones = Phones::new();
    network(&phones);
    let pocket = FaceId::add(&phones, "pocket", 7);
    let tablet = phones.add("tablet");
    phones.add_without_face_id("drawer");
    open_from(&phones, &pocket.cookie, POCKET, IPHONE);
    open_from(&phones, &tablet, TABLET, ANDROID);
    let key = phones.service.sign_in();
    assert_eq!(phones.service.get("/api/phones", None).status, 401);
    let list = listed(&phones, &key);
    let [pocket_row, tablet_row, drawer_row] = [0, 1, 2].map(|at| list["phones"][at].clone());
    assert_eq!((&pocket_row["name"], &pocket_row["acts"], &pocket_row["here"], &pocket_row["used"]), (&json!("pocket"), &json!(true), &json!(false), &json!({"minutes": 0})));
    assert!(pocket_row["added"].as_str().unwrap().ends_with('Z'));
    assert_eq!(pocket_row["device"], json!({"kind": "iPhone", "model": "iPhone 15 Plus", "name": "iphone-15-plus", "browser": "Safari 26", "account": null}));
    assert_eq!((&tablet_row["acts"], &drawer_row["acts"]), (&json!(true), &json!(false)));
    assert_eq!(tablet_row["device"], json!({"kind": "Android", "model": null, "name": "sams-phone", "browser": "Samsung Internet 28", "account": "sam@example.com"}));
    assert_eq!((&drawer_row["device"], &drawer_row["used"]), (&json!(null), &json!(null)), "it was added but never opened the page");
    assert_eq!(list["problem"], json!(null));
    let secrets = [pocket.cookie.split_once('=').unwrap().1.to_string(), "c0ffee".into(), POCKET.into()];
    assert!(secrets.iter().all(|secret| !list.to_string().contains(secret)), "{list}");

    let works = phones.service.get("/api/works", Some(&key)).json();
    assert_eq!(works["phones"]["added"].as_array().unwrap().len(), 3);
    let on_phone = phones.get(&tablet, "/api/phones").json();
    assert_eq!(on_phone["phones"][1]["here"], json!(true));
    assert_eq!(phones.get("", "/api/phones").status, 401);
    let inbox = phones.service.desk.ok(&["inbox", "--json"])["inbox"].as_str().unwrap().to_string();
    assert_eq!(get(&format!("{inbox}api/phones")).status, 404, "the address with a token shows no phones");
    assert!(get(&format!("{inbox}api/works")).json().get("phones").is_none());
}

fn a_device_that_tailscale_does_not_know_is_not_guessed() {
    let phones = Phones::new();
    network(&phones);
    let cookie = phones.add("pocket");
    let key = phones.service.sign_in();
    for ip in ["100.64.0.99", "100.64.0.7, 100.64.0.8", "iphone-15-plus", ""] {
        open_from(&phones, &cookie, ip, IPHONE);
        let device = listed(&phones, &key)["phones"][0]["device"].clone();
        assert_eq!(device, json!({"kind": "iPhone", "model": null, "name": null, "browser": "Safari 26", "account": null}), "{ip}");
    }
    let twice = [("Host", HOST), ("Tailscale-User-Login", "ada"), ("Cookie", &cookie), ("X-Forwarded-For", POCKET), ("X-Forwarded-For", TABLET)];
    assert_eq!(phones.call_as(&twice, "GET", "/api/works", "").status, 200, "the address is no key");
    let device = listed(&phones, &key)["phones"][0]["device"].clone();
    assert_eq!((&device["kind"], &device["name"], &device["browser"]), (&json!(null), &json!(null), &json!(null)));
}

fn only_a_look_at_the_page_asks_tailscale() {
    let phones = Phones::new();
    network(&phones);
    let cookie = phones.add("pocket");
    let key = phones.service.sign_in();
    let before = asked(&phones);
    for _ in 0..5 {
        open_from(&phones, &cookie, POCKET, IPHONE);
        phones.service.get("/api/works?page=visible", Some(&key));
    }
    assert_eq!(asked(&phones), before);
    for _ in 0..5 {
        assert_eq!(listed(&phones, &key)["phones"][0]["device"]["name"], json!("iphone-15-plus"));
        open_from(&phones, &cookie, POCKET, IPHONE);
    }
    assert_eq!(asked(&phones), before + 1, "looks one after another share an answer");
    assert_eq!(read(&phones.tailscale.0.join("as-command")).trim(), "1", "without it, the program inside the app can open the app");
}

fn what_tailscale_started_ends(phones: &Phones) {
    let started = read(&phones.tailscale.0.join("hanging")).trim().to_string();
    // SAFETY: signal 0 only asks whether the process is there.
    let is_there = || unsafe { libc::kill(started.parse().unwrap(), 0) } == 0;
    wait_for(2.0, "the end of the program that the command started", || (!is_there()).then_some(()));
}

fn a_tailscale_that_leaves_a_program_behind_ends_with_it() {
    let phones = Phones::new();
    network(&phones);
    let cookie = phones.add("pocket");
    open_from(&phones, &cookie, POCKET, IPHONE);
    let key = phones.service.sign_in();
    write(&phones.tailscale.0.join("leaves"), "");
    wait_for(15.0, "the problem", || listed(&phones, &key)["problem"].as_str().map(str::to_string));
    what_tailscale_started_ends(&phones);
}

fn a_tailscale_that_does_not_answer_stops_nothing() {
    let mut phones = Phones::new();
    network(&phones);
    let cookie = phones.add("pocket");
    open_from(&phones, &cookie, POCKET, IPHONE);
    let key = phones.service.sign_in();
    write(&phones.tailscale.0.join("hangs"), "");
    let started = Instant::now();
    let list = listed(&phones, &key);
    assert!(list["problem"].is_null() && list["phones"][0]["device"]["kind"] == json!("iPhone"), "{list}");
    listed(&phones, &key);
    assert_eq!(phones.service.get("/api/works", Some(&key)).status, 200);
    open_from(&phones, &cookie, POCKET, IPHONE);
    assert!(started.elapsed() < Duration::from_secs(2), "{:?}", started.elapsed());
    let problem = wait_for(15.0, "the problem", || listed(&phones, &key)["problem"].as_str().map(str::to_string));
    assert!(problem.contains("does not answer"), "{problem}");
    what_tailscale_started_ends(&phones);
    std::fs::remove_file(phones.tailscale.0.join("hangs")).unwrap();

    let mut problem_with = |prepare: &dyn Fn(&Phones)| {
        prepare(&phones);
        phones.service.stop();
        let key = start_again(&mut phones);
        let list = listed(&phones, &key);
        assert_eq!(list["phones"][0]["name"], json!("pocket"), "{list}");
        list["problem"].as_str().expect("a problem").to_string()
    };
    assert!(problem_with(&|phones| phones.tailscale.fails(Some("status --json"))).contains("does not answer"));
    assert!(problem_with(&|phones| {
        phones.tailscale.fails(None);
        phones.tailscale.status(json!({"BackendState": "Stopped"}));
    })
    .contains("off"));
    assert!(problem_with(&|phones| std::fs::remove_file(phones.tailscale.0.join("tailscale")).unwrap()).contains("not find"));
}

fn the_last_use_is_written_once_a_day() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let mut phones = Phones::new();
    network(&phones);
    let cookie = phones.add("pocket");
    let seen = phones.list().with_file_name("phones-seen");
    let list_before = read(&phones.list());
    open_from(&phones, &cookie, POCKET, IPHONE);
    let first = std::fs::metadata(&seen).unwrap();
    assert_eq!(first.permissions().mode() & 0o777, 0o600);
    for ip in [POCKET, TABLET, POCKET] {
        open_from(&phones, &cookie, ip, IPHONE);
    }
    assert_eq!(std::fs::metadata(&seen).unwrap().ino(), first.ino(), "each write makes a new file");
    assert_eq!(read(&phones.list()), list_before, "the list that gives access is never written for this");

    phones.service.stop();
    let mut saved: Value = serde_json::from_str(&read(&seen)).unwrap();
    let time = saved["phones"][0]["seen"].as_i64().unwrap();
    saved["phones"][0]["seen"] = json!(time - 2 * 86_400);
    write(&seen, &saved.to_string());
    let key = start_again(&mut phones);
    let phone = listed(&phones, &key)["phones"][0].clone();
    assert_eq!(phone["used"], json!({"day": time - 2 * 86_400}), "after a restart only the day is known");
    assert_eq!(phone["device"]["model"], json!("iPhone 15 Plus"));
    open_from(&phones, &cookie, POCKET, IPHONE);
    assert_eq!(listed(&phones, &key)["phones"][0]["used"], json!({"minutes": 0}));
    let again: Value = serde_json::from_str(&read(&seen)).unwrap();
    assert!(again["phones"][0]["seen"].as_i64().unwrap() >= time, "a new day is written");

    for damaged in ["", "[]", "{\"phones\": [5, {\"key\": 1}]}"] {
        phones.service.stop();
        write(&seen, damaged);
        let key = start_again(&mut phones);
        assert_eq!(listed(&phones, &key)["phones"][0]["used"], json!(null), "{damaged}");
        assert_eq!(phones.get(&cookie, "/api/works").status, 200, "it gives and takes no access");
    }
}

fn held(path: &std::path::Path) -> std::fs::File {
    let lock = std::fs::File::create(path).unwrap();
    // SAFETY: flock on a descriptor that `lock` owns.
    assert_eq!(unsafe { libc::flock(std::os::fd::AsRawFd::as_raw_fd(&lock), libc::LOCK_EX) }, 0);
    lock
}

fn a_removal_forgets_the_last_use() {
    let phones = Phones::new();
    network(&phones);
    let (lost, kept) = (phones.add("lost"), phones.add("kept"));
    open_from(&phones, &lost, POCKET, IPHONE);
    open_from(&phones, &kept, TABLET, ANDROID);
    let seen = phones.list().with_file_name("phones-seen");
    assert!(read(&seen).contains(POCKET) && read(&seen).contains(TABLET));
    assert_eq!(phones.command(&["remove", "lost"]).code, EXIT_OK);
    assert!(!read(&seen).contains(POCKET) && read(&seen).contains(TABLET));
    let lock = held(&phones.list().with_file_name("phones-seen.lock"));
    std::thread::scope(|scope| {
        let removing = scope.spawn(|| phones.command(&["remove", "kept"]));
        wait_for(4.0, "the end of the access", || (phones.get(&kept, "/api/works").status == 401).then_some(()));
        std::thread::sleep(Duration::from_millis(200));
        assert!(!removing.is_finished(), "a write that runs now could bring the entry back");
        drop(lock);
        assert_eq!(removing.join().unwrap().code, EXIT_OK);
    });
    assert!(!seen.exists());
}

fn a_damaged_list_is_shown_as_damaged() {
    let phones = Phones::new();
    phones.add("pocket");
    let key = phones.service.sign_in();
    write(&phones.list(), &json!({"host": HOST}).to_string());
    assert_eq!(phones.service.get("/api/works", Some(&key)).json()["phones"], json!({"damaged": true}));
    let answer = phones.service.get("/api/phones", Some(&key));
    assert!(answer.status == 500 && answer.text().contains("senpai phone remove --all"), "{}", answer.text());
}

const REMOVE: &str = "/api/phones/remove";

fn disconnect(phones: &Phones, key: Option<&str>, name: &str) -> Response {
    phones.service.call("POST", &phones.service.host(), REMOVE, key, &[], &json!({"name": name}).to_string())
}

fn only_the_computer_disconnects_a_phone() {
    let phones = Phones::new();
    let pocket = FaceId::add(&phones, "pocket", 7);
    let tablet = phones.add_without_face_id("tablet");
    let key = phones.service.sign_in();
    let before = read(&phones.list());
    let body = json!({"name": "tablet"}).to_string();
    let desk = &phones.service.desk;
    write(&desk.tmp.path().join("cups.html"), "<p>cups</p>");
    desk.ok(&["task", "add", "Cups"]);
    desk.ok(&["task", "attach", "1", "cups.html"]);
    let file_token = |answer: Response| answer.json()["files"][0]["url"].as_str().unwrap().split('/').nth(1).unwrap().to_string();
    let of_computer = file_token(phones.service.get("/api/works/build-with-ai/1", Some(&key)));
    let of_phone = file_token(phones.get(&pocket.cookie, "/api/works/build-with-ai/1"));
    let inbox = desk.ok(&["inbox", "--json"])["inbox"].as_str().unwrap().to_string();
    let token = split_url(&inbox).1;
    let (host, port) = (phones.service.host(), phones.service.port());
    let send = |method: &str, host: &str, path: &str, key: Option<&str>, more: &[(&str, &str)]| phones.service.call(method, host, path, key, more, &body).status;

    assert_eq!(pocket.act(&phones, REMOVE, &body).status, 403, "a phone with Face ID");
    assert_eq!(phones.call(&tablet, "POST", REMOVE, &body).status, 403, "a phone without Face ID");
    assert_eq!(phones.call("", "POST", REMOVE, &body).status, 401);
    let with_key = [("Host", HOST), ("Tailscale-User-Login", "ada@example.com"), ("Cookie", tablet.as_str()), ("X-Senpai-Key", key.as_str())];
    assert_eq!(phones.call_as(&with_key, "POST", REMOVE, &body).status, 403, "the key does not count at the door for phones");
    for file_token in [&of_computer, &of_phone] {
        assert_eq!(phones.call(&tablet, "POST", &format!("/{file_token}{REMOVE}"), &body).status, 403);
        assert_ne!(send("POST", &host, &format!("/{file_token}{REMOVE}"), None, &[]), 204);
        assert_eq!(send("POST", &host, REMOVE, Some(file_token), &[]), 401);
    }
    let other_origin = [("Origin", "http://shop.localhost:3000"), ("Cookie", tablet.as_str())];
    assert_eq!(send("POST", &host, REMOVE, None, &other_origin), 401);
    assert_eq!(phones.service.call("OPTIONS", &host, REMOVE, None, &[("Origin", "http://shop.localhost:3000"), ("Access-Control-Request-Headers", "x-senpai-key")], "").header("Access-Control-Allow-Origin"), None);
    assert_eq!(send("POST", &format!("shop.localhost:{port}"), REMOVE, Some(&key), &[]), 404);
    assert_eq!(send("POST", &format!("127.0.0.1:{port}"), REMOVE, Some(&key), &[]), 404);
    assert_eq!(send("POST", &format!("127.0.0.1:{port}"), &format!("{token}api/phones/remove"), Some(&key), &[]), 404, "nor the address with a token");
    assert_ne!(send("GET", &host, REMOVE, Some(&key), &[]), 204);
    for bad in ["", "[]", "{}", "{\"name\": 5}"] {
        assert_eq!(phones.service.call("POST", &host, REMOVE, Some(&key), &[], bad).status, 400, "{bad}");
    }
    assert_eq!(read(&phones.list()), before);
    assert_eq!(send("POST", &host, REMOVE, Some(&key), &[]), 204);
}

fn a_disconnect_does_what_the_command_does() {
    let phones = Phones::new();
    network(&phones);
    let lost = FaceId::add(&phones, "lost", 7);
    let kept = phones.add("kept");
    open_from(&phones, &lost.cookie, POCKET, IPHONE);
    open_from(&phones, &kept, TABLET, ANDROID);
    let key = phones.service.sign_in();
    let seen = phones.list().with_file_name("phones-seen");
    let (list_before, seen_before) = (read(&phones.list()), read(&seen));
    let calls_before = read(&phones.tailscale.0.join("calls"));

    assert_eq!(phones.command(&["remove", "lost"]).code, EXIT_OK);
    let after_command = (read(&phones.list()), read(&seen));
    write(&phones.list(), &list_before);
    write(&seen, &seen_before);
    assert_eq!(phones.get(&lost.cookie, "/api/works").status, 200);
    let answer = disconnect(&phones, Some(&key), "lost");
    assert_eq!(answer.status, 204, "{}", answer.text());
    assert_eq!((read(&phones.list()), read(&seen)), after_command);
    assert_eq!(read(&phones.tailscale.0.join("calls")), calls_before, "the page of the other phones stays shared");

    assert_eq!(phones.get(&lost.cookie, "/api/works").status, 401, "at once");
    assert_eq!(phones.call(&lost.cookie, "POST", "/phone/challenge", "").status, 401);
    assert_eq!(phones.get(&kept, "/api/works").status, 200);
    let list = listed(&phones, &key);
    assert_eq!((list["phones"].as_array().unwrap().len(), &list["phones"][0]["name"]), (1, &json!("kept")));
    assert_eq!(disconnect(&phones, Some(&key), "kept").status, 204);
    let list = listed(&phones, &key);
    assert_eq!((&list["phones"], &list["set_up"]), (&json!([]), &json!(true)));
    phones.add("lost");
}

fn a_disconnect_that_failed_changes_nothing() {
    let phones = Phones::new();
    let cookie = phones.add("pocket");
    let key = phones.service.sign_in();
    let unknown = disconnect(&phones, Some(&key), "tablet");
    assert!(unknown.status == 500 && unknown.text().contains("no phone has the name tablet"), "{}", unknown.text());

    let lock = held(&phones.list().with_extension("lock"));
    std::thread::scope(|scope| {
        let busy = scope.spawn(|| disconnect(&phones, Some(&key), "pocket"));
        std::thread::sleep(Duration::from_millis(300));
        let started = Instant::now();
        assert_eq!(phones.service.get("/api/works", Some(&key)).status, 200);
        assert_eq!(listed(&phones, &key)["phones"][0]["name"], json!("pocket"));
        assert!(started.elapsed() < Duration::from_secs(2), "the page does not wait for it");
        let busy = busy.join().unwrap();
        assert!(busy.status == 500 && busy.text().contains("try again"), "{}", busy.text());
    });
    drop(lock);
    assert_eq!(phones.get(&cookie, "/api/works").status, 200, "the page says that it failed, and it did");
    assert_eq!(disconnect(&phones, Some(&key), "pocket").status, 204);
    assert_eq!(phones.get(&cookie, "/api/works").status, 401);
}
