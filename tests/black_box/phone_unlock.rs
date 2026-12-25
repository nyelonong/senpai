use crate::phone::{waiting_review, Phones};
use crate::phone_acts::{Answer, FaceId, APPROVE};
use crate::support::*;

pub const TESTS: &[(&str, fn())] = &[
    ("face_id_gives_a_key_that_lives_while_the_page_is_in_front", face_id_gives_a_key_that_lives_while_the_page_is_in_front),
    ("a_used_or_replaced_answer_unlocks_nothing", a_used_or_replaced_answer_unlocks_nothing),
    ("an_answer_counts_only_for_what_it_was_asked_for", an_answer_counts_only_for_what_it_was_asked_for),
    ("a_key_works_only_for_its_own_phone", a_key_works_only_for_its_own_phone),
    ("a_disconnect_or_a_restart_ends_the_key", a_disconnect_or_a_restart_ends_the_key),
    ("each_page_of_a_phone_has_the_lock_and_no_data", each_page_of_a_phone_has_the_lock_and_no_data),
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

/// What differs in two answers for the same page.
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
