use crate::address::ActivatedService;
use crate::phone::{page_of_program, Phones, Tailscale, HOST};
use crate::support::*;
use crate::work::Desk;

pub const TESTS: &[(&str, fn())] = &[
    ("add_a_phone_says_what_is_missing", add_a_phone_says_what_is_missing),
    ("a_port_with_another_page_stays_as_it_is", a_port_with_another_page_stays_as_it_is),
    ("a_tailscale_that_hangs_does_not_hang_the_page", a_tailscale_that_hangs_does_not_hang_the_page),
    ("the_setup_waits_for_the_reviews", the_setup_waits_for_the_reviews),
    ("turn_on_gives_an_address_and_opens_no_card", turn_on_gives_an_address_and_opens_no_card),
    ("a_setup_that_fails_leaves_nothing_and_says_why", a_setup_that_fails_leaves_nothing_and_says_why),
    ("a_setup_that_hangs_is_taken_back", a_setup_that_hangs_is_taken_back),
    ("a_hung_command_ends_with_all_that_it_started", a_hung_command_ends_with_all_that_it_started),
    ("an_interrupted_setup_leaves_no_command", an_interrupted_setup_leaves_no_command),
    ("a_service_of_the_build_before_answers", a_service_of_the_build_before_answers),
    ("a_setup_that_was_killed_can_choose_another_port", a_setup_that_was_killed_can_choose_another_port),
    ("a_report_of_a_setup_lets_nobody_in", a_report_of_a_setup_lets_nobody_in),
    #[cfg(target_os = "macos")]
    ("the_setup_survives_the_restart_that_it_makes", the_setup_survives_the_restart_that_it_makes),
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

fn report(phones: &Phones, key: &str) -> Value {
    wait_for(20.0, "the report of the setup", || {
        let report = phones.service.get("/api/phones", Some(key)).json()["setup"].clone();
        (!report.is_null()).then_some(report)
    })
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
        for action in ["open", "turn-on"] {
            assert_eq!(click(&phones.service, &key, action, &bad).status, 400, "{action} {bad}");
        }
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
    assert_eq!(click(&phones.service, &key, "turn-on", &json!({})).status, 204);
    assert_eq!(report(&phones, &key)["done"], json!(true));
    assert_eq!(click(&phones.service, &key, "open", &json!({})).status, 204, "it is repaired");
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
    assert_eq!(click(&phones.service, &key, "turn-on", &json!({})).status, 204);
    let refused = report(&phones, &key);
    assert!(refused["error"].as_str().unwrap().contains("another page on port 443"), "{refused}");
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
    let refused = click(&service, &key, "turn-on", &json!({}));
    assert!(refused.status == 409 && refused.text().contains("Decide that first"), "{}", refused.text());
    assert!(tailscale.served().trim() == "{}" && !service.desk.home().join("phones").exists());
    question.kill().unwrap();
    question.wait().unwrap();
    wait_for(5.0, "the end of the question", || service.get("/api/items", Some(&key)).json()["items"][0].is_null().then_some(()));
    assert_eq!(click(&service, &key, "open", &json!({})).json()["setup"]["state"], json!("off"));
}

fn turn_on_gives_an_address_and_opens_no_card() {
    let phones = Phones::new();
    let key = phones.service.sign_in();
    assert_eq!(click(&phones.service, &key, "turn-on", &json!({"port": 8443})).status, 204);
    assert_eq!(report(&phones, &key), json!({"done": true, "error": null}));
    let list = phones.service.get("/api/phones", Some(&key)).json();
    assert_eq!((&list["address"], &list["card"], &list["phones"]), (&json!(format!("https://{HOST}:8443/")), &json!(null), &json!([])));
    let started = phones.call_as(&[("Host", &format!("{HOST}:8443")), ("Tailscale-User-Login", "ada@example.com")], "POST", "/phone/ask/start", "");
    assert_eq!(started.status, 403, "the setup alone lets no phone ask");
    assert_eq!(click(&phones.service, &key, "open", &json!({})).status, 204);
    assert_eq!(click(&phones.service, &key, "turn-on", &json!({})).status, 204);
    assert_eq!(report(&phones, &key)["done"], json!(true), "a second click changes nothing");
    assert_eq!(phones.service.get("/api/phones", Some(&key)).json()["address"], list["address"]);
}

fn a_setup_that_fails_leaves_nothing_and_says_why() {
    let phones = Phones::new();
    let key = phones.service.sign_in();
    phones.tailscale.fails(Some("serve*--bg*"));
    assert_eq!(click(&phones.service, &key, "turn-on", &json!({})).status, 204);
    let failed = report(&phones, &key);
    assert!(failed["done"] == json!(false) && failed["error"].as_str().unwrap().contains("tailscaled does not answer"), "{failed}");
    assert!(!phones.list().exists() && phones.tailscale.served().trim() == "{}");
    phones.tailscale.fails(None);
    assert_eq!(click(&phones.service, &key, "turn-on", &json!({})).status, 204);
    assert_eq!(report(&phones, &key)["done"], json!(true), "the old report is gone");
}

fn a_setup_that_hangs_is_taken_back() {
    let phones = Phones::new();
    let key = phones.service.sign_in();
    write(&phones.tailscale.0.join("asks"), "");
    assert_eq!(click(&phones.service, &key, "turn-on", &json!({})).status, 204);
    let failed = report(&phones, &key);
    assert!(failed["done"] == json!(false) && failed["error"].as_str().unwrap().contains("did not answer"), "{failed}");
    assert!(!phones.list().exists() && phones.tailscale.served().trim() == "{}");
    std::fs::remove_file(phones.tailscale.0.join("asks")).unwrap();
    phones.new_code("pocket");
}

fn a_hung_command_ends_with_all_that_it_started() {
    let phones = Phones::new();
    let key = phones.service.sign_in();
    phones.tailscale.is_started_by_a_script();
    phones.tailscale.asks_the_person();
    assert_eq!(click(&phones.service, &key, "turn-on", &json!({})).status, 204);
    assert!(phones.tailscale.is_asking());
    assert!(report(&phones, &key)["error"].as_str().unwrap().contains("did not answer"));
    assert!(!phones.tailscale.is_asking(), "it could still share the page");
}

fn an_interrupted_setup_leaves_no_command() {
    use std::os::unix::process::CommandExt;
    let phones = Phones::new();
    phones.tailscale.is_started_by_a_script();
    phones.tailscale.asks_the_person();
    let mut add = spawn(phones.tailscale.command(&phones.service.desk, &["phone", "add"]).process_group(0));
    assert!(phones.tailscale.is_asking());
    // SAFETY: nobody waited for the child yet, so the group is still its own.
    unsafe { libc::killpg(add.id() as libc::pid_t, libc::SIGINT) };
    add.wait().unwrap();
    wait_for(5.0, "the end of the command", || (!phones.tailscale.is_asking()).then_some(()));
}

fn a_service_of_the_build_before_answers() {
    let mut phones = Phones::new();
    phones.service.stop();
    let program = phones.service.desk.tmp.path().join("senpai-program");
    let install = |time| {
        let new = program.with_extension("new");
        std::fs::copy(binary(), &new).unwrap();
        std::fs::File::options().write(true).open(&new).unwrap().set_modified(time).unwrap();
        std::fs::rename(new, &program).unwrap();
    };
    install(std::fs::metadata(binary()).unwrap().modified().unwrap());
    phones.service.program = program.clone();
    phones.service.start();
    assert_eq!(phones.service.get("/", None).status, 200);
    let key = phones.service.sign_in();
    phones.new_code("pocket");
    install(std::time::SystemTime::now());
    let opened = click(&phones.service, &key, "open", &json!({}));
    assert_eq!(opened.status, 204, "{}", opened.text());
    assert_eq!(phones.service.get("/api/phones", Some(&key)).json()["card"]["asks"], json!([]));
}

fn a_setup_that_was_killed_can_choose_another_port() {
    for has_door in [false, true] {
        let desk = Desk::new();
        let tailscale = Tailscale::new(&desk);
        let door = has_door.then(|| std::net::TcpListener::bind("127.0.0.1:0").unwrap());
        let service = ActivatedService::at(desk, door);
        let key = service.sign_in();
        write(&service.desk.home().join("address"), &format!("{}\n", service.port()));
        write(&service.desk.home().join("phones"), &json!({"host": HOST, "phones": []}).to_string());
        let other = page_of_program(443, 3000);
        tailscale.serves(other.clone());
        let ask = |body: Value| click(&service, &key, "open", &body).json()["setup"].clone();
        let used = ask(json!({}));
        assert_eq!((&used["trouble"], &used["free"]), (&json!("port"), &json!(8443)), "{has_door} {used}");
        assert_eq!(ask(json!({"port": 8443})), json!({"state": "off", "address": format!("https://{HOST}:8443/")}), "{has_door}");
        if has_door {
            let added = tailscale.phone(&service.desk, &["add", "till", "--port", "8443"]);
            assert_eq!(added.json()["address"], json!(format!("https://{HOST}:8443/")), "{added:?}");
            let served: Value = serde_json::from_str(&tailscale.served()).unwrap();
            assert_eq!(served["TCP"]["443"], other["TCP"]["443"]);
            assert_eq!(click(&service, &key, "open", &json!({})).status, 204);
        }
    }
}

fn a_report_of_a_setup_lets_nobody_in() {
    let phones = Phones::new();
    phones.new_code("pocket");
    let key = phones.service.sign_in();
    socket_call(&phones.service.desk.home(), json!({"op": "phone-setup", "done": true, "card": {"asks": []}}));
    let list = phones.service.get("/api/phones", Some(&key)).json();
    assert_eq!((&list["setup"], &list["card"]), (&json!({"done": true, "error": null}), &json!(null)));
    assert_eq!(phones.call("", "POST", "/phone/ask/start", "").status, 403);
}

#[cfg(target_os = "macos")]
fn the_setup_survives_the_restart_that_it_makes() {
    use crate::address::{agent_file, free_port, launchd, Installed};
    if !launchd() {
        return;
    }
    let installed = Installed(Desk::new());
    let desk = &installed.0;
    let tailscale = Tailscale::new(desk);
    let port = free_port();
    let fake = tailscale.0.join("tailscale");
    let done = run(desk.command(&["address", "--port", &port]).env("HOME", desk.tmp.path()).env(TAILSCALE_ENV, &fake));
    assert_eq!(done.code, EXIT_OK, "{done:?}");
    let agent = agent_file(desk).unwrap();
    assert!(!read(&agent).contains("senpai-phone"));
    let call = |method: &str, path: &str, key: &str, body: &str| {
        let host = format!("senpai.localhost:{port}");
        http_raw(&format!("127.0.0.1:{port}"), format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nX-Senpai-Key: {key}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes())
    };
    let link = split_url(desk.ok(&["open"])["url"].as_str().unwrap()).1;
    let key = call("POST", &link, "", "").json()["key"].as_str().unwrap().to_string();
    let started = call("POST", "/api/phones/open", &key, "{}").json();
    assert_eq!(started["setup"]["state"], json!("off"), "{started}");
    let service = || desk.ok(&["inbox", "--json"])["inbox"].clone();
    let before = service();
    assert_eq!(call("POST", "/api/phones/turn-on", &key, "{}").status, 204);
    let report = wait_for(30.0, "the report after the restart", || {
        let socket = std::net::TcpStream::connect(format!("127.0.0.1:{port}")).ok()?;
        drop(socket);
        let list = std::panic::catch_unwind(|| call("GET", "/api/phones", &key, "").json()).ok()?;
        list.get("setup").filter(|setup| !setup.is_null()).cloned()
    });
    assert_eq!(report, json!({"done": true, "error": null}));
    assert_ne!(service(), before, "the service is another one");
    assert!(read(&agent).contains("senpai-phone"), "launchd holds the door for phones");
    let door = port.parse::<u16>().unwrap() + 1;
    assert!(tailscale.served().contains(&format!("http://127.0.0.1:{door}\"")), "{}", tailscale.served());
    assert_eq!(call("POST", "/api/phones/open", &key, "{}").status, 204, "the browser is still signed in");
    let page = http_raw(&format!("127.0.0.1:{door}"), format!("GET / HTTP/1.1\r\nHost: {HOST}\r\nTailscale-User-Login: ada\r\nConnection: close\r\n\r\n").as_bytes());
    assert!(page.text().contains("Add this phone"), "{}", page.text());
    assert_eq!(tailscale.phone(desk, &["remove", "--all"]).code, EXIT_OK);
}
