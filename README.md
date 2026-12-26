<div align="center">

# 先輩 senpai

**senpai commits only the code you approved.**

Review what your coding agents wrote, answer their questions, and follow their tasks.
senpai runs on your computer. It has no cloud service and no account.

https://github.com/user-attachments/assets/ca54d78c-e9fb-4deb-b499-7c11f3181977

<sub>Sound on. No player? <a href="media/senpai-film.mp4">Download the film</a>, or see the <a href="media/senpai-film-poster.jpg">poster</a>.</sub>

</div>

## 始め方 Start

```sh
curl -fsSL https://raw.githubusercontent.com/nyelonong/senpai/main/install.sh | sh
senpai install
```

Then tell your agent: *"When you're done, ask me to review the diff with senpai."*

For macOS and Linux, with Git and a browser. `senpai install` adds the senpai skill to
Claude Code, Codex, Pi and Antigravity.

## 見る What you see

- **Reviews.** The real diff or the plan. For a diff, the agent can add a guide with diagrams.
  Ask about a line, comment, then approve or request changes.
- **Tasks.** `senpai open` shows what your agents work on and what waits for you. After
  `senpai install --agents`, it also lists the running agents of Claude Code, Pi and Antigravity.
- **Documents.** The Markdown files in folders that you choose, with search.
- **[Your phone](REFERENCE.md#add-your-phone)**, when senpai runs on a Mac. Scan a QR code, compare
  the number, click **Allow** on the Mac. The phone connects through your own Tailscale network. It
  asks for no password, so whoever can use that phone can use senpai on it.

## 承認 What approve means

The approval belongs to the content that you approved. If the files change afterwards,
`senpai commit` refuses and you review again. An error never counts as approval.

A plain `git commit` still passes, unless you set `guard.require_review: true` in
`~/.config/senpai/config.yaml` and run `senpai install`, which adds a
[pre-commit hook](REFERENCE.md#verify-and-commit) (Git 2.54 or later) that `--no-verify` skips.

## 静か Under the hood

| | |
| --- | --- |
| One binary | 5.8 MB, written in Rust |
| Memory at rest | 1.5 MB after start, about 8 MB after searches |
| CPU at rest | 0% |
| Nobody around | it exits after 10 minutes with nothing waiting and no page open. With `senpai address` (macOS), opening the page starts it again |
| Search | 2,700 Markdown files (12 MB) in under 0.05 s, without an index |
| Web framework | none |
| Database | none, plain files |

Measured on a Mac with an Apple M5 and 24 GB, macOS 27.2, with the files already in the disk cache.

A [model of the approval rule](proofs/README.md) was checked: within its bounds, no order of events
ends in a commit of content that was not approved. That is about the model. Of the Rust code, the
function that allows or refuses a commit is [proven too](proofs/README.md#what-is-proven-about-the-code),
for commits with at most 3 parents. The rest is tested.

## 詳しく More

[Reference](REFERENCE.md) · [Releases](https://github.com/nyelonong/senpai/releases)

Code: [MIT](LICENSE). Third-party terms: [NOTICE](NOTICE). The film and fonts have
[their own terms](REFERENCE.md#license-and-assets). Film music: "anime" by PuyoPuyoMegaFan1234,
under the Pixabay Content License.
