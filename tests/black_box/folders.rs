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
    ("the_picker_shows_only_what_the_page_can_list", the_picker_shows_only_what_the_page_can_list),
    ("a_person_knows_how_much_a_folder_lists_before_it_is_added", a_person_knows_how_much_a_folder_lists_before_it_is_added),
    ("a_huge_folder_is_not_counted_to_its_end", a_huge_folder_is_not_counted_to_its_end),
    ("a_folder_is_added_once_and_all_of_it_takes_the_place_of_a_part", a_folder_is_added_once_and_all_of_it_takes_the_place_of_a_part),
    ("the_computer_can_add_the_first_folder_and_a_phone_has_no_empty_page", the_computer_can_add_the_first_folder_and_a_phone_has_no_empty_page),
    ("a_stopped_folder_of_the_config_can_be_listed_again", a_stopped_folder_of_the_config_can_be_listed_again),
    ("the_list_of_the_page_follows_the_home_folder", the_list_of_the_page_follows_the_home_folder),
    ("all_of_a_folder_replaces_only_a_part_that_it_lists_too", all_of_a_folder_replaces_only_a_part_that_it_lists_too),
    ("a_stopped_folder_says_who_still_lists_its_documents", a_stopped_folder_says_who_still_lists_its_documents),
    ("a_damaged_config_lets_nothing_in_through_stop_and_undo", a_damaged_config_lets_nothing_in_through_stop_and_undo),
    ("an_undo_passes_the_checks_of_an_added_folder", an_undo_passes_the_checks_of_an_added_folder),
    ("the_count_and_the_list_agree_about_linked_worktrees", the_count_and_the_list_agree_about_linked_worktrees),
    ("a_name_in_another_case_is_not_called_a_link", a_name_in_another_case_is_not_called_a_link),
    ("docs_folders_stay_a_choice_when_the_first_one_is_huge", docs_folders_stay_a_choice_when_the_first_one_is_huge),
    ("a_folder_that_is_saved_twice_stops_at_once", a_folder_that_is_saved_twice_stops_at_once),
    ("an_undo_brings_back_a_folder_that_is_gone_now", an_undo_brings_back_a_folder_that_is_gone_now),
    ("nobody_else_learns_which_folder_stopped", nobody_else_learns_which_folder_stopped),
    ("a_part_that_stopped_outside_the_home_names_the_folder_that_still_lists_it", a_part_that_stopped_outside_the_home_names_the_folder_that_still_lists_it),
    ("a_folder_of_the_page_that_leads_out_of_the_home_lists_nothing", a_folder_of_the_page_that_leads_out_of_the_home_lists_nothing),
    ("a_damaged_config_keeps_the_folders_of_the_page", a_damaged_config_keeps_the_folders_of_the_page),
];

