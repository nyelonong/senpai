use crate::phone::{Phones, HOST, LEFT_OUT};
use crate::support::*;

pub const TESTS: &[(&str, fn())] = &[
    ("a_phone_is_in_only_after_allow", a_phone_is_in_only_after_allow),
    ("a_phone_can_ask_only_while_the_card_is_open", a_phone_can_ask_only_while_the_card_is_open),
    ("a_phone_that_asks_learns_nothing", a_phone_that_asks_learns_nothing),
    ("only_the_computer_opens_allows_and_refuses", only_the_computer_opens_allows_and_refuses),
    ("allow_counts_for_one_phone", allow_counts_for_one_phone),
    ("a_replaced_request_never_comes_in", a_replaced_request_never_comes_in),
    ("only_the_page_that_adds_a_phone_can_ask", only_the_page_that_adds_a_phone_can_ask),
    ("the_number_of_requests_has_a_limit", the_number_of_requests_has_a_limit),
    ("two_addresses_of_a_device_are_one_phone", two_addresses_of_a_device_are_one_phone),
    ("a_refused_or_stopped_phone_is_out", a_refused_or_stopped_phone_is_out),
    ("a_restart_refuses_the_phones_that_ask", a_restart_refuses_the_phones_that_ask),
    ("a_damaged_list_lets_no_new_phone_in", a_damaged_list_lets_no_new_phone_in),
    ("a_removal_of_the_phones_ends_the_card", a_removal_of_the_phones_ends_the_card),
    ("a_new_phone_needs_a_name_of_its_own", a_new_phone_needs_a_name_of_its_own),
];

const ASK: &str = "/phone/ask";
const POCKET: &str = "100.64.0.7";
const TABLET: &str = "100.64.0.8";

struct Shop {
    phones: Phones,
    key: String,
}

struct Asker {
    cookie: String,
    id: String,
    number: i64,
}

impl Shop {
    fn new() -> Self {
        let phones = Phones::new();
        phones.new_code("first");
        let key = phones.service.sign_in();
        Self { phones, key }
    }

    fn click(&self, action: &str, body: &Value) -> Response {
        self.phones.service.call("POST", &self.phones.service.host(), &format!("/api/phones/{action}"), Some(&self.key), &[], &body.to_string())
    }

    fn open(&self) {
        let answer = self.click("open", &json!({}));
        assert_eq!(answer.status, 204, "{}", answer.text());
    }

    fn card(&self) -> Value {
        self.phones.service.get("/api/phones", Some(&self.key)).json()["card"].clone()
    }

    fn from(&self, ip: &str, cookie: &str, path: &str, body: &str) -> Response {
        let headers = [("Host", HOST), ("Tailscale-User-Login", "ada@example.com"), ("X-Forwarded-For", ip), ("Cookie", cookie)];
        self.phones.call_as(&headers, "POST", path, body)
    }

    fn state(&self, cookie: &str) -> Value {
        self.from(POCKET, cookie, "/phone/ask/wait", "").json()
    }

    fn ask(&self, ip: &str) -> Asker {
        let answer = self.from(ip, "", ASK, "");
        assert_eq!(answer.status, 204, "{}", answer.text());
        let cookie = answer.header("Set-Cookie").expect("a cookie").split(';').next().unwrap().to_string();
        let state = self.state(&cookie);
        assert_eq!(state["state"], "waiting", "{state}");
        let card = self.card();
        let shown = card["asks"].as_array().unwrap().iter().find(|ask| ask["number"] == state["number"]).unwrap_or_else(|| panic!("{card}"));
        Asker { id: shown["id"].as_str().unwrap().to_string(), number: state["number"].as_i64().unwrap(), cookie }
    }

    fn allow(&self, asker: &Asker, name: &str) -> Response {
        self.click("allow", &json!({"id": asker.id, "name": name}))
    }

    fn names(&self) -> Vec<String> {
        let list = self.phones.command(&["list"]).json();
        list["phones"].as_array().unwrap().iter().map(|phone| phone["name"].as_str().unwrap().to_string()).collect()
    }

    fn is_out(&self, asker: &Asker) -> bool {
        ["/api/works", "/api/phones", "/api/items"].iter().all(|path| self.phones.get(&asker.cookie, path).status == 401)
    }
}

