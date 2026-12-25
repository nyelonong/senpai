use crate::address::ActivatedService;
use crate::phone::{page_of_program, Phones, Tailscale, HOST};
use crate::support::*;
use crate::work::Desk;

pub const TESTS: &[(&str, fn())] = &[
    ("add_a_phone_says_what_is_missing", add_a_phone_says_what_is_missing),
    ("a_port_with_another_page_stays_as_it_is", a_port_with_another_page_stays_as_it_is),
    ("a_tailscale_that_hangs_does_not_hang_the_page", a_tailscale_that_hangs_does_not_hang_the_page),
    ("the_setup_waits_for_the_reviews", the_setup_waits_for_the_reviews),
];

fn click(service: &ActivatedService, key: &str, action: &str, body: &Value) -> Response {
    service.call("POST", &service.host(), &format!("/api/phones/{action}"), Some(key), &[], &body.to_string())
}

fn setup(phones: &Phones, key: &str, body: Value) -> Value {
    let answer = click(&phones.service, key, "open", &body);
    assert_eq!(answer.status, 200, "{}", answer.text());
    assert_eq!(phones.service.get("/api/phones", Some(key)).json()["card"], json!(null), "no phone can ask yet");
    answer.json()["setup"].clone()
}

fn status(state: &str, certified: &[&str]) -> Value {
    json!({"BackendState": state, "Self": {"DNSName": format!("{HOST}.")}, "CertDomains": certified})
}

fn add_a_phone_says_what_is_missing() {
    let phones = Phones::new();
    let key = phones.service.sign_in();
    let good = status("Running", &[HOST]);
    assert_eq!(setup(&phones, &key, json!({})), json!({"state": "off", "address": format!("https://{HOST}/")}));
    phones.tailscale.status(status("Stopped", &[HOST]));
    assert_eq!(setup(&phones, &key, json!({}))["trouble"], json!("off"));
    phones.tailscale.status(status("Running", &[]));
    assert_eq!(setup(&phones, &key, json!({}))["trouble"], json!("certificates"));
    phones.tailscale.status(good.clone());
    phones.tailscale.fails(Some("status*"));
    let broken = setup(&phones, &key, json!({}));
    assert!(broken["trouble"] == json!("other") && broken["text"].as_str().unwrap().contains("tailscaled does not answer"), "{broken}");
    phones.tailscale.fails(None);
    for bad in [json!([]), json!({"port": 0}), json!({"port": "443"}), json!({"port": 70000}), json!({"port": -1})] {
        assert_eq!(click(&phones.service, &key, "open", &bad).status, 400, "{bad}");
    }
    let program = phones.tailscale.0.join("tailscale");
    let away = phones.tailscale.0.join("away");
    std::fs::rename(&program, &away).unwrap();
    assert_eq!(setup(&phones, &key, json!({}))["trouble"], json!("missing"));
    std::fs::rename(&away, &program).unwrap();

    phones.new_code("pocket");
    assert_eq!(click(&phones.service, &key, "open", &json!({})).status, 204);
    assert_eq!(click(&phones.service, &key, "cancel", &json!({})).status, 204);
    phones.tailscale.status(status("Stopped", &[HOST]));
    assert_eq!(setup(&phones, &key, json!({}))["trouble"], json!("off"), "also when phones have an address");
    phones.tailscale.status(good);
    phones.tailscale.serves(json!({}));
    assert_eq!(setup(&phones, &key, json!({}))["state"], json!("off"), "Tailscale does not share the page any more");
}

fn a_port_with_another_page_stays_as_it_is() {
    let phones = Phones::new();
    let key = phones.service.sign_in();
    let mut other = page_of_program(443, 3000);
    other["TCP"]["8443"] = json!({"HTTPS": true});
    phones.tailscale.serves(other.clone());
    let used = setup(&phones, &key, json!({}));
    assert_eq!((&used["trouble"], &used["port"], &used["free"]), (&json!("port"), &json!(443), &json!(8444)));
    assert_eq!(setup(&phones, &key, json!({"port": 8443}))["free"], json!(8444));
    assert_eq!(setup(&phones, &key, json!({"port": 8444})), json!({"state": "off", "address": format!("https://{HOST}:8444/")}));
    assert_eq!(serde_json::from_str::<Value>(&phones.tailscale.served()).unwrap(), other);
    assert!(!phones.list().exists());
}

fn a_tailscale_that_hangs_does_not_hang_the_page() {
    let phones = Phones::new();
    let key = phones.service.sign_in();
    write(&phones.tailscale.0.join("hangs"), "");
    let start = std::time::Instant::now();
    let answer = setup(&phones, &key, json!({}));
    assert_eq!((&answer["trouble"], &answer["text"]), (&json!("other"), &json!("Tailscale did not answer")));
    assert!(start.elapsed().as_secs() < 15);
    let hanging: libc::pid_t = read(&phones.tailscale.0.join("hanging")).trim().parse().unwrap();
    // SAFETY: signal 0 only asks if the process exists.
    wait_for(5.0, "the end of what hangs", || (unsafe { libc::kill(hanging, 0) } != 0).then_some(()));
}

fn the_setup_waits_for_the_reviews() {
    let desk = Desk::new();
    let tailscale = Tailscale::new(&desk);
    let service = ActivatedService::at(desk, None);
    let key = service.sign_in();
    write(&service.desk.home().join("address"), &format!("{}\n", service.port()));
    let mut question = spawn(service.desk.command(&["ask", "--question", "Which cup?", "--option", "Blue"]).env(INBOX_ENV, "1"));
    wait_for(10.0, "the question", || service.get("/api/items", Some(&key)).json()["items"][0].is_object().then_some(()));
    let busy = click(&service, &key, "open", &json!({}));
    assert_eq!(busy.json()["setup"], json!({"trouble": "busy", "count": 1}), "{}", busy.text());
    assert!(tailscale.served().trim() == "{}" && !service.desk.home().join("phones").exists());
    question.kill().unwrap();
    question.wait().unwrap();
    wait_for(5.0, "the end of the question", || service.get("/api/items", Some(&key)).json()["items"][0].is_null().then_some(()));
    assert_eq!(click(&service, &key, "open", &json!({})).json()["setup"]["state"], json!("off"));
}