const ACTIONS: &[(&str, &str, &str)] = &[("POST", "stop", "{\"folder\": \"HOME/notes\"}"), ("POST", "undo", "{\"folder\": \"HOME/notes\", \"at\": null}"),
    ("POST", "add", "{\"at\": \"handbook\", \"only\": null}"), ("GET", "inside?at=code", ""), ("GET", "count?at=code", "")];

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
    shop.save(&["handbook", "empty", "code/till"], &[]);
    std::fs::create_dir(shop.person().join("empty")).unwrap();
    let config = shop.phones.service.desk.tmp.path().join("config.yaml");
    let config_before = read(&config);
    assert_eq!(shop.stop("notes"), json!({"at": null}));
    assert_eq!(shop.paths(), ["~/code", "~/handbook", "~/empty", "~/code/till"]);
    assert_eq!(shop.open("notes/cups.md").status, 404);
    assert_eq!(read(&shop.person().join("notes/cups.md")), "# Paper cups\n");
    assert_eq!(shop.stop("empty"), json!({"at": 1}));
    assert_eq!(shop.stop("empty"), json!({"at": null}), "another page was first");
    assert_eq!(shop.stop("code/**/docs"), json!({"at": null}));
    assert_eq!(shop.paths(), ["~/handbook", "~/code/till"]);
    for (name, at) in [("notes", json!(null)), ("code/**/docs", json!(null)), ("empty", json!(1))] {
        assert_eq!(shop.undo(name, at).status, 200, "{name}");
    }
    assert_eq!(shop.paths(), ["~/notes", "~/code", "~/handbook", "~/empty", "~/code/till"], "each one is back in its place");
    assert_eq!(serde_json::from_str::<Value>(&read(&shop.saved())).unwrap(), json!({"added": ["~/handbook", "~/empty", "~/code/till"], "removed": []}));
    assert_eq!(read(&config), config_before);
    std::os::unix::fs::symlink("/usr", shop.person().join("way-out")).unwrap();
    for (name, status) in [("way-out", 500), ("way-out/lib", 500), ("../../usr", 400), ("../bob", 400)] {
        let refused = shop.undo(name, json!(0));
        assert!(refused.status == status && (status == 400 || refused.text().contains("is a link")), "{name}: {}", refused.text());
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
        assert_eq!(phones.call(&tablet, method, path, body).status, on_phone, "{path}: a phone that is unlocked");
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

fn the_picker_shows_only_what_the_page_can_list() {
    let shop = Shop::everyday();
    let person = shop.person();
    write(&person.join(".secret/a.md"), "# Secret\n");
    write(&person.join("vendor/a.md"), "# A\n");
    write(&person.join("empty/words.txt"), "");
    write(&person.join("a*b/a.md"), "# A\n");
    std::os::unix::fs::symlink("/usr", person.join("way-out")).unwrap();
    let inside = |at: &str| shop.get(&format!("/api/folders/inside?at={at}"));
    let listed = |at: &str| {
        let answer = inside(at);
        assert_eq!(answer.status, 200, "{at}: {}", answer.text());
        let folders = answer.json()["folders"].clone();
        folders.as_array().unwrap().iter().map(|row| json!([row["name"], row["isListed"], row["only"]])).collect::<Vec<_>>()
    };
    let home = listed("");
    for row in [json!(["code", false, "docs"]), json!(["handbook", false, null]), json!(["notes", true, null]), json!(["empty", false, null])] {
        assert!(home.contains(&row), "{row} in {home:?}");
    }
    for hidden in [".secret", "vendor", "way-out"] {
        assert!(!home.iter().any(|row| row[0] == json!(hidden)), "{hidden}");
    }
    assert_eq!(listed("empty"), Vec::<Value>::new());
    for (at, why) in [("way-out", "is a link"), ("way-out/lib", "is a link"), (".secret", "does not offer"), ("code/../../..", "does not offer"), ("..", "does not offer"), ("/usr", "does not offer"),
        ("vendor", "does not offer"), ("gone", "is gone"), ("a*b", "with * in its name"), ("notes/cups.md", "not a folder")] {
        for look in ["inside", "count"] {
            let refused = shop.get(&format!("/api/folders/{look}?at={at}"));
            assert!(refused.status == 500 && refused.text().contains(why), "{look} {at}: {}", refused.text());
        }
        let refused = shop.post("add", json!({"at": at, "only": null}));
        assert!(refused.status == 500 && refused.text().contains(why), "add {at}: {}", refused.text());
    }
    assert!(!shop.saved().exists());
}

fn a_person_knows_how_much_a_folder_lists_before_it_is_added() {
    let shop = Shop::new("");
    let person = shop.person();
    for name in ["web", "till", "labels", "stock"] {
        write(&person.join(format!("shops/{name}/docs/deep/a.md")), "# A\n");
        write(&person.join(format!("shops/{name}/README.md")), "# A\n");
        write(&person.join(format!("shops/{name}/node_modules/x/docs/a.md")), "# A\n");
    }
    for at in 0..40 {
        write(&person.join(format!("shops/web/libs/lib-{at}/README.md")), "# A\n");
        write(&person.join(format!("shops/web/libs/lib-{at}/CHANGELOG.md")), "# A\n");
    }
    let count = |at: &str| shop.get(&format!("/api/folders/count?at={at}")).json();
    let everything = |documents: usize, copied: Value| json!({"only": null, "documents": documents, "isMore": false, "isListed": false, "copied": copied});
    let docs = |is_listed: bool| json!({"only": "docs", "documents": 4, "isMore": false, "isListed": is_listed, "places": ["labels", "stock", "till"], "left": 1});
    let copied = json!({"folder": "web/libs", "documents": 80});
    assert_eq!(count("shops"), json!({"path": "~/shops", "cover": null, "ways": [docs(false), everything(88, copied.clone())]}));
    assert_eq!(count("shops/till"), json!({"path": "~/shops/till", "cover": null, "ways": [everything(2, json!(null))]}), "one docs folder is not worth a choice");
    assert_eq!(count("")["ways"].as_array().unwrap().len(), 1, "the home folder has no docs way");
    let add = |at: &str, only: Value| shop.post("add", json!({"at": at, "only": only}));
    assert_eq!(add("shops", json!("docs")).json(), json!({"folder": shop.full("shops/**/docs"), "replaced": false}));
    assert_eq!(shop.list()["documents"].as_array().unwrap().len(), 4, "the page lists what it counted");
    assert_eq!(count("shops"), json!({"path": "~/shops", "cover": null, "ways": [docs(true), everything(88, copied)]}));
    assert_eq!(add("shops", json!(null)).json(), json!({"folder": shop.full("shops"), "replaced": true}));
    assert_eq!(shop.list()["documents"].as_array().unwrap().len(), 88);
    assert_eq!(count("shops/web"), json!({"path": "~/shops/web", "cover": "~/shops", "ways": []}));
}

fn the_computer_can_add_the_first_folder_and_a_phone_has_no_empty_page() {
    let shop = Shop::new("");
    let tablet = shop.phones.add("tablet");
    let link = |page: Response| page.text().split("<a data-place=\"documents\" href=\"#/documents\"").nth(1).and_then(|rest| Some(rest.split('>').next()?.to_string()));
    let on_computer = || link(shop.get("/")).unwrap();
    let on_phone = || {
        assert_eq!(link(shop.phones.get(&tablet, "/")).unwrap(), " hidden", "a page that is still locked says nothing");
        shop.phones.get(&tablet, "/api/works").json()["documents"].clone()
    };
    let (empty, some) = ((" data-empty".to_string(), json!(false)), (String::new(), json!(true)));
    assert_eq!((on_computer(), on_phone()), empty);
    assert_eq!(shop.post("add", json!({"at": "handbook", "only": null})).status, 200);
    assert_eq!((on_computer(), on_phone()), some);
    shop.stop("handbook");
    assert_eq!((on_computer(), on_phone()), empty);
    write(&shop.saved(), "{");
    assert_eq!((on_computer(), on_phone()), some, "a damaged list is not an empty one");
}

fn a_huge_folder_is_not_counted_to_its_end() {
    let shop = Shop::new("");
    for at in 0..5100 {
        write(&shop.person().join(format!("wide/{}/{at}.md", at / 100)), "");
    }
    for at in 0..1003 {
        std::fs::create_dir_all(shop.person().join(format!("many/{at:04}"))).unwrap();
    }
    let ways = shop.get("/api/folders/count?at=").json()["ways"].clone();
    assert_eq!((&ways[0]["documents"], &ways[0]["isMore"]), (&json!(5000), &json!(true)));
    let inside = shop.get("/api/folders/inside?at=many").json();
    assert_eq!((inside["folders"].as_array().unwrap().len(), &inside["left"]), (1000, &json!(3)));
}

fn a_folder_is_added_once_and_all_of_it_takes_the_place_of_a_part() {
    let shop = Shop::everyday();
    let config = shop.phones.service.desk.tmp.path().join("config.yaml");
    let config_before = read(&config);
    let add = |at: &str, only: Value| {
        let answer = shop.post("add", json!({"at": at, "only": only}));
        assert_eq!(answer.status, 200, "{at}: {}", answer.text());
        answer.json()["replaced"].clone()
    };
    let saved = |added: &[&str], removed: &[&str]| {
        let full = |names: &[&str]| names.iter().map(|name| format!("~/{name}")).collect::<Vec<_>>();
        assert_eq!(serde_json::from_str::<Value>(&read(&shop.saved())).unwrap(), json!({"added": full(added), "removed": full(removed)}));
    };
    for _ in 0..2 {
        assert_eq!(add("handbook", json!(null)), json!(false));
        saved(&["handbook"], &[]);
    }
    assert_eq!(add("notes", json!(null)), json!(false), "the config lists it already");
    saved(&["handbook"], &[]);
    assert_eq!(add("code", json!(null)), json!(true));
    saved(&["handbook", "code"], &["code/**/docs"]);
    assert_eq!(shop.paths(), ["~/notes", "~/handbook", "~/code"]);
    shop.stop("notes");
    saved(&["handbook", "code"], &["code/**/docs", "notes"]);
    assert_eq!(add("notes", json!(null)), json!(false));
    saved(&["handbook", "code"], &["code/**/docs"]);
    shop.stop("code");
    assert_eq!(add("code", json!("docs")), json!(false));
    saved(&["handbook"], &[]);
    assert_eq!(read(&config), config_before);
}

fn stopped(list: &Value) -> Vec<Value> {
    let rows = list["stopped"].as_array().unwrap_or_else(|| panic!("no stopped folders: {list}")).iter();
    rows.map(|row| json!([row["path"], row["only"], row["isGone"], row["still"]["path"], row["still"]["isAll"]])).collect()
}

fn a_stopped_folder_of_the_config_can_be_listed_again() {
    let shop = Shop::new("");
    let desk = &shop.phones.service.desk;
    let disk = desk.tmp.path().join("disk/notes");
    write(&disk.join("a.md"), "# Disk\n");
    write(&shop.person().join(".notes/b.md"), "# Dot\n");
    write(&shop.person().join("code/till/plans/c.md"), "# Plan\n");
    let disk = disk.to_str().unwrap();
    desk.configure(&format!("folders: [{disk}, ~/.notes, ~/code/**/plans, ~/gone]\n"));
    let keys = [disk.to_string(), shop.full(".notes"), shop.full("code/**/plans"), shop.full("gone")];
    for key in &keys {
        assert_eq!(shop.post("stop", json!({"folder": key})).status, 200, "{key}");
    }
    assert_eq!(shop.names(), Vec::<String>::new());
    let list = shop.list();
    let row = |path: &str, only: Value, is_gone: bool| json!([path, only, is_gone, null, null]);
    assert_eq!(stopped(&list), [row(disk, json!(null), false), row("~/.notes", json!(null), false), row("~/code", json!("plans"), false), row("~/gone", json!(null), true)]);
    assert_eq!(list["problems"], json!([]), "a stopped folder is no problem");
    for key in keys {
        let folder = list["stopped"].as_array().unwrap().iter().find(|row| row["folder"] == json!(key)).unwrap()["folder"].clone();
        assert_eq!(shop.post("undo", json!({"folder": folder, "at": null})).status, 200, "{key}");
    }
    assert_eq!(shop.names(), ["a.md", "b.md", "plans/c.md"]);
    assert_eq!(stopped(&shop.list()), Vec::<Value>::new());
    shop.stop(".notes");
    shop.phones.service.desk.configure("folders: [~/notes]\n");
    assert_eq!(stopped(&shop.list()), Vec::<Value>::new(), "the config does not name it any more");
}

fn the_list_of_the_page_follows_the_home_folder() {
    let shop = Shop::everyday();
    assert_eq!(shop.post("add", json!({"at": "handbook", "only": null})).status, 200);
    shop.stop("notes");
    shop.stop("code/**/docs");
    assert_eq!(serde_json::from_str::<Value>(&read(&shop.saved())).unwrap(), json!({"added": ["~/handbook"], "removed": ["~/notes", "~/code/**/docs"]}));
    assert_eq!(shop.paths(), ["~/handbook"]);
}

fn all_of_a_folder_replaces_only_a_part_that_it_lists_too() {
    let shop = Shop::new("folders: [~/code/**/.notes, ~/code/**/docs, ~/code/**/pages]\n");
    let person = shop.person();
    write(&person.join("code/till/.notes/a.md"), "# Dot\n");
    write(&person.join("code/till/pages/.git"), "gitdir: /code/till/.git/worktrees/pages\n");
    write(&person.join("code/till/pages/p.md"), "# Page\n");
    assert_eq!(shop.post("add", json!({"at": "code", "only": null})).json()["replaced"], json!(true));
    let list = shop.list();
    let shown: Vec<Value> = rows(&list).iter().map(|row| json!([row[1], row[5]])).collect();
    assert_eq!(shown, [json!([".notes", null]), json!(["pages", null]), json!([null, null])]);
    assert_eq!(shop.names(), [".notes/a.md", "pages/p.md", "shop-web/README.md", "shop-web/docs/refunds.md", "till/docs/taxes.md"]);
    assert_eq!(stopped(&list), Vec::<Value>::new(), "code has one row for its docs");
    shop.stop("code");
    assert_eq!(stopped(&shop.list()), [json!(["~/code", "docs", false, null, null])]);
}

fn a_stopped_folder_says_who_still_lists_its_documents() {
    let shop = Shop::new("folders: [~/notes, ~/notes/meetings, ~/code, ~/code/**/docs, ~/handbook]\n");
    shop.stop("notes/meetings");
    shop.stop("code");
    shop.stop("handbook");
    let seen = stopped(&shop.list());
    assert_eq!(seen, [json!(["~/notes/meetings", null, false, "~/notes", true]), json!(["~/code", null, false, "~/code", false]), json!(["~/handbook", null, false, null, null])]);
    shop.stop("notes");
    let seen = stopped(&shop.list());
    assert_eq!(seen[..2], [json!(["~/notes", null, false, null, null]), json!(["~/notes/meetings", null, false, null, null])]);
    shop.undo("notes/meetings", json!(null));
    assert_eq!(stopped(&shop.list())[0], json!(["~/notes", null, false, "~/notes/meetings", false]));

    assert_eq!(shop.post("add", json!({"at": "notes/meetings", "only": null})).status, 200);
    shop.save(&["handbook", "handbook/staff"], &[]);
    shop.phones.service.desk.configure("folders: []\n");
    shop.stop("handbook/staff");
    let query = format!("/api/documents?stopped={}", shop.full("handbook/staff"));
    assert_eq!(stopped(&shop.get(&query).json()), [json!(["~/handbook/staff", null, false, "~/handbook", true])]);
    assert_eq!(stopped(&shop.get(&format!("/api/documents?stopped={}", shop.full("handbook"))).json()), Vec::<Value>::new(), "it is listed");
    let outside = shop.phones.service.desk.tmp.path().join("outside");
    std::os::unix::fs::symlink(shop.phones.service.desk.tmp.path(), shop.person().join("way-out")).unwrap();
    for asked in [outside.display().to_string(), "/var/root".into(), shop.full("way-out/outside"), shop.full("way-out")] {
        assert_eq!(stopped(&shop.get(&format!("/api/documents?stopped={asked}")).json()), Vec::<Value>::new(), "{asked}");
    }
    assert_eq!(stopped(&shop.get(&format!("/api/documents?stopped={}", shop.full("lost"))).json())[0][2], json!(true));
}

fn a_damaged_config_lets_nothing_in_through_stop_and_undo() {
    let shop = Shop::everyday();
    shop.save(&["handbook", "gone"], &[]);
    shop.stop("notes");
    let damaged = "folders:\n\t- ~/notes\n";
    let desk = &shop.phones.service.desk;
    desk.configure(damaged);
    let outside = desk.tmp.path().join("outside");
    write(&outside.join("a.md"), "# Secret\n");
    for folder in [outside.to_str().unwrap().to_string(), shop.full("code/**/docs")] {
        let before = read(&shop.saved());
        let refused = shop.post("stop", json!({"folder": folder}));
        assert!(refused.status == 500 && refused.text().contains("config.yaml"), "{folder}: {}", refused.text());
        assert_eq!(shop.post("undo", json!({"folder": folder, "at": null})).status, 500, "{folder}");
        assert_eq!(read(&shop.saved()), before);
    }
    assert_eq!(shop.post("undo", json!({"folder": outside, "at": 0})).status, 500);
    let saved = || serde_json::from_str::<Value>(&read(&shop.saved())).unwrap();
    assert_eq!(shop.undo("notes", json!(null)).json(), json!({"isListed": false}), "it comes back with the config");
    assert_eq!(saved()["removed"], json!([]));
    assert_eq!(saved()["added"].as_array().unwrap().len(), 2, "a folder of the config is not one of the page: {}", saved());
    let at = shop.stop("handbook")["at"].clone();
    assert_eq!(shop.undo("handbook", at).json(), json!({"isListed": true}));
    assert_eq!(shop.names(), ["opening.md", "staff/tips.md"]);
    desk.configure("folders: [~/notes, ~/code/**/docs]\n");
    assert_eq!(shop.paths(), ["~/notes", "~/code", "~/handbook", "~/gone"]);
}

fn an_undo_passes_the_checks_of_an_added_folder() {
    let shop = Shop::everyday();
    write(&shop.person().join(".secret/a.md"), "# Secret\n");
    for (name, why) in [(".secret", "does not offer"), ("vendor", "does not offer"), ("gone/.secret", "does not offer"), ("notes/cups.md", "not a folder"), ("code/**/.secret", "does not offer")] {
        let refused = shop.undo(name, json!(0));
        assert!(refused.status == 500 && refused.text().contains(why), "{name}: {}", refused.text());
    }
    assert_eq!(shop.undo("handbook", json!(null)).status, 500, "nobody stopped it");
    assert!(!shop.saved().exists());
}

fn docs_folders_stay_a_choice_when_the_first_one_is_huge() {
    let shop = Shop::new("");
    for at in 0..5001 {
        write(&shop.person().join(format!("shops/a/docs/{at}.md")), "");
    }
    write(&shop.person().join("shops/b/docs/b.md"), "");
    let ways = shop.get("/api/folders/count?at=shops").json()["ways"].clone();
    assert_eq!(ways[0], json!({"only": "docs", "documents": 5000, "isMore": true, "isListed": false, "places": ["a", "b"], "left": 0}));
}

fn a_folder_that_is_saved_twice_stops_at_once() {
    let shop = Shop::new("");
    write(&shop.saved(), &json!({"added": [shop.full("handbook"), "~/notes", "~/handbook"], "removed": []}).to_string());
    assert_eq!(shop.stop("handbook"), json!({"at": 0}));
    assert_eq!(shop.paths(), ["~/notes"]);
}

fn an_undo_brings_back_a_folder_that_is_gone_now() {
    let shop = Shop::new("");
    shop.save(&["handbook", "old", "notes"], &[]);
    let person = shop.person();
    assert_eq!(shop.stop("handbook"), json!({"at": 0}));
    assert_eq!(shop.stop("old"), json!({"at": 0}));
    std::fs::rename(person.join("handbook"), person.join("moved")).unwrap();
    assert_eq!(shop.undo("old", json!(0)).status, 200);
    std::os::unix::fs::symlink("/usr", person.join("handbook")).unwrap();
    let refused = shop.undo("handbook", json!(0));
    assert!(refused.status == 500 && refused.text().contains("is a link"), "{}", refused.text());
    std::fs::remove_file(person.join("handbook")).unwrap();
    std::os::unix::fs::symlink("/usr/nothing", person.join("handbook")).unwrap();
    assert_eq!(shop.undo("handbook", json!(0)).status, 500, "a link that leads nowhere now");
    std::fs::remove_file(person.join("handbook")).unwrap();
    assert_eq!(shop.undo("handbook", json!(0)).status, 200);
    assert_eq!(shop.paths(), ["~/handbook", "~/old", "~/notes"]);
}

fn nobody_else_learns_which_folder_stopped() {
    let shop = Shop::everyday();
    let phone = shop.phones.add("pocket");
    shop.stop("notes");
    let query = format!("/api/documents?stopped={}", shop.full("handbook"));
    assert_eq!(stopped(&shop.get(&query).json()).len(), 2);
    let inbox = shop.phones.service.desk.ok(&["inbox", "--json"])["inbox"].as_str().unwrap().to_string();
    for answer in [shop.phones.get(&phone, "/api/documents"), shop.phones.get(&phone, &query), get(&format!("{inbox}{}", &query[1..]))] {
        assert_eq!(answer.status, 200);
        assert!(answer.json().get("stopped").is_none() && !answer.text().contains("/notes") && !answer.text().contains("/handbook"), "{}", answer.text());
    }
}

fn a_part_that_stopped_outside_the_home_names_the_folder_that_still_lists_it() {
    let shop = Shop::new("");
    let desk = &shop.phones.service.desk;
    let disk = std::fs::canonicalize(desk.tmp.path()).unwrap().join("disk");
    write(&disk.join("till/docs/a.md"), "# A\n");
    let (whole, part) = (disk.display().to_string(), format!("{}/**/docs", disk.display()));
    desk.configure(&format!("folders: [\"{whole}\", \"{part}\"]\n"));
    assert_eq!(shop.post("stop", json!({"folder": part})).json(), json!({"at": null}));
    let list = shop.get(&format!("/api/documents?stopped={part}")).json();
    assert_eq!(list["stopped"][0]["still"], json!({"path": whole, "only": null, "isAll": true}), "{}", list["stopped"]);
}

fn a_folder_of_the_page_that_leads_out_of_the_home_lists_nothing() {
    use std::os::unix::fs::symlink;
    let shop = Shop::new("");
    let outside = std::fs::canonicalize(shop.phones.service.desk.tmp.path()).unwrap().join("outside");
    write(&outside.join("deep/secret.md"), "# Blue secret\n");
    shop.save(&["drafts", "gone/deep", "notes"], &[]);
    symlink(&outside, shop.person().join("drafts")).unwrap();
    symlink(&outside, shop.person().join("gone")).unwrap();
    let list = shop.list();
    let problems: Vec<&Value> = list["sources"].as_array().unwrap().iter().map(|source| &source["problem"]).collect();
    assert_eq!(problems, [&json!("Leads to another folder"), &json!("Leads to another folder"), &json!(null)]);
    assert!(list["problems"][0].as_str().unwrap().contains("is a link to"), "{}", list["problems"]);
    let address = format!("/api/documents{}/deep/secret.md", outside.display());
    for path in ["/api/documents", "/api/search?q=secret", address.as_str()] {
        assert!(!shop.get(path).text().contains("Blue secret"), "{path}");
    }
    let config = format!("folders: [\"{}\"]\n", shop.full("drafts"));
    shop.phones.service.desk.configure(&config);
    assert!(shop.get("/api/documents").text().contains("Blue secret"), "the config accepts a link");
}

fn the_count_and_the_list_agree_about_linked_worktrees() {
    let shop = Shop::new("");
    let person = shop.person();
    for name in ["web", "till", "labels"] {
        write(&person.join(format!("shops/{name}/docs/a.md")), "# A\n");
    }
    write(&person.join("shops/labels/docs/.git"), "gitdir: /shops/labels/.git/worktrees/docs\n");
    write(&person.join("shops/web-fix/.git"), "gitdir: /shops/web/.git/worktrees/web-fix\n");
    write(&person.join("shops/web-fix/docs/a.md"), "# A\n");
    let ways = shop.get("/api/folders/count?at=shops").json()["ways"].clone();
    assert_eq!(shop.post("add", json!({"at": "shops", "only": "docs"})).status, 200);
    assert_eq!((&ways[0]["documents"], shop.names().len()), (&json!(3), 3));
    assert_eq!(shop.post("add", json!({"at": "shops", "only": null})).status, 200);
    shop.stop("shops/**/docs");
    assert_eq!((&ways[1]["documents"], shop.names().len()), (&json!(2), 2));
    let inside = shop.get("/api/folders/inside?at=shops").json();
    let listed: Vec<Value> = inside["folders"].as_array().unwrap().iter().map(|row| json!([row["name"], row["isListed"]])).collect();
    assert_eq!(listed, [json!(["labels", true]), json!(["till", true]), json!(["web", true]), json!(["web-fix", false])]);
}

fn a_name_in_another_case_is_not_called_a_link() {
    let shop = Shop::everyday();
    if !shop.person().join("HANDBOOK").exists() {
        return;
    }
    let refused = shop.post("add", json!({"at": "HANDBOOK", "only": null}));
    assert!(refused.status == 500 && !refused.text().contains("link") && refused.text().contains("/handbook"), "{}", refused.text());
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
