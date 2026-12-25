use crate::phone::{waiting_review, Phones};
use crate::phone_acts::{hex, Answer, FaceId, APPROVE, UNLOCKED};
use crate::support::*;
use sha2::{Digest, Sha256};

pub const TESTS: &[(&str, fn())] = &[
    ("face_id_gives_a_key_that_lives_while_the_page_is_in_front", face_id_gives_a_key_that_lives_while_the_page_is_in_front),
    ("a_used_or_replaced_answer_unlocks_nothing", a_used_or_replaced_answer_unlocks_nothing),
    ("an_answer_counts_only_for_what_it_was_asked_for", an_answer_counts_only_for_what_it_was_asked_for),
    ("a_key_works_only_for_its_own_phone", a_key_works_only_for_its_own_phone),
    ("a_disconnect_or_a_restart_ends_the_key", a_disconnect_or_a_restart_ends_the_key),
    ("each_page_of_a_phone_has_the_lock_and_no_data", each_page_of_a_phone_has_the_lock_and_no_data),
    ("a_locked_phone_gets_no_data_from_any_address", a_locked_phone_gets_no_data_from_any_address),
    ("a_file_opens_only_while_its_phone_is_unlocked", a_file_opens_only_while_its_phone_is_unlocked),
    ("a_locked_phone_leaves_no_trace", a_locked_phone_leaves_no_trace),
    ("a_phone_without_face_id_gets_no_key", a_phone_without_face_id_gets_no_key),
];

const UNLOCK: &str = "/phone/unlock";

fn face_id_gives_a_key_that_lives_while_the_page_is_in_front() {
    let phones = Phones::new();
    let phone = FaceId::add(&phones, "pocket", 7);
    let (first, second) = (phone.unlock(&phones), phone.unlock(&phones));
    assert!(first.len() >= 40 && first != second, "{first}");
    for key in [&first, &second] {
        assert_eq!(phone.report(&phones, key), 204, "a second page of the phone does not end the first");
    }
    for key in ["", "wrong", &first[1..]] {
        assert_eq!(phone.report(&phones, key), 423, "{key}");
    }
    let stranger = FaceId { cookie: String::new(), ..phone };
    assert_eq!(stranger.report(&phones, &first), 401, "the key without the cookie");
    assert!(!read(&phones.list()).contains(&first), "only the service that runs knows it");
}

fn a_used_or_replaced_answer_unlocks_nothing() {
    let phones = Phones::new();
    let phone = FaceId::add(&phones, "pocket", 7);
    let refused = |what: &str, proof: &str| {
        let answer = phone.send(&phones, UNLOCK, "", proof);
        assert!(answer.status == 403 && !answer.text().contains("\"key\""), "{what}: {}", answer.text());
    };
    let good = Answer::good();
    let used = good.sign(&phone.key, &phone.nonce(&phones), UNLOCK, "");
    assert_eq!(phone.send(&phones, UNLOCK, "", &used).status, 200);
    refused("used", &used);
    let old = good.sign(&phone.key, &phone.nonce(&phones), UNLOCK, "");
    phone.nonce(&phones);
    refused("replaced", &old);
    refused("no signature", "");
    refused("no challenge", &good.sign(&phone.key, "guess", UNLOCK, ""));
    refused("no Face ID", &Answer { flags: 1, ..good.clone() }.sign(&phone.key, &phone.nonce(&phones), UNLOCK, ""));
    refused("another site", &Answer { origin: "https://shop.example.com".into(), ..good }.sign(&phone.key, &phone.nonce(&phones), UNLOCK, ""));
}

fn an_answer_counts_only_for_what_it_was_asked_for() {
    let phones = Phones::new();
    let phone = FaceId::add(&phones, "pocket", 7);
    let (mut review, path, _) = waiting_review(&phones);
    let decision = format!("{path}api/doc-decision");
    let good = Answer::good();
    for body in [APPROVE, ""] {
        let to_unlock = good.sign(&phone.key, &phone.nonce(&phones), UNLOCK, body);
        assert_eq!(phone.send(&phones, &decision, body, &to_unlock).status, 403);
        let to_decide = good.sign(&phone.key, &phone.nonce(&phones), &decision, body);
        assert_eq!(phone.send(&phones, UNLOCK, body, &to_decide).status, 403);
    }
    crate::phone_acts::still_waits(&mut review);
    crate::phone_acts::stop(review);
}