fn a_phone_is_in_only_after_allow() {
    let shop = Shop::new();
    assert_eq!(shop.card(), json!(null));
    shop.open();
    assert_eq!(shop.card()["asks"], json!([]));
    let before = read(&shop.phones.list());
    let pocket = shop.ask(POCKET);
    assert!(shop.is_out(&pocket) && read(&shop.phones.list()) == before && shop.names().is_empty(), "the list that gives access knows no phone yet");
    let answer = shop.allow(&pocket, " Pocket ");
    assert_eq!(answer.status, 204, "{}", answer.text());
    assert_eq!(shop.state(&pocket.cookie), json!({"state": "in"}));
    assert_eq!(shop.phones.get(&pocket.cookie, "/api/works").json()["works"][0]["title"], json!("Build with AI"));
    assert_eq!((shop.names(), shop.card()), (vec!["Pocket".to_string()], json!(null)));
    let page = shop.phones.get(&pocket.cookie, "/").text();
    assert!(page.contains("Add or disconnect a phone on your computer") && !page.contains("Point the camera") && !page.contains("__SENPAI_ADD"), "only the computer has the card");
    let again = shop.from(POCKET, &pocket.cookie, ASK, "{}");
    assert!(again.status == 409 && again.text().contains("added already"), "{}", again.text());
}

fn a_phone_can_ask_only_while_the_card_is_open() {
    let shop = Shop::new();
    let refuses = |what: &str| {
        let answer = shop.from(POCKET, "", ASK, "");
        assert!(answer.status == 403 && answer.text().contains("click Add a phone"), "{what}: {}", answer.text());
        assert_eq!(answer.header("Set-Cookie"), None, "{what}");
    };
    refuses("before");
    shop.open();
    let waiting = shop.ask(TABLET);
    assert_eq!(shop.click("cancel", &json!({})).status, 204);
    refuses("after Cancel");
    assert_eq!((shop.card(), shop.state(&waiting.cookie)), (json!(null), json!({"state": "ended"})));
    shop.open();
    assert_eq!(shop.allow(&waiting, "Tablet").status, 409);
    assert!(shop.card()["asks"] == json!([]) && shop.is_out(&waiting) && shop.names().is_empty());
}

fn a_phone_that_asks_learns_nothing() {
    let shop = Shop::new();
    shop.phones.add("counter-tablet");
    shop.phones.service.desk.ok(&["task", "add", "Sell cups"]);
    let page_of = |cookie: &str| {
        let page = shop.phones.get(cookie, "/").text();
        let nonce = page.split("nonce=\"").nth(1).unwrap().split('"').next().unwrap().to_string();
        page.replace(&nonce, "")
    };
    let answers = |cookie: &str| {
        let posts = ["/phone/ask/wait", "/phone/ask/stop", ASK].map(|path| shop.from(POCKET, cookie, path, "{}").text());
        [posts.concat(), page_of(cookie)].concat()
    };
    let closed = answers("");
    shop.open();
    let open = answers("");
    let asker = shop.ask(POCKET);
    for text in [closed, open, answers(&asker.cookie)] {
        for private in ["Build with AI", "Sell cups", "counter-tablet", HOST, "ada@example.com", shop.key.as_str(), asker.id.as_str()] {
            assert!(!text.contains(private), "{private}: {text}");
        }
    }
    let guess = shop.state("__Host-senpai=guess");
    assert_eq!(guess, json!({"state": "ended"}), "a number is only for the phone that got it");
}

