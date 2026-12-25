use std::os::unix::fs::symlink;
use std::path::PathBuf;

use crate::phone::Phones;
use crate::support::*;
use crate::work::Desk;

pub const TESTS: &[(&str, fn())] = &[
    ("a_link_leads_to_a_listed_document", a_link_leads_to_a_listed_document),
    ("a_note_is_found_by_its_name_in_the_outer_listed_folder", a_note_is_found_by_its_name_in_the_outer_listed_folder),
    ("no_link_leads_out_of_the_listed_folders", no_link_leads_out_of_the_listed_folders),
    ("a_way_through_an_outside_folder_does_not_tell_if_it_is_there", a_way_through_an_outside_folder_does_not_tell_if_it_is_there),
    ("one_request_asks_for_a_limited_number_of_links", one_request_asks_for_a_limited_number_of_links),
    ("no_image_comes_from_outside_the_listed_folders", no_image_comes_from_outside_the_listed_folders),
    ("the_content_of_an_image_says_what_it_is", the_content_of_an_image_says_what_it_is),
    ("an_image_cannot_run_a_script_in_the_page", an_image_cannot_run_a_script_in_the_page),
    ("an_image_that_is_too_large_is_not_sent", an_image_that_is_too_large_is_not_sent),
    ("links_and_images_need_the_key_of_the_visitor", links_and_images_need_the_key_of_the_visitor),
    ("a_phone_gets_no_image_with_a_key_in_its_text", a_phone_gets_no_image_with_a_key_in_its_text),
];

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\x02\x80\0\0\x01\xe0rest";
const NOT_HERE: &str = "There is no document at this address.";

struct Shop {
    phones: Phones,
    key: String,
}

impl Shop {
    fn new() -> Self {
        let desk = Desk::new();
        let person = desk.person();
        for (name, text) in [
            ("notes/index.md", "# Index\n"),
            ("notes/suppliers/cups.md", "# Cups\n"),
            ("notes/suppliers/50% off é.md", "# Off\n"),
            ("notes/till/cups.md", "# Cups at the till\n"),
            ("code/shop/docs/refund.md", "# Refund\n"),
            ("code/shop/README.md", "# Secret\n"),
            ("outside/secret.md", "# Secret\n"),
            ("notes/.hidden/secret.md", "# Secret\n"),
            ("notes/.secret.md", "# Secret\n"),
            ("notes/build/secret.md", "# Secret\n"),
            ("notes/secret.txt", "Secret\n"),
        ] {
            write(&person.join(name), text);
        }
        for name in ["notes/pics/cup.png", "outside/secret.png", "notes/.hidden/secret.png", "notes/.secret.png", "notes/build/secret.png", "code/shop/secret.png", "code/shop/docs/flow.png"] {
            write(&person.join(name), "");
            std::fs::write(person.join(name), PNG).unwrap();
        }
        symlink(person.join("outside"), person.join("notes/linked")).unwrap();
        symlink(person.join("outside/secret.md"), person.join("notes/link.md")).unwrap();
        symlink(person.join("outside/secret.png"), person.join("notes/link.png")).unwrap();
        symlink(person.join("notes/index.md"), person.join("outside/way-in.md")).unwrap();
        symlink(person.join("notes/pics/cup.png"), person.join("outside/way-in.png")).unwrap();
        desk.configure("folders: [~/notes/suppliers, ~/notes, ~/code/**/docs]\n");
        let phones = Phones::of(desk);
        let key = phones.service.sign_in();
        Self { phones, key }
    }

    fn full(&self, name: &str) -> PathBuf {
        self.phones.service.desk.person().join(name)
    }

    fn get(&self, path: &str) -> Response {
        self.phones.service.get(path, Some(&self.key))
    }

    fn links(&self, note: &str, query: &str) -> Value {
        let answer = self.get(&format!("/api/links{}?{query}", self.full(note).display()));
        assert_eq!(answer.status, 200, "{}", answer.text());
        answer.json()
    }