fn a_key_works_only_for_its_own_phone() {
    let phones = Phones::new();
    let (pocket, tablet) = (FaceId::add(&phones, "pocket", 7), FaceId::add(&phones, "tablet", 8));
    let key = pocket.unlock(&phones);
    assert_eq!((pocket.report(&phones, &key), tablet.report(&phones, &key)), (204, 423));
    let proof = Answer::good().sign(&pocket.key, &pocket.nonce(&phones), UNLOCK, "");
    assert_eq!(tablet.send(&phones, UNLOCK, "", &proof).status, 403);
}

fn a_disconnect_or_a_restart_ends_the_key() {
    let mut phones = Phones::new();
    let (lost, kept) = (FaceId::add(&phones, "lost", 7), FaceId::add(&phones, "kept", 8));
    let (of_lost, of_kept) = (lost.unlock(&phones), kept.unlock(&phones));
    assert_eq!(phones.command(&["remove", "lost"]).code, EXIT_OK);
    assert_eq!((lost.report(&phones, &of_lost), kept.report(&phones, &of_kept)), (401, 204), "at once, and only for that phone");
    phones.service.stop();
    phones.service.start();
    assert_eq!(kept.report(&phones, &of_kept), 423);
    assert_eq!(kept.report(&phones, &kept.unlock(&phones)), 204, "without a new code");
}

fn a_phone_without_face_id_gets_no_key() {
    let phones = Phones::new();
    let cookie = phones.add_without_face_id("tablet");
    let answer = phones.call(&cookie, "POST", UNLOCK, "");
    assert_eq!(answer.status, 403, "{}", answer.text());
}

fn without_nonce(page: &str) -> String {
    let nonce = page.split("nonce=\"").nth(1).and_then(|rest| rest.split('"').next()).expect("a nonce");
    page.replace(nonce, "")
}

fn each_page_of_a_phone_has_the_lock_and_no_data() {
    let phones = Phones::new();
    let phone = FaceId::add(&phones, "pocket", 7);
    let (review, path, _) = waiting_review(&phones);
    let page = |path: &str| {
        let answer = phones.get(&phone.cookie, path);
        assert_eq!(answer.status, 200, "{path}");
        (without_nonce(&answer.text()), answer.header("content-security-policy").expect("a policy").len())
    };
    let shown = page(&path);
    assert_eq!(shown, page("/nothing-waits-here/"), "a waiting review looks like any other address");
    assert!(shown.0.contains(">null</script>") && shown.0.contains("id=\"unlock\""));
    assert_eq!(page("/").0, page("/inbox/").0);
    assert!(page("/").0.contains("id=\"unlock\"") && page("/phone/again").0.contains("senpai phone add"));
    let boot = phones.get(&phone.cookie, &format!("{path}api/boot")).json();
    assert!(boot["mode"] == "document" && boot["url"] == path.as_str(), "{boot}");
    for path in ["/", path.as_str()] {
        let of_computer = phones.service.get(path, None).text();
        assert!(!of_computer.contains("id=\"lock\"") && !of_computer.contains("__SENPAI_LOCK"), "{path}");
    }
    crate::phone_acts::stop(review);
}

/// Each address in the match arms of the service, with a real name for each
/// variable, so that a new one is in this test without a change here.
fn addresses_in(source: &str, names: &dyn Fn(&str) -> Vec<String>) -> Vec<String> {
    let mut addresses = Vec::new();
    for arm in source.split('[').skip(1).filter_map(|rest| rest.split(']').next()) {
        let parts: Vec<&str> = arm.split(',').map(str::trim).collect();
        let is_address = arm.contains('"') && parts.iter().all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric() || " \"|_-@.".contains(c)));
        if !is_address {
            continue;
        }
        let mut found = vec![String::new()];
        for part in parts {
            let choices: Vec<String> = match part.contains('"') {
                true => part.split('"').skip(1).step_by(2).map(str::to_string).collect(),
                false => names(part.split(['@', ' ']).next().unwrap()),
            };
            found = found.iter().flat_map(|start| choices.iter().map(move |choice| format!("{start}/{choice}"))).collect();
        }
        addresses.extend(found);
    }
    addresses
}