fn only_the_computer_opens_allows_and_refuses() {
    let mut shop = Shop::new();
    let drawer = shop.phones.add("drawer");
    let desk = &shop.phones.service.desk;
    write(&desk.tmp.path().join("cups.html"), "<p>cups</p>");
    desk.ok(&["task", "add", "Cups"]);
    desk.ok(&["task", "attach", "1", "cups.html"]);
    let url = shop.phones.service.get("/api/works/build-with-ai/1", Some(&shop.key)).json()["files"][0]["url"].as_str().unwrap().to_string();
    let file_token = url.split('/').nth(1).unwrap().to_string();
    let token = split_url(desk.ok(&["inbox", "--json"])["inbox"].as_str().unwrap()).1;
    let (host, port) = (shop.phones.service.host(), shop.phones.service.port());

    let try_all = |shop: &Shop, id: &str| {
        for (action, body) in [("turn-on", json!({})), ("open", json!({})), ("cancel", json!({})), ("allow", json!({"id": id, "name": "mine"})), ("refuse", json!({"id": id}))] {
            let (path, body) = (format!("/api/phones/{action}"), body.to_string());
            let send = |method: &str, host: &str, path: &str, key: Option<&str>, more: &[(&str, &str)]| shop.phones.service.call(method, host, path, key, more, &body).status;
            assert_eq!(shop.phones.call(&drawer, "POST", &path, &body).status, 403, "{action}: a phone that can decide");
            assert_eq!(shop.phones.call("", "POST", &path, &body).status, 401, "{action}: a phone that is not added");
            let with_key = [("Host", HOST), ("Tailscale-User-Login", "ada@example.com"), ("Cookie", drawer.as_str()), ("X-Senpai-Key", shop.key.as_str())];
            assert_eq!(shop.phones.call_as(&with_key, "POST", &path, &body).status, 403, "{action}: the key at the door for phones");
            for wrong in [None, Some(""), Some("wrong"), Some(&shop.key[1..]), Some(file_token.as_str())] {
                assert_eq!(send("POST", &host, &path, wrong, &[]), 401, "{action}: {wrong:?}");
            }
            assert_eq!(send("POST", &host, &path, None, &[("Origin", "http://shop.localhost:3000"), ("Cookie", drawer.as_str())]), 401, "{action}: another site");
            let asked = shop.phones.service.call("OPTIONS", &host, &path, None, &[("Origin", "http://shop.localhost:3000"), ("Access-Control-Request-Headers", "x-senpai-key")], "");
            assert_eq!(asked.header("Access-Control-Allow-Origin"), None, "{action}");
            for other in [format!("shop.localhost:{port}"), format!("127.0.0.1:{port}"), HOST.to_string()] {
                assert_eq!(send("POST", &other, &path, Some(&shop.key), &[]), 404, "{action}: {other}");
            }
            assert_eq!(send("POST", &format!("127.0.0.1:{port}"), &format!("{token}api/phones/{action}"), Some(&shop.key), &[]), 404, "{action}: the address with a token");
            for method in ["GET", "PUT", "DELETE"] {
                assert_ne!(send(method, &host, &path, Some(&shop.key), &[]), 204, "{action}: {method}");
            }
        }
    };
    let shared = shop.phones.tailscale.served();
    try_all(&shop, "guess");
    assert_eq!((shop.card(), shop.phones.tailscale.served()), (json!(null), shared), "nobody else opened it or turned it on");
    shop.open();
    let asker = shop.ask(POCKET);
    try_all(&shop, &asker.id);
    assert_eq!(shop.card()["asks"].as_array().unwrap().len(), 1, "it is open and still waits");
    assert_eq!(shop.names(), ["drawer"]);
    for action in ["allow", "refuse"] {
        for bad in [json!([]), json!({}), json!({"id": 5, "name": "mine"}), json!({"name": "mine"})] {
            assert_eq!(shop.click(action, &bad).status, 400, "{action}: {bad}");
        }
        assert_eq!(shop.click(action, &json!({"id": asker.number.to_string(), "name": "mine"})).status, 409, "{action}: the number alone");
    }

    let old_key = shop.key.clone();
    shop.phones.service.stop();
    std::fs::remove_file(shop.phones.service.desk.home().join("login")).unwrap();
    shop.phones.service.start();
    shop.key = shop.phones.service.sign_in();
    let old = shop.phones.service.call("POST", &shop.phones.service.host(), "/api/phones/open", Some(&old_key), &[], "{}");
    assert_eq!((old.status, shop.card()), (401, json!(null)), "a key from before");
}

fn allow_counts_for_one_phone() {
    let shop = Shop::new();
    shop.open();
    let (mine, strange) = (shop.ask(POCKET), shop.ask(TABLET));
    assert_ne!(mine.number, strange.number);
    std::thread::scope(|scope| {
        let clicks: Vec<_> = (0..4).map(|_| scope.spawn(|| shop.allow(&mine, "Mine").status)).collect();
        let mut answers: Vec<u16> = clicks.into_iter().map(|click| click.join().unwrap()).collect();
        answers.sort();
        assert_eq!(answers, [204, 409, 409, 409], "a double click adds one phone once");
    });
    assert_eq!(shop.allow(&strange, "Strange").status, 409, "the card is done");
    assert_eq!((shop.names(), shop.state(&strange.cookie)), (vec!["Mine".to_string()], json!({"state": "refused"})));
    assert!(shop.is_out(&strange));
    assert_eq!(shop.phones.get(&mine.cookie, "/api/works").status, 200);
}