    fn image(&self, name: &str) -> Response {
        self.get(&format!("/api/images{}", self.full(name).display()))
    }

    fn assert_refused(&self, name: &str) {
        let answer = self.image(name);
        assert!(answer.status == 404 && answer.text().contains(NOT_HERE), "{name}: {} {}", answer.status, answer.text());
    }
}

fn a_link_leads_to_a_listed_document() {
    let shop = Shop::new();
    let at = |name: &str| json!({"path": shop.full(name)});
    let query = "path=suppliers%2Fcups.md&path=suppliers%2F50%2525%2520off%2520%25C3%25A9.md&path=.%2Fsuppliers%2F..%2F..%2Fcode%2Fshop%2Fdocs%2Frefund.md&path=pics%2Fcup.png&path=gone.md&path=suppliers";
    let image = json!({"path": shop.full("notes/pics/cup.png"), "isImage": true, "width": 640, "height": 480});
    assert_eq!(
        shop.links("notes/index.md", query),
        json!({"paths": {
            "suppliers/cups.md": at("notes/suppliers/cups.md"),
            "suppliers/50%25%20off%20%C3%A9.md": at("notes/suppliers/50% off é.md"),
            "./suppliers/../../code/shop/docs/refund.md": at("code/shop/docs/refund.md"),
            "pics/cup.png": image,
        }, "notes": {}})
    );
    let full = shop.full("notes/till/cups.md").display().to_string();
    assert_eq!(shop.links("notes/index.md", &format!("path={full}"))["paths"][&full], at("notes/till/cups.md"), "agents write full paths");
    assert_eq!(shop.links("notes/index.md", ""), json!({"paths": {}, "notes": {}}));
    let gone = shop.get(&format!("/api/links{}?note=cups", shop.full("notes/gone.md").display()));
    assert!(gone.status == 404 && gone.text().contains(NOT_HERE), "{}", gone.text());
}

fn a_note_is_found_by_its_name_in_the_outer_listed_folder() {
    let shop = Shop::new();
    let notes = shop.links("notes/suppliers/cups.md", "note=Index&note=cups&note=till/cups&note=cup.png&note=refund&note=gone")["notes"].clone();
    let path = |name: &str| notes[name]["path"].as_str().map(PathBuf::from);
    assert_eq!(path("Index"), Some(shop.full("notes/index.md")), "the folder inside is listed first");
    assert_eq!(path("cups"), Some(shop.full("notes/suppliers/cups.md")));
    assert_eq!(path("till/cups"), Some(shop.full("notes/till/cups.md")));
    assert_eq!((&notes["cup.png"]["width"], path("refund"), path("gone")), (&json!(640), None, None), "{notes}");
    let docs = shop.links("code/shop/docs/refund.md", "note=docs/refund&note=flow.png&note=README&note=secret.png")["notes"].clone();
    assert_eq!(docs.as_object().unwrap().keys().collect::<Vec<_>>(), ["docs/refund", "flow.png"], "only what is listed: {docs}");
}

const WAYS_OUT: [&str; 15] = [
    "../outside/secret", "%2e%2e/outside/secret", "..%2foutside%2fsecret", "suppliers/../../outside/secret", "linked/secret", "link", ".secret", ".hidden/secret", "build/secret",
    "../code/shop/secret", "../code/shop/docs/../secret", "/outside/secret", "//outside/secret", "%252e%252e/outside/secret", "../outside/way-in",
];

fn encode(text: &str) -> String {
    text.bytes().map(|byte| format!("%{byte:02X}")).collect()
}