fn is_open_to_all(method: &str, path: &str) -> bool {
    let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    let is_page = matches!(parts[..], [] | [_] | ["inbox", "work"] | ["phone", "again"]);
    let is_part_of_a_page = matches!(parts[..], ["phone", "manifest.json" | "icon.png"] | ["senpai-diagram", "mermaid.js"] | ["vendor" | "font", _] | [_, "vendor" | "font", _]);
    let is_question = matches!(parts[..], ["phone", "code" | "challenge" | "passkey" | "unlock"]);
    if method == "GET" { is_page || is_part_of_a_page } else { method == "POST" && is_question }
}

fn a_locked_phone_gets_no_data_from_any_address() {
    let mut phones = Phones::new();
    let desk = &phones.service.desk;
    let notes = desk.tmp.path().join("notes");
    write(&notes.join("shelf.md"), "# Blue shelf\n\nIt holds cups.\n\n![[cups.png]]\n");
    std::fs::write(notes.join("cups.png"), b"\x89PNG\r\n\x1a\nBlue shelf").unwrap();
    desk.configure(&format!("folders: [\"{}\"]\n", notes.display()));
    phones.service.stop();
    phones.service.start();
    let phone = FaceId::add(&phones, "pocket", 7);
    let desk = &phones.service.desk;
    write(&desk.tmp.path().join("cups.html"), "<p>Sell cups.</p>");
    desk.ok(&["task", "add", "Sell cups", "--status", "waiting", "--waits", "me", "--choice", "By card", "--choice", "By transfer"]);
    desk.ok(&["task", "attach", "1", "cups.html"]);
    let (review, path, key) = waiting_review(&phones);
    let review_token = path.trim_matches('/').to_string();
    let file = phones.get(&phone.cookie, "/api/works/build-with-ai/1").json()["files"][0]["url"].as_str().unwrap().to_string();
    let file_token = file.split('/').nth(1).unwrap().to_string();
    let items = phones.get(&phone.cookie, "/api/items").json();
    assert_eq!(items["items"].as_array().unwrap().len(), 1);
    let search = "/api/search?q=cups";
    assert!(phones.get(&phone.cookie, search).text().contains("Blue shelf"));
    let image = format!("/api/images{}/cups.png", notes.display());
    let links = format!("/api/links{}/shelf.md?note=cups.png", notes.display());
    assert!(phones.get(&phone.cookie, &image).text().contains("Blue shelf") && phones.get(&phone.cookie, &links).text().contains("\"isImage\":true"));
    assert!(phones.get(&phone.cookie, "/api/works/build-with-ai/1").text().contains("By card"));

    let names = |variable: &str| match variable {
        "work" => vec!["build-with-ai".to_string(), "no-such-work".into()],
        "task" => vec!["1".into(), "9".into()],
        "name" => vec!["cups.html".into(), "markdown-it.min.js".into()],
        "words" => vec!["cups".into()],
        "look" => vec!["inside".into(), "count".into()],
        "action" => vec!["add".into(), "stop".into(), "undo".into()],
        _ => vec!["cups".into()],
    };
    let sources = [include_str!("../../src/inbox.rs"), include_str!("../../src/html.rs"), include_str!("../../src/work_page.rs")];
    let mut found: Vec<String> = sources.iter().flat_map(|source| addresses_in(source, &names)).collect();
    for known in ["/api/works", "/api/works/build-with-ai/1/cups.html", "/api/documents", "/api/links/cups", "/api/images/cups", "/api/phones", "/api/running/stop", "/api/doc-decision", "/api/screenshots/cups", "/cups/api/outcome", "/cups/api/questions", "/api/questions", "/api/ask", "/api/take-back", "/api/search", "/api/folders/inside", "/api/folders/count", "/api/folders/add", "/api/folders/stop", "/api/folders/undo", "/api/task-answer", "/inbox/api/task-answer", "/api/work-state", "/inbox/api/work-state"] {
        assert!(found.iter().any(|path| path == known), "the walk misses {known}: {found:?}");
    }
    found.sort();
    found.dedup();
    let starts = ["".to_string(), "/inbox".into(), format!("/{review_token}"), format!("/{file_token}"), "/no-such-token".into()];
    let mut all: Vec<String> = starts.iter().flat_map(|start| found.iter().map(move |path| format!("{start}{path}"))).collect();
    all.extend([file.clone(), "/".into(), path.clone(), "/api/works?page=visible".into(), search.into(), format!("/inbox{search}"), image, links, format!("{path}api/closing?page=1"), format!("{path}api/outcome"), "/new-page/of/tomorrow".into()]);

    let titles = ["Blue shelf", "By card", "Sell cups", "Build with AI", "cups.html\"", "\"isImage\":true", "approve the plan", key.as_str()];
    let mut refused = 0;
    for method in ["GET", "POST", "HEAD", "PUT", "DELETE"] {
        for path in &all {
            let headers = [("Host", phones.host.as_str()), ("Tailscale-User-Login", "ada@example.com"), ("Cookie", &phone.cookie), (UNLOCKED, "wrong"), ("X-Senpai-Key", &key)];
            let answer = phones.call_as(&headers, method, path, "");
            let text = answer.text();
            if method == "GET" && path.starts_with(&format!("/{file_token}/")) {
                assert_eq!(answer.status, if path == &file { 200 } else { 404 }, "{path}: the other page of this phone is unlocked, and this opens only files");
                continue;
            }
            assert!(!titles.iter().any(|title| text.contains(title)), "{method} {path}: {text}");
            if is_open_to_all(method, path.split('?').next().unwrap()) {
                assert_ne!(answer.status, 423, "{method} {path}");
                continue;
            }
            refused += 1;
            let body = if method == "HEAD" { "" } else { "{\"error\": \"senpai is locked. Open it on this phone and unlock it.\"}" };
            assert_eq!((answer.status, text.as_str()), (423, body), "{method} {path}");
        }
    }
    assert!(refused > 500, "{refused}");
    crate::phone_acts::stop(review);
}