fn a_replaced_request_never_comes_in() {
    let shop = Shop::new();
    shop.open();
    let before = shop.ask(POCKET);
    let after = shop.ask(POCKET);
    assert_ne!(before.number, after.number);
    assert_eq!(shop.card()["asks"].as_array().unwrap().len(), 1, "one phone has one request");
    let late = shop.allow(&before, "Before");
    assert!(late.status == 409 && late.text().contains("nothing was added"), "{}", late.text());
    assert!(shop.is_out(&before) && shop.is_out(&after) && shop.names().is_empty());
    assert_eq!(shop.state(&before.cookie), json!({"state": "ended"}));
    assert_eq!(shop.allow(&after, "After").status, 204);
    assert!(shop.is_out(&before) && !shop.is_out(&after));
}

fn only_the_page_that_adds_a_phone_can_ask() {
    let shop = Shop::new();
    shop.open();
    let own = format!("https://{HOST}");
    let on_other_port = format!("{own}:8443");
    for (what, origin, header) in [("another site", "https://shop.example.com", "1"), ("another port", on_other_port.as_str(), "1"), ("a frame without an origin", "null", "1"), ("a form", own.as_str(), LEFT_OUT)] {
        let headers = [("Host", HOST), ("Tailscale-User-Login", "ada@example.com"), ("X-Forwarded-For", POCKET), ("Origin", origin), ("Senpai-Page", header)];
        let answer = shop.phones.call_as(&headers, "POST", ASK, "");
        assert_eq!((answer.status, answer.header("Set-Cookie")), (401, None), "{what}: {}", answer.text());
    }
    let not_in_network = shop.phones.call_as(&[("Host", HOST)], "POST", ASK, "");
    assert_eq!((not_in_network.status, shop.card()["asks"].clone()), (404, json!([])), "the internet has no Tailscale account");
}

fn the_number_of_requests_has_a_limit() {
    let shop = Shop::new();
    shop.open();
    let send = |ip: &str| shop.from(ip, "", ASK, "").status;
    let of_one_phone: Vec<u16> = (1..=7).map(|_| send(TABLET)).collect();
    assert_eq!(of_one_phone, [204, 204, 204, 204, 204, 429, 429]);
    assert_eq!(shop.card()["asks"].as_array().unwrap().len(), 1, "one phone cannot fill the card");
    let mine = shop.ask(POCKET);
    let of_many: Vec<u16> = (11..=14).map(|last| send(&format!("100.64.1.{last}"))).collect();
    assert_eq!(of_many, [204, 204, 429, 429]);
    assert_eq!(shop.card()["asks"].as_array().unwrap().len(), 4);
    assert_eq!(shop.allow(&mine, "Mine").status, 204, "a phone that asked in time is not pushed out");
    shop.open();
    assert_eq!(send(TABLET), 204, "a new card starts again");
}

fn two_addresses_of_a_device_are_one_phone() {
    let shop = Shop::new();
    let device = |name: &str, ips: [&str; 2]| json!({"DNSName": format!("{name}.example.ts.net."), "OS": "iOS", "UserID": 1, "TailscaleIPs": ips});
    let (four, six) = ("100.64.1.4", "fd7a:115c:a1e0::4");
    shop.phones.tailscale.status(json!({"BackendState": "Running", "Self": {"DNSName": format!("{HOST}.")}, "CertDomains": [HOST],
        "Peer": {"a": device("pocket", [POCKET, "fd7a:115c:a1e0::7"]), "b": device("strange", [four, six])}}));
    shop.open();
    wait_for(5.0, "the devices", || shop.card()["online"].is_array().then_some(()));
    let send = |ip: &str| shop.from(ip, "", ASK, "").status;
    assert_eq!([send(four), send(six), send(four), send(six), send(four), send(six)], [204, 204, 204, 204, 204, 429]);
    assert_eq!(shop.card()["asks"].as_array().unwrap().len(), 1);
    let mine = shop.ask("fd7a:115c:a1e0::7");
    let again = shop.ask(POCKET);
    assert_eq!(shop.card()["asks"].as_array().unwrap().len(), 2);
    assert_eq!((shop.allow(&mine, "Old").status, shop.allow(&again, "Mine").status), (409, 204));
}