fn no_link_leads_out_of_the_listed_folders() {
    let shop = Shop::new();
    let mut targets: Vec<String> = WAYS_OUT.iter().flat_map(|way| [format!("{way}.md"), format!("{way}.png"), way.to_string()]).collect();
    targets.extend(["outside/secret.md", "outside/secret.png", "code/shop/README.md"].map(|name| shop.full(name).display().to_string()));
    targets.extend(["secret.txt", "../code/shop/README.md", "/etc/hosts", "linked", ".", "..", "/", "\0", "a\0.md", "file:///etc/hosts"].map(str::to_string));
    let query: Vec<String> = targets.iter().flat_map(|target| ["path", "note"].map(|kind| format!("{kind}={}", encode(target)))).collect();
    assert_eq!(shop.links("notes/index.md", &query.join("&")), json!({"paths": {}, "notes": {}}));

    let answer = shop.phones.service.call("POST", &shop.phones.service.host(), "/api/folders/stop", Some(&shop.key), &[], &json!({"folder": shop.full("code/**/docs")}).to_string());
    assert_eq!(answer.status, 200, "{}", answer.text());
    assert_eq!(shop.links("notes/index.md", "path=../code/shop/docs/refund.md&path=../code/shop/docs/flow.png")["paths"], json!({}), "a folder that was stopped");
    shop.assert_refused("code/shop/docs/flow.png");
}

fn a_way_through_an_outside_folder_does_not_tell_if_it_is_there() {
    let shop = Shop::new();
    let paths = shop.links("notes/index.md", "path=../outside/../notes/till/cups.md&path=../gone/../notes/till/cups.md")["paths"].clone();
    assert_eq!(paths["../outside/../notes/till/cups.md"], paths["../gone/../notes/till/cups.md"], "{paths}");
    for (kind, name) in [("documents", "notes/index.md"), ("images", "notes/pics/cup.png")] {
        let status = |folder: &str| shop.get(&format!("/api/{kind}{}/../{name}", shop.full(folder).display())).status;
        assert_eq!(status("outside"), status("gone"), "{kind}");
    }
}

fn one_request_asks_for_a_limited_number_of_links() {
    let shop = Shop::new();
    let ask = |count: usize| shop.get(&format!("/api/links{}?{}note=cups", shop.full("notes/index.md").display(), "path=till/cups.md&".repeat(count - 1)));
    assert_eq!(ask(200).status, 200);
    let answer = ask(201);
    assert!(answer.status == 400 && answer.text().contains("at most 200 links"), "{} {}", answer.status, answer.text());
}

fn no_image_comes_from_outside_the_listed_folders() {
    let shop = Shop::new();
    assert_eq!(shop.image("notes/pics/cup.png").body, PNG);
    assert_eq!(shop.image("notes/suppliers/../pics/cup.png").status, 200);
    for way in WAYS_OUT {
        shop.assert_refused(&format!("notes/{}.png", way.trim_start_matches('/')));
    }
    for name in ["outside/secret.png", "code/shop/secret.png", "notes/pics", "notes/gone.png", "notes/index.md", "notes/secret.txt", "notes/pics/cup.png/", "notes/pics/cup.png%00"] {
        if name.ends_with('/') {
            assert_eq!(shop.image(name).body, PNG, "an empty name says nothing");
        } else {
            shop.assert_refused(name);
        }
    }
    let documents = shop.get(&format!("/api/documents{}", shop.full("notes/pics/cup.png").display()));
    assert_eq!(documents.status, 404, "an image is no document");
}

fn the_content_of_an_image_says_what_it_is() {
    let shop = Shop::new();
    for (name, content, kind) in [
        ("a.jpg", PNG, "image/png"),
        ("b.svg", PNG, "image/png"),
        ("c.png", b"GIF89a\x01\0\x01\0", "image/gif"),
        ("d.png", b"\xff\xd8\xff\xe0", "image/jpeg"),
        ("e.png", b"RIFF\0\0\0\0WEBPVP8 ", "image/webp"),
        ("f.png", b"<svg xmlns='http://www.w3.org/2000/svg'/>", "image/svg+xml"),
    ] {
        std::fs::write(shop.full("notes").join(name), content).unwrap();
        let answer = shop.image(&format!("notes/{name}"));
        assert_eq!((answer.status, answer.header("content-type")), (200, Some(kind)), "{name}");
        assert_eq!(answer.header("x-content-type-options"), Some("nosniff"));
    }
    for (name, content) in [("page.png", "<html><script>alert(1)</script>"), ("page.svg", "<!doctype html><svg></svg>"), ("key.png", "Secret words"), ("empty.png", "")] {
        write(&shop.full("notes").join(name), content);
        shop.assert_refused(&format!("notes/{name}"));
    }
}

