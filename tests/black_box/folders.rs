use std::path::PathBuf;

use crate::phone::Phones;
use crate::phone_acts::FaceId;
use crate::support::*;
use crate::work::Desk;

pub const TESTS: &[(&str, fn())] = &[
    ("the_list_of_the_page_changes_the_list_of_the_config", the_list_of_the_page_changes_the_list_of_the_config),
    ("a_damaged_list_of_the_page_never_lists_more", a_damaged_list_of_the_page_never_lists_more),
    ("each_folder_says_what_it_lists_and_what_is_wrong", each_folder_says_what_it_lists_and_what_is_wrong),
    ("a_folder_inside_a_listed_one_counts_only_when_its_documents_are_there", a_folder_inside_a_listed_one_counts_only_when_its_documents_are_there),
    ("a_phone_sees_the_folders", a_phone_sees_the_folders),
    ("a_folder_stops_and_comes_back_without_a_change_to_the_config", a_folder_stops_and_comes_back_without_a_change_to_the_config),
    ("only_the_computer_changes_the_folders", only_the_computer_changes_the_folders),
    ("a_change_never_replaces_a_damaged_list", a_change_never_replaces_a_damaged_list),
    ("a_change_that_cannot_be_written_says_so", a_change_that_cannot_be_written_says_so),
    ("two_pages_that_change_the_folders_lose_nothing", two_pages_that_change_the_folders_lose_nothing),
    ("a_damaged_config_keeps_the_folders_of_the_page", a_damaged_config_keeps_the_folders_of_the_page),
];

const ACTIONS: &[(&str, &str, &str)] = &[("POST", "stop", "{\"folder\": \"HOME/notes\"}"), ("POST", "undo", "{\"folder\": \"HOME/notes\", \"at\": null}")];

/// An invented home with a shop in it, and a browser that is signed in.
struct Shop {
    phones: Phones,
    key: String,
}

impl Shop {
    fn new(config: &str) -> Self {
        let desk = Desk::new();
        let person = desk.person();
        for (name, text) in [
            ("notes/meetings/may.md", "# Shop meeting\n"),
            ("notes/cups.md", "# Paper cups\n"),
            ("code/shop-web/docs/refunds.md", "# Refund rules\n"),
            ("code/shop-web/README.md", "# Shop web\n"),
            ("code/till/docs/taxes.md", "# Taxes\n"),
            ("handbook/opening.md", "# Open the shop\n"),
            ("handbook/staff/tips.md", "# Tips\n"),
        ] {
            write(&person.join(name), text);
        }
        desk.configure(config);
        let phones = Phones::of(desk);
        let key = phones.service.sign_in();
        Self { phones, key }
    }

    fn everyday() -> Self {
        Self::new("folders: [~/notes, ~/code/**/docs]\n")
    }

    fn person(&self) -> PathBuf {
        self.phones.service.desk.person()
    }

    fn saved(&self) -> PathBuf {
        self.phones.service.desk.home().join("folders.json")
    }

    fn save(&self, added: &[&str], removed: &[&str]) {
        let full = |names: &[&str]| names.iter().map(|name| format!("{}/{name}", self.person().display())).collect::<Vec<_>>();
        write(&self.saved(), &json!({"added": full(added), "removed": full(removed)}).to_string());
    }

    fn get(&self, path: &str) -> Response {
        self.phones.service.get(path, Some(&self.key))
    }

    fn full(&self, name: &str) -> String {
        format!("{}/{name}", self.person().display())
    }

    fn post(&self, action: &str, body: Value) -> Response {
        let service = &self.phones.service;
        service.call("POST", &service.host(), &format!("/api/folders/{action}"), Some(&self.key), &[], &body.to_string())
    }

    fn stop(&self, name: &str) -> Value {
        let answer = self.post("stop", json!({"folder": self.full(name)}));
        assert_eq!(answer.status, 200, "{name}: {}", answer.text());
        answer.json()
    }

    fn undo(&self, name: &str, at: Value) -> Response {
        self.post("undo", json!({"folder": self.full(name), "at": at}))
    }

    fn paths(&self) -> Vec<String> {
        rows(&self.list()).iter().map(|row| row[0].as_str().unwrap().to_string()).collect()
    }

    fn list(&self) -> Value {
        let answer = self.get("/api/documents");
        assert_eq!(answer.status, 200, "{}", answer.text());
        answer.json()
    }

    fn names(&self) -> Vec<String> {
        let list = self.list();
        let mut names: Vec<_> = list["documents"].as_array().unwrap().iter().map(|one| one["name"].as_str().unwrap().to_string()).collect();
        names.sort();
        names
    }