fn a_file_opens_only_while_its_phone_is_unlocked() {
    let phones = Phones::new();
    let phone = FaceId::add(&phones, "pocket", 7);
    let desk = &phones.service.desk;
    write(&desk.tmp.path().join("cups.html"), "<p>Sell cups.</p>");
    desk.ok(&["task", "add", "Sell cups"]);
    desk.ok(&["task", "attach", "1", "cups.html"]);
    let file = phones.get(&phone.cookie, "/api/works/build-with-ai/1").json()["files"][0]["url"].as_str().unwrap().to_string();
    assert!(phones.get("", &file).text().contains("Sell cups."), "a sandboxed file sends no cookie");

    let key = phones.service.sign_in();
    let of_computer = phones.service.get("/api/works/build-with-ai/1", Some(&key)).json()["files"][0]["url"].as_str().unwrap().to_string();
    let file_of = |phone: &str| {
        let list: Value = serde_json::from_str(&read(&phones.list())).unwrap();
        let id = list["phones"].as_array().unwrap().iter().find(|entry| entry["name"] == phone).unwrap()["key"].as_str().unwrap().to_string();
        let secret = of_computer.split('/').nth(1).unwrap();
        of_computer.replace(secret, &hex(&Sha256::digest(format!("{secret} {id}"))))
    };
    assert_eq!(file_of("pocket"), file, "the test knows how the address is made");
    phones.add_without_face_id("tablet");
    let [locked, unknown] = [file_of("tablet"), file_of("tablet").replace("/build", "0/build")].map(|file| phones.get("", &file));
    assert!(!locked.text().contains("Sell cups."), "this phone has no live key");
    assert_eq!((locked.status, without_nonce(&locked.text())), (unknown.status, without_nonce(&unknown.text())));
}

fn a_locked_phone_leaves_no_trace() {
    let phones = Phones::new();
    let phone = FaceId::add(&phones, "pocket", 7);
    let key = phones.service.sign_in();
    for path in ["/", "/api/works", "/any-review/api/doc"] {
        phones.call_as(&[("Host", &phones.host), ("Tailscale-User-Login", "ada@example.com"), ("Cookie", &phone.cookie), (UNLOCKED, "")], "GET", path, "");
    }
    let used = || phones.service.get("/api/phones", Some(&key)).json()["phones"][0]["used"].clone();
    assert_eq!(used(), json!(null), "a phone that is locked is not in use");
    assert_eq!(phones.get(&phone.cookie, "/api/works").status, 200);
    assert_eq!(used(), json!({"minutes": 0}));
}
