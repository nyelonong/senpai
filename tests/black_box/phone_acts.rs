use std::process::Child;

use p256::ecdsa::signature::Signer;
use p256::ecdsa::Signature;
pub use p256::ecdsa::SigningKey;
use sha2::{Digest, Sha256};

use crate::phone::{NEEDS_FACE_ID, waiting_review, Phones, HOST};
use crate::support::*;

pub const TESTS: &[(&str, fn())] = &[
    ("face_id_approves_a_review", face_id_approves_a_review),
    ("an_action_without_a_good_signature_is_refused", an_action_without_a_good_signature_is_refused),
    ("a_signature_works_once_and_only_for_its_phone", a_signature_works_once_and_only_for_its_phone),
    ("a_removed_phone_cannot_act", a_removed_phone_cannot_act),
    ("a_phone_removed_while_it_sends_cannot_act", a_phone_removed_while_it_sends_cannot_act),
    ("a_phone_removed_while_it_waits_for_the_outcome_gets_none", a_phone_removed_while_it_waits_for_the_outcome_gets_none),
    ("a_phone_removed_while_it_adds_face_id_gets_none", a_phone_removed_while_it_adds_face_id_gets_none),
    ("an_approval_of_a_changed_document_does_not_count", an_approval_of_a_changed_document_does_not_count),
    ("face_id_is_added_only_with_a_code", face_id_is_added_only_with_a_code),
    ("face_id_works_only_from_its_own_port", face_id_works_only_from_its_own_port),
    ("a_cookie_without_the_code_cannot_add_face_id", a_cookie_without_the_code_cannot_add_face_id),
    ("a_damaged_face_id_lets_nobody_in", a_damaged_face_id_lets_nobody_in),
    ("a_phone_with_face_id_cannot_close_a_review", a_phone_with_face_id_cannot_close_a_review),
    ("a_review_that_a_phone_can_decide_stays_open", a_review_that_a_phone_can_decide_stays_open),
    ("a_phone_answers_the_question_that_it_shows", a_phone_answers_the_question_that_it_shows),
    ("a_phone_answers_a_task_with_face_id", a_phone_answers_a_task_with_face_id),
    ("a_phone_asks_for_programs_with_face_id", a_phone_asks_for_programs_with_face_id),
    ("a_phone_asks_about_a_review_with_face_id", a_phone_asks_about_a_review_with_face_id),
    ("a_phone_removed_while_it_waits_for_an_answer_gets_none", a_phone_removed_while_it_waits_for_an_answer_gets_none),
];

const SPKI_P256: &str = "3059301306072a8648ce3d020106082a8648ce3d030107034200";
const PRESENT: u8 = 0x01;
const VERIFIED: u8 = 0x04;
pub const UNLOCKED: &str = "Senpai-Unlocked";
pub const APPROVE: &str = r#"{"decision":"approve","annotations":[]}"#;

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn base64url(bytes: &[u8]) -> String {
    const LETTERS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let bits: Vec<u8> = bytes.iter().flat_map(|byte| (0..8).rev().map(move |bit| byte >> bit & 1)).collect();
    bits.chunks(6).map(|six| LETTERS[(0..6).fold(0, |n, i| n << 1 | usize::from(*six.get(i).unwrap_or(&0)))] as char).collect()
}

#[derive(Clone)]
pub struct Answer {
    pub host: String,
    pub origin: String,
    pub kind: &'static str,
    pub flags: u8,
    pub cross_origin: bool,
}

impl Answer {
    pub fn good() -> Self {
        Self { host: HOST.into(), origin: format!("https://{HOST}"), kind: "webauthn.get", flags: PRESENT | VERIFIED, cross_origin: false }
    }

    fn from(phones: &Phones) -> Self {
        Self { origin: format!("https://{}", phones.host), ..Self::good() }
    }

    fn client(&self, nonce: &str, path: &str, body: &str) -> Vec<u8> {
        let challenge = Sha256::digest(format!("{nonce}\n{path}\n{body}"));
        json!({"type": self.kind, "challenge": base64url(&challenge), "origin": self.origin, "crossOrigin": self.cross_origin}).to_string().into_bytes()
    }