fn an_image_cannot_run_a_script_in_the_page() {
    let shop = Shop::new();
    write(&shop.full("notes/bad.svg"), "<svg xmlns=\"http://www.w3.org/2000/svg\" onload=\"alert(1)\"><script>alert(1)</script></svg>");
    let answer = shop.image("notes/bad.svg");
    let policy = answer.header("content-security-policy").unwrap();
    assert_eq!(answer.status, 200);
    assert!(policy.contains("default-src 'none'") && policy.contains("sandbox") && !policy.contains("allow-") && !policy.contains("script-src"), "{policy}");
    assert_eq!(answer.header("cache-control"), Some("no-store"));

    let page = shop.phones.service.get("/", None);
    let policy = page.header("content-security-policy").unwrap();
    let images = policy.split(';').find(|rule| rule.trim().starts_with("img-src")).unwrap();
    assert_eq!(images.trim(), "img-src 'self' data:", "nothing loads from the internet, and no blob: opens with the rights of the page");
}

fn an_image_that_is_too_large_is_not_sent() {
    let shop = Shop::new();
    let (large, whole) = (shop.full("notes/large.png"), 10 << 20);
    std::fs::write(&large, PNG).unwrap();
    let file = std::fs::File::options().write(true).open(&large).unwrap();
    file.set_len(whole).unwrap();
    assert_eq!(shop.image("notes/large.png").body.len() as u64, whole);
    file.set_len(whole + 1).unwrap();
    let refused = shop.image("notes/large.png");
    assert!(refused.status == 413 && refused.text().contains("10 MB"), "{}", refused.status);
    assert_eq!(shop.links("notes/index.md", "note=large.png")["notes"], json!({"large.png": {"path": large, "isImage": true, "isLarge": true}}));
}

fn links_and_images_need_the_key_of_the_visitor() {
    let shop = Shop::new();
    let cookie = shop.phones.add("pocket");
    let links = format!("/api/links{}?note=cups", shop.full("notes/index.md").display());
    let image = format!("/api/images{}", shop.full("notes/pics/cup.png").display());
    for path in [&links, &image] {
        assert_eq!((shop.phones.service.get(path, None).status, shop.phones.get("", path).status), (401, 401), "{path}");
        assert_eq!((shop.get(path).status, shop.phones.get(&cookie, path).status), (200, 200), "{path}");
        assert_eq!(shop.phones.call(&cookie, "POST", path, "{}").status, 403, "{path} only reads");
        let with_key = format!("{path}{}key={}", if path.contains('?') { '&' } else { '?' }, shop.key);
        assert_eq!(shop.phones.service.get(&with_key, None).status, 401, "no key counts in an address");
    }
}

fn a_phone_gets_no_image_with_a_key_in_its_text() {
    let shop = Shop::new();
    let cookie = shop.phones.add("pocket");
    let token = ["gh", "p_a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8"].concat();
    write(&shop.full("notes/map.svg"), &format!("<svg><text>{token}</text></svg>"));
    write(&shop.full("notes/map.md"), &format!("{token}\n"));
    let address = |kind: &str, name: &str| format!("/api/{kind}{}", shop.full(name).display());
    for path in [address("images", "notes/map.svg"), address("documents", "notes/map.md")] {
        let refused = shop.phones.get(&cookie, &path);
        assert!(refused.status == 403 && refused.text().contains("your computer") && !refused.text().contains(&token), "{path}: {}", refused.text());
        assert!(shop.get(&path).text().contains(&token), "{path}");
    }
}