    fn open(&self, name: &str) -> Response {
        self.get(&format!("/api/documents{}/{name}", self.person().display()))
    }
}

/// The rows of the table: path, what it lists, where it was added, documents, places, what holds it, what is wrong.
fn rows(list: &Value) -> Vec<Value> {
    let rows = list["sources"].as_array().unwrap().iter();
    rows.map(|row| json!([row["path"], row["only"], row["from"], row["documents"], row["places"], row["inside"], row["problem"]])).collect()
}

fn each_folder_says_what_it_lists_and_what_is_wrong() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let shop = Shop::new("folders: [~/notes, ~/code/**/docs, ~/recipes, ~/private, ~/notes/cups.md, ~/code/**/plans, ~/linked]\n");
    let person = shop.person();
    write(&person.join("code/till/docs/old/docs/first.md"), "# First\n");
    write(&person.join("private/pay.md"), "# Pay\n");
    write(&person.join("elsewhere/a.md"), "# A\n");
    symlink(person.join("elsewhere"), person.join("linked")).unwrap();
    std::fs::set_permissions(person.join("private"), std::fs::Permissions::from_mode(0o000)).unwrap();
    shop.save(&["notes/meetings", "handbook"], &[]);
    let list = shop.list();
    std::fs::set_permissions(person.join("private"), std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(
        rows(&list),
        [
            json!(["~/notes", null, "config", 2, 1, null, null]),
            json!(["~/code", "docs", "config", 3, 2, null, null]),
            json!(["~/recipes", null, "config", 0, 0, null, "Not found"]),
            json!(["~/private", null, "config", 0, 0, null, "No permission to read it"]),
            json!(["~/notes/cups.md", null, "config", 0, 0, null, "Not a folder"]),
            json!(["~/code", "plans", "config", 0, 0, null, "No plans folder inside"]),
            json!(["~/linked", null, "config", 1, 1, null, null]),
            json!(["~/notes/meetings", null, "page", 1, 1, "~/notes", null]),
            json!(["~/handbook", null, "page", 2, 1, null, null]),
        ]
    );
    assert_eq!(list["documents"].as_array().unwrap().len(), 8, "a document in two folders is one document: {list}");
    assert!(!list["problems"].to_string().contains("**"), "{list}");
}

fn a_folder_inside_a_listed_one_counts_only_when_its_documents_are_there() {
    use std::os::unix::fs::symlink;
    let shop = Shop::new("folders: [~/code, ~/code/**/docs, ~/code/build/guide, ~/code/till-fix/docs, ~/code/linked]\n");
    let person = shop.person();
    write(&person.join("code/build/guide/a.md"), "# Guide\n");
    write(&person.join("code/till-fix/.git"), "gitdir: /code/till/.git/worktrees/till-fix\n");
    write(&person.join("code/till-fix/docs/fix.md"), "# Fix\n");
    symlink(person.join("handbook"), person.join("code/linked")).unwrap();
    let inside: Vec<Value> = rows(&shop.list()).iter().map(|row| row[5].clone()).collect();
    assert_eq!(inside, [json!(null), json!("~/code"), json!(null), json!(null), json!(null)]);
}

fn a_phone_sees_the_folders() {
    let shop = Shop::everyday();
    let cookie = shop.phones.add("pocket");
    let seen = shop.phones.get(&cookie, "/api/documents").json();
    assert_eq!(rows(&seen), rows(&shop.list()));
}

fn a_folder_stops_and_comes_back_without_a_change_to_the_config() {
    let shop = Shop::everyday();
    shop.save(&["handbook", "gone", "code/till"], &[]);
    let config = shop.phones.service.desk.tmp.path().join("config.yaml");
    let config_before = read(&config);
    assert_eq!(shop.stop("notes"), json!({"at": null}));
    assert_eq!(shop.paths(), ["~/code", "~/handbook", "~/gone", "~/code/till"]);
    assert_eq!(shop.open("notes/cups.md").status, 404);
    assert_eq!(read(&shop.person().join("notes/cups.md")), "# Paper cups\n");
    assert_eq!(shop.stop("gone"), json!({"at": 1}));
    assert_eq!(shop.stop("gone"), json!({"at": null}), "another page was first");
    assert_eq!(shop.stop("code/**/docs"), json!({"at": null}));
    assert_eq!(shop.paths(), ["~/handbook", "~/code/till"]);
    for (name, at) in [("notes", json!(null)), ("code/**/docs", json!(null)), ("gone", json!(1))] {
        assert_eq!(shop.undo(name, at).status, 204, "{name}");
    }
    assert_eq!(shop.paths(), ["~/notes", "~/code", "~/handbook", "~/gone", "~/code/till"], "each one is back in its place");
    assert_eq!(serde_json::from_str::<Value>(&read(&shop.saved())).unwrap(), json!({"added": [shop.full("handbook"), shop.full("gone"), shop.full("code/till")], "removed": []}));
    assert_eq!(read(&config), config_before);
    std::os::unix::fs::symlink("/usr", shop.person().join("way-out")).unwrap();
    for (name, why) in [("way-out", "is a link"), ("way-out/lib", "is a link"), ("../../usr", "full path"), ("../bob", "full path")] {
        let refused = shop.undo(name, json!(0));
        assert!(refused.status >= 400 && refused.text().contains(why), "{name}: {}", refused.text());
    }
    let refused = shop.post("undo", json!({"folder": "/usr/share", "at": 0}));
    assert!(refused.status == 500 && refused.text().contains("in your home folder"), "{}", refused.text());
    assert_eq!(shop.paths().len(), 5);
}

