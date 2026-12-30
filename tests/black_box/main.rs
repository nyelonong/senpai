//! Black-box tests: they drive the built `senpai` binary from the outside and
//! check its exit codes, JSON, ledger, pages and inbox, the way an agent or a
//! person would meet them.
//!
//! The same test binary also plays every fake the tests need (the stub
//! reviewer, `rex`, `tern`): started by a fake's wrapper script with
//! `--senpai-fake=ROLE` as its first argument, it acts that part and exits, so
//! the shipped binary carries no test-only code. The role is an argument, not
//! an environment variable, so a stray export can never turn the run into a
//! fake that passes without testing anything.

mod address;
mod agents;
mod answers;
mod client;
mod commit;
mod document_links;
mod fakes;
mod folders;
mod guard;
mod inbox;
mod install;
mod like_git;
mod lint;
mod page;
mod phone;
mod phone_acts;
mod phone_ask;
mod phone_page;
mod phone_setup;
mod promise;
mod pulls;
mod questions;
mod running;
mod session;
mod skill;
mod support;
mod work;
mod work_page;
mod work_state;

use libtest_mimic::{Arguments, Trial};

fn main() {
    let argv: Vec<String> = std::env::args().collect();
    if let Some(role) = argv.get(1).and_then(|a| a.strip_prefix(fakes::ROLE_FLAG)) {
        let mut rest = vec![argv[0].clone()];
        rest.extend_from_slice(&argv[2..]);
        std::process::exit(fakes::run(role, &rest));
    }
    let args = Arguments::from_args();
    let mut trials = Vec::new();
    for (module, tests) in [("address", address::TESTS), ("agents", agents::TESTS), ("answers", answers::TESTS), ("client", client::TESTS), ("commit", commit::TESTS), ("document_links", document_links::TESTS), ("folders", folders::TESTS), ("guard", guard::TESTS), ("install", install::TESTS), ("like_git", like_git::TESTS), ("lint", lint::TESTS), ("page", page::TESTS), ("phone", phone::TESTS), ("phone_acts", phone_acts::TESTS), ("phone_ask", phone_ask::TESTS), ("phone_page", phone_page::TESTS), ("phone_setup", phone_setup::TESTS), ("promise", promise::TESTS), ("pulls", pulls::TESTS), ("questions", questions::TESTS), ("inbox", inbox::TESTS), ("running", running::TESTS), ("session", session::TESTS), ("skill", skill::TESTS), ("work", work::TESTS), ("work_page", work_page::TESTS), ("work_state", work_state::TESTS)] {
        for &(name, test) in tests {
            trials.push(Trial::test(format!("{module}::{name}"), move || {
                test();
                Ok(())
            }));
        }
    }
    libtest_mimic::run(&args, trials).exit();
}
