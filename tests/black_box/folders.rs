use std::path::PathBuf;

use crate::phone::Phones;
use crate::support::*;
use crate::work::Desk;

pub const TESTS: &[(&str, fn())] = &[
    ("the_list_of_the_page_changes_the_list_of_the_config", the_list_of_the_page_changes_the_list_of_the_config),
    ("a_damaged_list_of_the_page_never_lists_more", a_damaged_list_of_the_page_never_lists_more),
    ("each_folder_says_what_it_lists_and_what_is_wrong", each_folder_says_what_it_lists_and_what_is_wrong),
    ("a_folder_inside_a_listed_one_counts_only_when_its_documents_are_there", a_folder_inside_a_listed_one_counts_only_when_its_documents_are_there),
    ("a_phone_sees_the_folders", a_phone_sees_the_folders),
    ("a_damaged_config_keeps_the_folders_of_the_page", a_damaged_config_keeps_the_folders_of_the_page),
];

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