fn only_the_computer_changes_the_folders() {
    let shop = Shop::everyday();
    let phones = &shop.phones;
    let pocket = FaceId::add(phones, "pocket", 7);
    let tablet = phones.add("tablet");
    let service = &phones.service;
    let inbox = service.desk.ok(&["inbox", "--json"])["inbox"].as_str().unwrap().to_string();
    let token = split_url(&inbox).1;
    let (host, port) = (service.host(), service.port());
    let from_shop = [("Origin", "http://shop.localhost:3000")];
    for (method, name, body) in ACTIONS {
        let path = &format!("/api/folders/{name}");
        let body = &body.replace("HOME", &shop.person().display().to_string());
        let send = |host: &str, path: &str, key: Option<&str>, more: &[(&str, &str)]| service.call(method, host, path, key, more, body);
        let on_phone = if *method == "GET" { 404 } else { 403 };
        if *method == "POST" {
            assert_eq!(pocket.act(phones, path, body).status, 403, "{path}: a phone with Face ID");
        }
        assert_eq!(phones.call(&tablet, method, path, body).status, on_phone, "{path}: a phone that only looks");
        assert_eq!(phones.call("", method, path, body).status, 401, "{path}");
        let with_key = [("Host", phones.host.as_str()), ("Tailscale-User-Login", "ada@example.com"), ("Cookie", tablet.as_str()), ("X-Senpai-Key", shop.key.as_str())];
        assert_eq!(phones.call_as(&with_key, method, path, body).status, on_phone, "{path}: the key does not count at the door for phones");
        for key in [None, Some(""), Some("wrong")] {
            assert_eq!(send(&host, path, key, &from_shop).status, 401, "{path} {key:?}");
        }
        assert_eq!(send(&format!("shop.localhost:{port}"), path, Some(&shop.key), &[]).status, 404, "{path}");
        assert_eq!(send(&format!("127.0.0.1:{port}"), &format!("{token}{}", &path[1..]), Some(&shop.key), &[]).status, 404, "{path}: the address with a token");
        let asked = service.call("OPTIONS", &host, path, None, &[from_shop[0], ("Access-Control-Request-Headers", "x-senpai-key")], "");
        assert_eq!(asked.header("Access-Control-Allow-Origin"), None);
        if *method == "POST" {
            assert_eq!(service.get(path, Some(&shop.key)).status, 404, "{path} by GET");
        }
    }
    assert!(!shop.saved().exists());
    for (method, name, _) in ACTIONS.iter().filter(|(method, ..)| *method == "POST") {
        for bad in ["", "[]", "{}", "{\"folder\": 5}", "{\"folder\": \"notes\"}", "{\"at\": 5}"] {
            assert_eq!(service.call(method, &host, &format!("/api/folders/{name}"), Some(&shop.key), &[], bad).status, 400, "{name} {bad}");
        }
    }
    assert!(!shop.saved().exists());
}

fn a_change_never_replaces_a_damaged_list() {
    let shop = Shop::everyday();
    for text in ["{", "{\"added\": [5], \"removed\": []}", "{\"added\": [], \"removed\": [], \"later\": 1}"] {
        write(&shop.saved(), text);
        for (_, name, body) in ACTIONS.iter().filter(|(method, ..)| *method == "POST") {
            let refused = shop.post(name, serde_json::from_str(&body.replace("HOME", &shop.person().display().to_string())).unwrap());
            assert!(refused.status == 500 && refused.text().contains("damaged") && refused.text().contains("folders.json"), "{name}: {}", refused.text());
        }
        assert_eq!(read(&shop.saved()), text);
    }
}