fn a_refused_or_stopped_phone_is_out() {
    let shop = Shop::new();
    shop.open();
    let refused = shop.ask(POCKET);
    assert_eq!(shop.click("refuse", &json!({"id": refused.id})).status, 204);
    assert_eq!(shop.state(&refused.cookie), json!({"state": "refused"}));
    let stopped = shop.ask(TABLET);
    assert_eq!(shop.from(TABLET, "", "/phone/ask/stop", "").status, 204);
    assert_eq!(shop.card()["asks"].as_array().unwrap().len(), 1, "only the phone itself stops its request");
    assert_eq!(shop.from(TABLET, &stopped.cookie, "/phone/ask/stop", "").status, 204);
    for asker in [&refused, &stopped] {
        assert_eq!(shop.allow(asker, "Late").status, 409);
        assert_eq!(shop.click("refuse", &json!({"id": asker.id})).status, 409);
        assert!(shop.is_out(asker));
    }
    assert_eq!((shop.card()["asks"].clone(), shop.names().len()), (json!([]), 0), "the card still waits for the right phone");
    assert_eq!(shop.allow(&shop.ask(POCKET), "Mine").status, 204);
}

fn a_restart_refuses_the_phones_that_ask() {
    let mut shop = Shop::new();
    shop.open();
    let asker = shop.ask(POCKET);
    shop.phones.service.stop();
    shop.phones.service.start();
    assert_eq!(shop.phones.service.get("/", None).status, 200);
    assert_eq!((shop.card(), shop.state(&asker.cookie)), (json!(null), json!({"state": "ended"})));
    assert_eq!(shop.allow(&asker, "Pocket").status, 409);
    shop.open();
    assert_eq!(shop.allow(&asker, "Pocket").status, 409);
    assert!(shop.is_out(&asker) && shop.names().is_empty());
}

fn a_damaged_list_lets_no_new_phone_in() {
    let shop = Shop::new();
    shop.open();
    let asker = shop.ask(POCKET);
    let good = read(&shop.phones.list());
    for damaged in ["", "{", "{\"phones\": []}", &json!({"host": HOST}).to_string()] {
        write(&shop.phones.list(), damaged);
        assert_eq!(shop.allow(&asker, "Pocket").status, 500, "{damaged}");
        assert_eq!(shop.click("open", &json!({})).status, 500, "{damaged}");
        assert_eq!(shop.from(POCKET, "", ASK, "").status, 404, "{damaged}");
        assert_eq!(read(&shop.phones.list()), damaged, "a list that senpai cannot read stays as it is");
    }
    std::fs::remove_file(shop.phones.list()).unwrap();
    assert_eq!((shop.allow(&asker, "Pocket").status, shop.phones.list().exists()), (500, false));
    write(&shop.phones.list(), &good);
    assert_eq!(shop.allow(&asker, "Pocket").status, 204, "it still waits");
}

fn a_removal_of_the_phones_ends_the_card() {
    let shop = Shop::new();
    shop.open();
    let asker = shop.ask(POCKET);
    assert_eq!(shop.phones.command(&["remove", "--all"]).code, EXIT_OK);
    assert_eq!(shop.allow(&asker, "Pocket").status, 409);
    shop.phones.new_code("first");
    assert_eq!((shop.card(), shop.allow(&asker, "Pocket").status), (json!(null), 409));
    assert!(shop.is_out(&asker) && shop.names().is_empty());
}

fn a_new_phone_needs_a_name_of_its_own() {
    let shop = Shop::new();
    shop.phones.add("till");
    shop.open();
    let asker = shop.ask(POCKET);
    let long = "x".repeat(61);
    for (name, status) in [("", 400), ("  ", 400), ("-x", 400), ("a\nb", 400), ("till\u{202e}", 400), ("\u{2067}Kasir", 400), (long.as_str(), 400), ("till", 409)] {
        let answer = shop.allow(&asker, name);
        assert_eq!(answer.status, status, "{name}: {}", answer.text());
        assert!(shop.is_out(&asker));
    }
    assert_eq!(shop.allow(&asker, "Kasir 2").status, 204);
    assert_eq!(shop.names(), ["till", "Kasir 2"]);
}