    pub fn sign(&self, key: &SigningKey, nonce: &str, path: &str, body: &str) -> String {
        let mut data = Sha256::digest(&self.host).to_vec();
        data.extend([self.flags, 0, 0, 0, 0]);
        let client = self.client(nonce, path, body);
        let signature: Signature = key.sign(&[&data[..], &Sha256::digest(&client)].concat());
        [&data, &client, signature.to_der().as_bytes()].map(hex).join(".")
    }
}

pub struct FaceId {
    pub cookie: String,
    pub key: SigningKey,
}

pub fn new_key(seed: u8) -> SigningKey {
    SigningKey::from_slice(&[seed; 32]).unwrap()
}

fn new_passkey(key: &SigningKey, nonce: &str, code: &str) -> String {
    new_passkey_from(Answer::good(), key, nonce, "/phone/passkey", code)
}

pub fn new_passkey_from(answer: Answer, key: &SigningKey, nonce: &str, path: &str, code: &str) -> String {
    let point = key.verifying_key().to_encoded_point(false);
    let client = Answer { kind: "webauthn.create", ..answer }.client(nonce, path, "");
    json!({"id": "c0ffee", "key": format!("{SPKI_P256}{}", hex(point.as_bytes())), "client": hex(&client), "code": code}).to_string()
}

impl FaceId {
    pub fn add(phones: &Phones, name: &str, seed: u8) -> Self {
        let (cookie, code) = phones.add_with_code(name);
        let phone = Self { cookie, key: new_key(seed) };
        let answer = phones.call(&phone.cookie, "POST", "/phone/passkey", &new_passkey_from(Answer::from(phones), &phone.key, &phone.nonce(phones), "/phone/passkey", &code));
        assert_eq!(answer.status, 204, "{}", answer.text());
        phones.keep_unlocked(&phone);
        phone
    }

    pub fn nonce(&self, phones: &Phones) -> String {
        let answer = phones.call(&self.cookie, "POST", "/phone/challenge", "");
        assert_eq!(answer.status, 200, "{}", answer.text());
        answer.json()["nonce"].as_str().unwrap().to_string()
    }

    pub fn send(&self, phones: &Phones, path: &str, body: &str, proof: &str) -> Response {
        self.send_slowly(phones, path, body, proof, || ())
    }

    fn send_slowly(&self, phones: &Phones, path: &str, body: &str, proof: &str, before_body: impl FnOnce()) -> Response {
        let headers = [("Host", phones.host.as_str()), ("Tailscale-User-Login", "ada@example.com"), ("Cookie", &self.cookie), ("Senpai-Passkey", proof)];
        phones.call_slowly(&headers, "POST", path, body, before_body)
    }

    pub fn act(&self, phones: &Phones, path: &str, body: &str) -> Response {
        let proof = Answer::from(phones).sign(&self.key, &self.nonce(phones), path, body);
        self.send(phones, path, body, &proof)
    }

    pub fn unlock(&self, phones: &Phones) -> String {
        let answer = self.act(phones, "/phone/unlock", "");
        assert_eq!(answer.status, 200, "{}", answer.text());
        answer.json()["key"].as_str().expect("a key").to_string()
    }

    pub fn report(&self, phones: &Phones, key: &str) -> u16 {
        let headers = [("Host", phones.host.as_str()), ("Tailscale-User-Login", "ada@example.com"), ("Cookie", &self.cookie), (UNLOCKED, key)];
        phones.call_as(&headers, "POST", "/phone/in-front", "").status
    }
}

pub fn still_waits(review: &mut Child) {
    std::thread::sleep(std::time::Duration::from_millis(400));
    assert!(review.try_wait().unwrap().is_none(), "the review still waits");
}

pub fn stop(mut review: Child) {
    review.kill().unwrap();
    review.wait().unwrap();
}