fn a_change_that_cannot_be_written_says_so() {
    use std::os::unix::fs::PermissionsExt;
    let shop = Shop::everyday();
    shop.stop("notes");
    let home = shop.phones.service.desk.home();
    let before = read(&shop.saved());
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o500)).unwrap();
    let refused = shop.post("stop", json!({"folder": shop.full("code/**/docs")}));
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(refused.status == 500 && refused.text().contains("unable to write"), "{}", refused.text());
    assert_eq!((read(&shop.saved()), shop.paths()), (before, vec!["~/code".to_string()]));
}

fn two_pages_that_change_the_folders_lose_nothing() {
    let names: Vec<String> = (0..24).map(|at| format!("notes/part-{at}")).collect();
    let shop = Shop::new("");
    shop.save(&names.iter().map(String::as_str).collect::<Vec<_>>(), &[]);
    std::thread::scope(|scope| {
        for name in &names[..20] {
            scope.spawn(|| shop.stop(name));
        }
    });
    assert_eq!(shop.paths(), names[20..].iter().map(|name| format!("~/{name}")).collect::<Vec<_>>());
}

fn the_list_of_the_page_changes_the_list_of_the_config() {
    let shop = Shop::everyday();
    let all = ["cups.md", "docs/refunds.md", "docs/taxes.md", "meetings/may.md"];
    assert_eq!(shop.names(), all);
    shop.save(&["handbook"], &["notes"]);
    assert_eq!(shop.names(), ["docs/refunds.md", "docs/taxes.md", "opening.md", "staff/tips.md"]);
    assert_eq!(shop.open("handbook/opening.md").status, 200);
    assert_eq!(shop.open("notes/cups.md").status, 404, "a folder that was taken off opens no document");
    assert_eq!(shop.get("/api/search?q=cups").json()["total"], json!(0));
    shop.save(&["code/**/docs", "handbook"], &["code/**/docs", "notes"]);
    assert_eq!(shop.names().len(), 4, "a folder in both lists is added, because the page takes it off both");
    shop.save(&[], &["gone"]);
    assert_eq!(shop.names(), all);
}

fn a_damaged_list_of_the_page_never_lists_more() {
    let shop = Shop::everyday();
    let handbook = format!("{}/handbook", shop.person().display());
    let half = json!({"added": [handbook, 5, "handbook"], "removed": []}).to_string();
    let unknown_removed = json!({"added": [handbook], "removed": [5]}).to_string();
    let handbook_only = ["opening.md", "staff/tips.md"];
    let with_config = ["cups.md", "docs/refunds.md", "docs/taxes.md", "meetings/may.md", "opening.md", "staff/tips.md"];
    let newer = json!({"added": [handbook], "removed": [], "only_from": "monday"}).to_string();
    for (text, names) in [
        ("", &[][..]),
        ("{\"added\": [", &[]),
        ("[]", &[]),
        ("{}", &[]),
        (newer.as_str(), &[]),
        (half.as_str(), &with_config),
        (unknown_removed.as_str(), &handbook_only),
        ("{\"added\": [], \"removed\": \"notes\"}", &[]),
    ] {
        write(&shop.saved(), text);
        assert_eq!(shop.names(), names, "{text}");
        let list = shop.list();
        assert_eq!(list["unread"][0]["file"], json!("folders.json"), "{text}: {list}");
        assert!(list["unread"][0]["why"].as_str().unwrap().contains("damaged"), "{list}");
        assert_eq!(read(&shop.saved()), text, "it stays for the person to repair");
        assert!(shop.get("/api/search?q=cups").json()["problems"][0].as_str().unwrap().contains("folders.json"), "{text}");
    }
    write(&shop.saved(), "{");
    let refused = shop.open("notes/cups.md");
    assert!(refused.status == 500 && refused.text().contains("folders.json"), "{}", refused.text());
}

fn a_damaged_config_keeps_the_folders_of_the_page() {
    let shop = Shop::everyday();
    shop.save(&["handbook"], &["notes"]);
    let damaged = "folders:\n\t- ~/notes\n";
    shop.phones.service.desk.configure(damaged);
    assert_eq!(shop.names(), ["opening.md", "staff/tips.md"]);
    let list = shop.list();
    assert_eq!(list["unread"], json!([{"file": "config.yaml", "why": "line 2: a tab cannot indent YAML"}]));
    assert_eq!(shop.open("handbook/opening.md").status, 200);
    let refused = shop.open("code/till/docs/taxes.md");
    assert!(refused.status == 500 && refused.text().contains("line 2"), "{}", refused.text());
    assert_eq!(read(&shop.phones.service.desk.tmp.path().join("config.yaml")), damaged);
}
