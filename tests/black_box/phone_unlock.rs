use crate::phone::{waiting_review, Phones};
use crate::phone_acts::{Answer, FaceId, APPROVE};
use crate::support::*;

pub const TESTS: &[(&str, fn())] = &[
    ("face_id_gives_a_key_that_lives_while_the_page_is_in_front", face_id_gives_a_key_that_lives_while_the_page_is_in_front),
    ("a_used_or_replaced_answer_unlocks_nothing", a_used_or_replaced_answer_unlocks_nothing),
    ("an_answer_counts_only_for_what_it_was_asked_for", an_answer_counts_only_for_what_it_was_asked_for),
    ("a_key_works_only_for_its_own_phone", a_key_works_only_for_its_own_phone),
    ("a_disconnect_or_a_restart_ends_the_key", a_disconnect_or_a_restart_ends_the_key),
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
    let cookie = phones.add("tablet");
    let answer = phones.call(&cookie, "POST", UNLOCK, "");
    assert_eq!(answer.status, 403, "{}", answer.text());
}