fn face_id_approves_a_review() {
    let phones = Phones::new();
    let phone = FaceId::add(&phones, "pocket", 7);
    let (review, path, _) = waiting_review(&phones);
    for page in ["/", "/inbox/", &path] {
        assert!(phones.get(&phone.cookie, page).text().contains("<html lang=\"en\" data-phone>"), "{page}");
    }
    let answer = phone.act(&phones, &format!("{path}api/doc-decision"), APPROVE);
    assert_eq!(answer.status, 204, "{}", answer.text());
    let done = finish(review, 15);
    assert_eq!(done.code, EXIT_OK, "{done:?}");
    let listed = phones.command(&["list"]);
    assert_eq!(listed.json()["phones"][0]["acts"], json!(true));
    assert!(!listed.stdout.contains("c0ffee"), "{listed:?}");
}

fn an_action_without_a_good_signature_is_refused() {
    let phones = Phones::new();
    let phone = FaceId::add(&phones, "pocket", 7);
    let (mut review, path, _) = waiting_review(&phones);
    let path = format!("{path}api/doc-decision");
    let refused = |what: &str, proof: &str| {
        let answer = phone.send(&phones, &path, APPROVE, proof);
        assert_eq!(answer.status, 403, "{what}: {}", answer.text());
    };
    refused("no challenge", &Answer::good().sign(&phone.key, "guess", &path, APPROVE));
    refused("no challenge and an empty nonce", &Answer::good().sign(&phone.key, "", &path, APPROVE));
    assert_eq!(phones.call(&phone.cookie, "POST", &path, APPROVE).status, 403, "no signature");

    let good = Answer::good();
    for (what, bad) in [
        ("another origin", Answer { origin: "https://shop.example.com".into(), ..good.clone() }),
        ("an origin with a port", Answer { origin: format!("https://{HOST}:8443"), ..good.clone() }),
        ("an origin without TLS", Answer { origin: format!("http://{HOST}"), ..good.clone() }),
        ("another site", Answer { host: "shop.example.com".into(), ..good.clone() }),
        ("a page inside another site", Answer { cross_origin: true, ..good.clone() }),
        ("the answer to a new passkey", Answer { kind: "webauthn.create", ..good.clone() }),
        ("no Face ID", Answer { flags: PRESENT, ..good.clone() }),
        ("nobody there", Answer { flags: VERIFIED, ..good.clone() }),
    ] {
        refused(what, &bad.sign(&phone.key, &phone.nonce(&phones), &path, APPROVE));
    }
    refused("another key", &good.sign(&new_key(9), &phone.nonce(&phones), &path, APPROVE));
    refused("another action", &good.sign(&phone.key, &phone.nonce(&phones), "/inbox/api/answer", APPROVE));
    refused("another body", &good.sign(&phone.key, &phone.nonce(&phones), &path, r#"{"decision":"cancelled","annotations":[]}"#));
    for spoil in [
        |_: &str| String::new(),
        |_: &str| "..".to_string(),
        |_: &str| "zz.zz.zz".to_string(),
        |proof: &str| format!("{proof}.00"),
        |proof: &str| proof[..proof.len() - 2].to_string(),
        |proof: &str| proof[..proof.len() - 1].to_string(),
        |proof: &str| proof[2..].to_string(),
    ] {
        let proof = spoil(&good.sign(&phone.key, &phone.nonce(&phones), &path, APPROVE));
        refused(&proof, &proof);
    }
    still_waits(&mut review);
    assert_eq!(phone.act(&phones, &path, APPROVE).status, 204, "a refused try does not end the review");
    assert_eq!(finish(review, 15).code, EXIT_OK);
}

fn a_signature_works_once_and_only_for_its_phone() {
    let phones = Phones::new();
    let (phone, other) = (FaceId::add(&phones, "pocket", 7), FaceId::add(&phones, "tablet", 8));
    let (mut review, path, _) = waiting_review(&phones);
    let path = format!("{path}api/doc-decision");
    let bad = r#"{"decision":"maybe","annotations":[]}"#;
    let proof = Answer::good().sign(&phone.key, &phone.nonce(&phones), &path, bad);
    assert_eq!(phone.send(&phones, &path, bad, &proof).status, 400);
    assert_eq!(phone.send(&phones, &path, bad, &proof).status, 403, "the challenge is used");

    let old = Answer::good().sign(&phone.key, &phone.nonce(&phones), &path, APPROVE);
    let new = Answer::good().sign(&phone.key, &phone.nonce(&phones), &path, APPROVE);
    assert_eq!(other.send(&phones, &path, APPROVE, &new).status, 403, "another phone sends it");
    assert_eq!(phone.send(&phones, &path, APPROVE, &old).status, 403, "a new challenge replaces the old one");
    assert_eq!(phone.send(&phones, &path, APPROVE, &new).status, 403, "one try ends a challenge");
    still_waits(&mut review);
    stop(review);
}

fn a_removed_phone_cannot_act() {
    let phones = Phones::new();
    let phone = FaceId::add(&phones, "lost", 7);
    let (mut review, path, _) = waiting_review(&phones);
    let path = format!("{path}api/doc-decision");
    let proof = Answer::good().sign(&phone.key, &phone.nonce(&phones), &path, APPROVE);
    assert_eq!(phones.command(&["remove", "lost"]).code, EXIT_OK);
    assert_eq!(phone.send(&phones, &path, APPROVE, &proof).status, 401);
    assert_eq!(phones.call(&phone.cookie, "POST", "/phone/challenge", "").status, 401);
    still_waits(&mut review);
    stop(review);
}

/// tiny_http reads a body of at most 1024 bytes before it gives the request to senpai.
const LONG: usize = 4000;

fn remove_during_the_request(phones: &Phones, name: &str) {
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert_eq!(phones.command(&["remove", name]).code, EXIT_OK);
}

fn a_phone_removed_while_it_sends_cannot_act() {
    let phones = Phones::new();
    let phone = FaceId::add(&phones, "lost", 7);
    let (mut review, path, _) = waiting_review(&phones);
    let path = format!("{path}api/doc-decision");
    let note = json!({"text": "n".repeat(LONG), "target": {"scope": "review"}});
    let approve = json!({"decision": "approve", "annotations": [note]}).to_string();
    let proof = Answer::good().sign(&phone.key, &phone.nonce(&phones), &path, &approve);
    let answer = phone.send_slowly(&phones, &path, &approve, &proof, || remove_during_the_request(&phones, "lost"));
    assert_eq!(answer.status, 401, "{}", answer.text());
    still_waits(&mut review);
    stop(review);
}

fn a_phone_removed_while_it_waits_for_the_outcome_gets_none() {
    let phones = Phones::new();
    let phone = FaceId::add(&phones, "lost", 7);
    let (review, path, _) = waiting_review(&phones);
    let headers = [("Host", phones.host.as_str()), ("Tailscale-User-Login", "ada@example.com"), ("Cookie", &phone.cookie)];
    let answer = phones.call_slowly(&headers, "GET", &format!("{path}api/outcome"), "", || {
        remove_during_the_request(&phones, "lost");
        let computer = &phones.service;
        assert_eq!(computer.call("POST", &computer.host(), &format!("{path}api/doc-decision"), None, &[], APPROVE).status, 204);
    });
    assert_eq!(answer.status, 401, "{}", answer.text());
    assert_eq!(finish(review, 15).code, EXIT_OK);
}

fn a_phone_removed_while_it_adds_face_id_gets_none() {
    let phones = Phones::new();
    let (cookie, code) = phones.add_with_code("lost");
    let phone = FaceId { cookie, key: new_key(7) };
    let body = new_passkey(&phone.key, &phone.nonce(&phones), &code) + &" ".repeat(LONG);
    let answer = phone.send_slowly(&phones, "/phone/passkey", &body, "", || remove_during_the_request(&phones, "lost"));
    assert_eq!(answer.status, 401, "{}", answer.text());
    assert!(!read(&phones.list()).contains("passkey"));
}

fn an_approval_of_a_changed_document_does_not_count() {
    let phones = Phones::new();
    let phone = FaceId::add(&phones, "pocket", 7);
    let (review, path, _) = waiting_review(&phones);
    assert_eq!(phones.get(&phone.cookie, &format!("{path}api/doc")).status, 200);
    write(&phones.service.desk.tmp.path().join("plan.md"), "# Plan\n\nSell the shop.\n");
    assert_eq!(phone.act(&phones, &format!("{path}api/doc-decision"), APPROVE).status, 204);
    let answer = phones.get(&phone.cookie, &format!("{path}api/outcome"));
    assert_eq!(answer.json(), json!({"state": "refused", "reason": "The document changed while the review was open."}));
    assert_eq!(phones.get("", &format!("{path}api/outcome")).status, 401);
    let done = finish(review, 15);
    assert_ne!(done.code, EXIT_OK, "{done:?}");
}

fn face_id_is_added_only_with_a_code() {
    let mut phones = Phones::new();
    let phone = FaceId::add(&phones, "pocket", 7);
    let before = read(&phones.list());
    let nonce = phone.nonce(&phones);
    let again = phones.call(&phone.cookie, "POST", "/phone/passkey", &new_passkey(&new_key(9), &nonce, ""));
    assert!(again.status == 409 && again.text().contains("on already"), "a cookie alone cannot replace it: {}", again.text());
    assert_eq!(phones.call("", "POST", "/phone/passkey", &new_passkey(&new_key(9), &nonce, "")).status, 401);

    let (cookie, code) = phones.add_with_code("tablet");
    let late = FaceId { cookie, key: new_key(8) };
    let nonce = late.nonce(&phones);
    for bad in ["", "[]", "{}", r#"{"id":"","key":"","client":""}"#, r#"{"id":"c0ffee","key":"3059","client":"7b7d"}"#] {
        assert_eq!(phones.call(&late.cookie, "POST", "/phone/passkey", bad).status, 400, "{bad}");
    }
    let nonce_after = late.nonce(&phones);
    assert_eq!(phones.call(&late.cookie, "POST", "/phone/passkey", &new_passkey(&late.key, &nonce, &code)).status, 403, "an old challenge");
    assert_eq!(phones.call(&late.cookie, "POST", "/phone/passkey", &new_passkey(&late.key, &nonce_after, &code)).status, 403, "one try ends a challenge");
    phones.service.stop();
    phones.service.start();
    let refused = phones.call(&late.cookie, "POST", "/phone/challenge", "");
    assert!(refused.status == 403 && refused.text().contains(NEEDS_FACE_ID), "the time of the code is over: {}", refused.text());
    assert_eq!(phones.call(&late.cookie, "POST", "/phone/passkey", &new_passkey(&late.key, "", &code)).status, 403);
    assert!(read(&phones.list()).matches("passkey").count() == before.matches("passkey").count());
    assert!(phones.get(&late.cookie, "/").text().contains(NEEDS_FACE_ID));
    assert_eq!(phones.command(&["list"]).json()["phones"][1]["acts"], json!(false));
    phone.nonce(&phones);
}

fn face_id_works_only_from_its_own_port() {
    let phones = Phones::at_port(8443);
    let (cookie, code) = phones.add_with_code("pocket");
    let phone = FaceId { cookie, key: new_key(7) };
    let add = |answer| phones.call(&phone.cookie, "POST", "/phone/passkey", &new_passkey_from(answer, &phone.key, &phone.nonce(&phones), "/phone/passkey", &code)).status;
    let wrong = ["", ":443", ":8444", ":08443", ":8443/"].map(|port| Answer { origin: format!("https://{HOST}{port}"), ..Answer::good() });
    for answer in &wrong {
        assert_eq!(add(answer.clone()), 403, "{}", answer.origin);
    }
    assert_eq!(add(Answer::from(&phones)), 204);
    phones.keep_unlocked(&phone);

    let (mut review, path, _) = waiting_review(&phones);
    let path = format!("{path}api/doc-decision");
    for answer in wrong.into_iter().chain([Answer { host: phones.host.clone(), ..Answer::from(&phones) }]) {
        let proof = answer.sign(&phone.key, &phone.nonce(&phones), &path, APPROVE);
        assert_eq!(phone.send(&phones, &path, APPROVE, &proof).status, 403, "{} for {}", answer.origin, answer.host);
    }
    still_waits(&mut review);
    let approved = phone.act(&phones, &path, APPROVE);
    assert_eq!(approved.status, 204, "{}", approved.text());
    assert_eq!(finish(review, 15).code, EXIT_OK);
}

fn a_cookie_without_the_code_cannot_add_face_id() {
    let phones = Phones::new();
    for (name, wrong) in [("pocket", json!("222222")), ("tablet", json!(null)), ("watch", json!(5))] {
        let (cookie, code) = phones.add_with_code(name);
        let phone = FaceId { cookie, key: new_key(7) };
        let good = new_passkey(&phone.key, &phone.nonce(&phones), &code);
        let mut stolen: Value = serde_json::from_str(&good).unwrap();
        stolen["code"] = wrong;
        let refused = phones.call(&phone.cookie, "POST", "/phone/passkey", &stolen.to_string());
        assert!(refused.status == 403 && refused.text().contains(NEEDS_FACE_ID), "{name}: {}", refused.text());
        assert_eq!(phones.call(&phone.cookie, "POST", "/phone/challenge", "").status, 403, "{name}: nobody can try codes");
        assert_eq!(phones.get(&phone.cookie, "/api/works").status, 403, "{name}: it opens nothing");
    }
    assert!(!read(&phones.list()).contains("passkey"));
}

fn a_damaged_face_id_lets_nobody_in() {
    let phones = Phones::new();
    let phone = FaceId::add(&phones, "pocket", 7);
    let good: Value = serde_json::from_str(&read(&phones.list())).unwrap();
    for bad in [json!(null), json!(5), json!({}), json!({"id": "c0ffee", "key": "00"}), json!({"id": "zz", "key": good["phones"][0]["passkey"]["key"]})] {
        let mut list = good.clone();
        list["phones"][0]["passkey"] = bad.clone();
        write(&phones.list(), &list.to_string());
        assert_eq!(phones.get(&phone.cookie, "/api/works").status, 404, "{bad}");
    }
    write(&phones.list(), &good.to_string());
    assert_eq!(phones.get(&phone.cookie, "/api/works").status, 200);
}

fn a_phone_with_face_id_cannot_close_a_review() {
    let phones = Phones::new();
    let phone = FaceId::add(&phones, "pocket", 7);
    let (mut review, path, _) = waiting_review(&phones);
    for path in [format!("{path}api/closing"), format!("{path}api/doc"), "/api/works".into(), "/phone/other".into()] {
        assert_eq!(phone.act(&phones, &path, "").status, 403, "{path}");
    }
    still_waits(&mut review);
    stop(review);
}

fn a_review_that_a_phone_can_decide_stays_open() {
    let phones = Phones::new();
    let phone = FaceId::add(&phones, "pocket", 7);
    let desk = &phones.service.desk;
    let note = desk.tmp.path().join("plan.md");
    write(&note, "# Plan\n");
    let mut command = desk.command(&["review-doc", "--criterion", "approve the plan", "--doc"]);
    command.arg(&note).env(INBOX_ENV, "1").env(REVIEWER_ENV, "html").env(NO_BROWSER_ENV, "1").env(IDLE_ENV, "2");
    let mut review = spawn(&mut command);
    let path = wait_for(10.0, "the review", || {
        phones.get(&phone.cookie, "/inbox/api/items").json()["items"][0]["url"].as_str().map(str::to_string)
    });
    assert_eq!(phones.get(&phone.cookie, &format!("{path}api/boot")).status, 200);
    std::thread::sleep(std::time::Duration::from_secs(3));
    still_waits(&mut review);
    stop(review);
}

fn a_phone_answers_the_question_that_it_shows() {
    let phones = Phones::new();
    let phone = FaceId::add(&phones, "pocket", 7);
    let desk = &phones.service.desk;
    let asking = spawn(desk.command(&["ask", "--question", "Which cup?", "--option", "blue"]).env(INBOX_ENV, "1").env(NO_BROWSER_ENV, "1"));
    let item = wait_for(10.0, "the question", || {
        phones.get(&phone.cookie, "/inbox/api/items").json()["items"].as_array().unwrap().first().cloned()
    });
    let listed = desk.ok(&["inbox", "--json"]);
    assert!(listed["items"][0]["title"] == json!("Which cup?") && listed["items"][0].get("key").is_none(), "only a page needs the key: {listed}");
    let answer = |key: Value| phone.act(&phones, "/inbox/api/answer", &json!({"id": item["id"], "key": key, "option": "blue", "text": ""}).to_string());
    for key in [json!(null), json!("other"), json!(5)] {
        assert_eq!(answer(key.clone()).status, 400, "a new question can have the number of an old one: {key}");
    }
    let body = json!({"id": item["id"], "key": "other", "option": "blue", "text": ""}).to_string();
    assert_eq!(phone.act(&phones, "/api/answer", &body).status, 400, "the page at /inbox sends to this address");
    let accepted = answer(item["key"].clone());
    assert_eq!(accepted.status, 204, "{}", accepted.text());
    let done = finish(asking, 15);
    assert!(done.code == EXIT_OK && done.stdout.contains("blue"), "{done:?}");
}

fn a_phone_answers_a_task_with_face_id() {
    let phones = Phones::new();
    let phone = FaceId::add(&phones, "pocket", 7);
    let desk = &phones.service.desk;
    desk.ok(&["task", "add", "Refunds", "--status", "waiting", "--waits", "me", "--choice", "Card", "--choice", "Credit"]);
    let task = || phones.get(&phone.cookie, "/api/works/build-with-ai/1").json();
    let body = json!({"work": "build-with-ai", "task": 1, "question": task()["question"], "option": "Card", "text": ""}).to_string();
    assert_eq!(phones.call(&phone.cookie, "POST", "/api/task-answer", &body).status, 403, "no signature");
    let signed = Answer::from(&phones).sign(&phone.key, &phone.nonce(&phones), "/api/task-answer", &body);
    let locked = [("Host", phones.host.as_str()), ("Tailscale-User-Login", "ada@example.com"), ("Cookie", &phone.cookie), ("Senpai-Passkey", &signed), (UNLOCKED, "")];
    assert_eq!(phones.call_as(&locked, "POST", "/api/task-answer", &body).status, 423, "Face ID for an answer does not unlock");
    let other = body.replace("Card", "Credit");
    let proof = Answer::good().sign(&phone.key, &phone.nonce(&phones), "/api/task-answer", &other);
    assert_eq!(phone.send(&phones, "/api/task-answer", &body, &proof).status, 403, "Face ID confirmed another answer");
    assert_eq!(task()["answer"], Value::Null);
    let accepted = phone.act(&phones, "/api/task-answer", &body);
    assert_eq!(accepted.status, 204, "{}", accepted.text());
    assert_eq!((&task()["group"], &task()["answer"]["option"]), (&json!("answered"), &json!("Card")));
    assert!(read_entries(&desk.root().join(".git").join(LEDGER_NAME)).is_empty(), "an answer approves nothing");
}

fn a_phone_asks_for_programs_with_face_id() {
    let phones = Phones::new();
    let phone = FaceId::add(&phones, "pocket", 7);
    for (action, body) in [("stop", r#"{"id":"none","force":false}"#), ("keep", r#"{"id":"none","keep":true}"#)] {
        let path = format!("/api/running/{action}");
        assert_eq!(phones.call(&phone.cookie, "POST", &path, body).status, 403, "{action}");
        let known = phone.act(&phones, &path, body);
        assert!(known.status != 403 && known.status != 204, "the request came through: {} {}", known.status, known.text());
        assert_eq!(phone.act(&phones, &path, "{}").status, 400, "{action}");
    }
}

/// A review whose agent takes questions, and the agent that waits for one.
fn review_that_takes_questions(phones: &Phones, phone: &FaceId) -> (Child, Child, String) {
    let desk = &phones.service.desk;
    let plan = desk.tmp.path().join("plans/plan.md");
    write(&plan, "# Plan\n\nSell cups.\n");
    let folder = desk.tmp.path().join("recovery");
    let started = |args: &[&str]| spawn(desk.command(args).env(INBOX_ENV, "1").env(NO_BROWSER_ENV, "1").env(REVIEWER_ENV, "html"));
    let folder = folder.to_str().unwrap();
    let review = started(&["review-doc", "--criterion", "clear", "--doc", plan.to_str().unwrap(), "--recovery-dir", folder]);
    let agent = started(&["answer", "--recovery-dir", folder]);
    let key = phones.service.sign_in();
    let path = wait_for(10.0, "the review", || {
        phones.service.get("/inbox/api/items", Some(&key)).json()["items"][0]["url"].as_str().map(str::to_string)
    });
    wait_for(10.0, "the agent", || (questions(phones, phone, &path)["listens"] == json!(true)).then_some(()));
    (review, agent, path)
}

fn questions(phones: &Phones, phone: &FaceId, path: &str) -> Value {
    phones.get(&phone.cookie, &format!("{path}api/questions")).json()
}

fn a_phone_asks_about_a_review_with_face_id() {
    let phones = Phones::new();
    let phone = FaceId::add(&phones, "pocket", 7);
    let without_face_id = phones.add_without_face_id("tablet");
    let (review, agent, path) = review_that_takes_questions(&phones, &phone);
    let state = || questions(&phones, &phone, &path);

    let ask = json!({"id": "a", "text": "Which cups?", "about": {"scope": "review"}}).to_string();
    let address = format!("{path}api/ask");
    for cookie in [&phone.cookie, &without_face_id] {
        assert_eq!(phones.call(cookie, "POST", &address, &ask).status, 403);
    }
    let proof = Answer::from(&phones).sign(&phone.key, &phone.nonce(&phones), &address, "{}");
    assert_eq!(phone.send(&phones, &address, &ask, &proof).status, 403, "Face ID was for another text");
    assert_eq!(state()["questions"], json!([]));
    let sent = phone.act(&phones, &address, &ask);
    assert_eq!(sent.status, 200, "{}", sent.text());
    let heard = finish(agent, 15);
    assert_eq!(heard.json()["question"]["text"], json!("Which cups?"), "{heard:?}");
    assert_eq!(phones.call(&phone.cookie, "POST", &format!("{path}api/take-back"), r#"{"number":1}"#).status, 403);
    assert_eq!(phone.act(&phones, &format!("{path}api/take-back"), r#"{"number":1}"#).status, 200);
    assert_eq!(state()["questions"], json!([]));
    stop(review);
    wait_for(10.0, "the end", || (state()["ended"] == json!("stopped")).then_some(()));
    let headers = [("Host", phones.host.as_str()), ("Tailscale-User-Login", "ada@example.com"), ("Cookie", &phone.cookie), (UNLOCKED, "wrong")];
    let locked = phones.call_as(&headers, "GET", &format!("{path}api/questions"), "");
    assert!(locked.status == 423 && !locked.text().contains("stopped"), "{}", locked.text());
}

fn a_phone_removed_while_it_waits_for_an_answer_gets_none() {
    let phones = Phones::new();
    let phone = FaceId::add(&phones, "lost", 7);
    let (review, agent, path) = review_that_takes_questions(&phones, &phone);
    let seen = questions(&phones, &phone, &path)["revision"].to_string();
    let headers = [("Host", phones.host.as_str()), ("Tailscale-User-Login", "ada@example.com"), ("Cookie", &phone.cookie)];
    let answer = phones.call_slowly(&headers, "GET", &format!("{path}api/questions?seen={seen}"), "", || {
        remove_during_the_request(&phones, "lost");
        let computer = &phones.service;
        let ask = json!({"id": "a", "text": "Which cups?", "about": {"scope": "review"}}).to_string();
        assert_eq!(computer.call("POST", &computer.host(), &format!("{path}api/ask"), None, &[], &ask).status, 200);
    });
    assert!(answer.status == 401 && !answer.text().contains("cups"), "{}", answer.text());
    finish(agent, 15);
    stop(review);
}
