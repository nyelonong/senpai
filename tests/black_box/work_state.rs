use crate::support::*;
use crate::work::Desk;

pub const TESTS: &[(&str, fn())] = &[
    ("the_log_keeps_each_reason", the_log_keeps_each_reason),
    ("a_change_that_was_not_saved_leaves_no_entry", a_change_that_was_not_saved_leaves_no_entry),
    ("a_damaged_config_stops_only_what_needs_it", a_damaged_config_stops_only_what_needs_it),
];

fn log(desk: &Desk, id: &str) -> Vec<String> {
    let path = desk.root().join(id).join("log.jsonl");
    let entries = if path.exists() { read_entries(&path) } else { Vec::new() };
    entries.iter().map(|entry| entry["text"].as_str().unwrap().to_string()).collect()
}

fn set_mode(path: &std::path::Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

fn the_log_keeps_each_reason() {
    let desk = Desk::new();
    let id = "build-with-ai";
    desk.ok(&["work", "park", id, "--note", "Waits for the bank"]);
    desk.ok(&["work", "park", id, "--note", "Holiday"]);
    desk.ok(&["work", "resume", id]);
    desk.ok(&["work", "close", id, "--outcome", "dropped", "--note", "Too large"]);
    desk.ok(&["work", "resume", id]);
    desk.ok(&["work", "close", id, "--outcome", "done"]);
    desk.ok(&["work", "resume", id]);
    let expected = [
        "Parked: Waits for the bank",
        "Parked: Holiday",
        "Resumed; it was parked: Holiday",
        "Closed as dropped: Too large",
        "Reopened; it was closed as dropped: Too large",
        "Closed as done",
        "Reopened; it was closed as done",
    ];
    assert_eq!(log(&desk, id), expected);
    assert_eq!(read(&desk.file("work.yaml")), "title: \"Build with AI\"\n");
}

fn a_change_that_was_not_saved_leaves_no_entry() {
    let desk = Desk::new();
    let id = "build-with-ai";
    desk.ok(&["work", "log", "Started"]);
    let before = read(&desk.file("work.yaml"));
    set_mode(&desk.root().join(id), 0o500);
    desk.refused(&["work", "park", id, "--note", "Holiday"], "nothing is changed");
    set_mode(&desk.root().join(id), 0o700);
    set_mode(&desk.file("log.jsonl"), 0o400);
    desk.refused(&["work", "park", id, "--note", "Holiday"], "nothing is changed");
    set_mode(&desk.file("log.jsonl"), 0o600);
    assert_eq!((log(&desk, id), read(&desk.file("work.yaml"))), (vec!["Started".to_string()], before));
    let left = std::fs::read_dir(desk.root().join(id)).unwrap().map(|file| file.unwrap().file_name().into_string().unwrap());
    assert_eq!(left.filter(|name| name.starts_with('.')).count(), 0);
}

fn a_damaged_config_stops_only_what_needs_it() {
    let desk = Desk::new();
    desk.configure("work:\n  max_active: none\n");
    desk.ok(&["work", "park", "build-with-ai", "--note", "Holiday"]);
    desk.refused(&["work", "resume", "build-with-ai"], "max_active");
    desk.refused(&["work", "close", "build-with-ai", "--outcome", "done"], "max_active");
}
