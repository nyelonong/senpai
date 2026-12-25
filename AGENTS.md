# senpai

senpai is the human-in-the-loop review client for coding agents. It must fail closed: an error, a malformed reviewer result or a change to the reviewed state never grants approval.

The inbox service (`senpai serve`) only queues, shows and relays. Keep every approval decision (snapshot, fingerprint, recheck, ledger) in the client, so a dead or misbehaving service fails reviews closed. Tests must never touch the real inbox or Rex/Tern panes: the black-box suite (`tests/black_box/`) runs every command with `SENPAI_INBOX=0` or a private `SENPAI_HOME`, without `REX_SESSION`/`REX_BLOCK`/`TERN_PANE`, and with `SENPAI_TERMINAL_BROWSER=none`. The terminal UI (`senpai tui`) only sends decisions to the service, which checks them like the page's.

What senpai must be, in each change:

1. Light: a small binary, few parts, no feature that only one setup needs.
2. Sparing with CPU, memory, energy, disk and network. Compare with the previous build when a change adds a loop, a poll or a dependency.
3. Good to use: a page or message says what happened and what to do next.

This repository is public. Keep it a mechanism with neutral defaults: names of people, companies, projects or servers, and personal rules, belong in the global config, a `.workbench.yaml` or the work folder. That includes tests, examples, commit messages and branch names; use invented names such as `shop`. Without a config, a new rule must change nothing.

Keep the request/result JSON, exit codes, ledger file name and producer values, and the `TASK_REVIEW_*` and `HTML_REVIEW_*` variables compatible with existing callers unless a change is approved. Add a crate dependency only for a demonstrated need. Never add credentials, ledgers, live review URLs or session files.

Gate:

```sh
cargo clippy --profile fast --all-targets -- -D warnings
cargo test --profile fast
node --test tests/test_diff_view.js
```

`--profile fast` is `release` without LTO, for tests and clippy only. Install and publish only `release` builds.

After changing the binary, run `cargo install --path .` so agents use the new build. To release, bump `version` in `Cargo.toml`, commit, and push a matching `v*` tag; `.github/workflows/release.yml` tests, builds and publishes. `skills/senpai/SKILL.md` is the agent skill; keep it in step with the commands it documents.

Do not create or publish a remote without explicit approval.
