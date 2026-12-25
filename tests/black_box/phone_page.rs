use std::time::{Duration, Instant};

use crate::address::ActivatedService;
use crate::phone::{Phones, HOST};
use crate::phone_acts::FaceId;
use crate::support::*;

pub const TESTS: &[(&str, fn())] = &[
    ("without_phones_the_page_stays_as_it_is", without_phones_the_page_stays_as_it_is),
    ("the_page_tells_which_device_a_phone_is", the_page_tells_which_device_a_phone_is),
    ("a_device_that_tailscale_does_not_know_is_not_guessed", a_device_that_tailscale_does_not_know_is_not_guessed),
    ("only_a_look_at_the_page_asks_tailscale", only_a_look_at_the_page_asks_tailscale),
    ("a_tailscale_that_does_not_answer_stops_nothing", a_tailscale_that_does_not_answer_stops_nothing),
    ("the_last_use_is_written_once_a_day", the_last_use_is_written_once_a_day),
    ("a_removal_forgets_the_last_use", a_removal_forgets_the_last_use),
    ("a_damaged_list_is_shown_as_damaged", a_damaged_list_is_shown_as_damaged),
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

fn listed(phones: &Phones, key: &str) -> Value {
    let answer = phones.service.get("/api/phones", Some(key));
    assert_eq!(answer.status, 200, "{}", answer.text());
    answer.json()
}

fn asked(phones: &Phones) -> usize {
    read(&phones.tailscale.0.join("calls")).lines().filter(|call| *call == "status --json").count()
}

fn without_phones_the_page_stays_as_it_is() {
    let service = ActivatedService::new();
    let key = service.sign_in();
    assert!(service.get("/api/works", Some(&key)).json().get("phones").is_none());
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
    phones.add("drawer");
    open_from(&phones, &pocket.cookie, POCKET, IPHONE);
    open_from(&phones, &tablet, TABLET, ANDROID);
    let key = phones.service.sign_in();
    assert_eq!(phones.service.get("/api/phones", None).status, 401);
    let list = listed(&phones, &key);
    let [pocket_row, tablet_row, drawer_row] = [0, 1, 2].map(|at| list["phones"][at].clone());
    assert_eq!((&pocket_row["name"], &pocket_row["acts"], &pocket_row["here"], &pocket_row["used"]), (&json!("pocket"), &json!(true), &json!(false), &json!({"minutes": 0})));
    assert!(pocket_row["added"].as_str().unwrap().ends_with('Z'));
    assert_eq!(pocket_row["device"], json!({"kind": "iPhone", "model": "iPhone 15 Plus", "name": "iphone-15-plus", "browser": "Safari 26", "account": null}));
    assert_eq!(tablet_row["acts"], json!(false));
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
    std::fs::remove_file(phones.tailscale.0.join("hangs")).unwrap();

    let mut problem_with = |prepare: &dyn Fn(&Phones)| {
        prepare(&phones);
        phones.service.stop();
        phones.service.start();
        let key = phones.service.sign_in();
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
    phones.service.start();
    let key = phones.service.sign_in();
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
        phones.service.start();
        let key = phones.service.sign_in();
        assert_eq!(listed(&phones, &key)["phones"][0]["used"], json!(null), "{damaged}");
        assert_eq!(phones.get(&cookie, "/api/works").status, 200, "it gives and takes no access");
    }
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
    assert_eq!(phones.command(&["remove", "kept"]).code, EXIT_OK);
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
