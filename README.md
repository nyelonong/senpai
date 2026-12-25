<div align="center">

# 先輩 senpai

**Every agent needs a senpai.**

Review your coding agent’s real diff or plan in a local browser. The agent waits for your decision, and approval covers exactly the state you reviewed.

https://github.com/user-attachments/assets/ca54d78c-e9fb-4deb-b499-7c11f3181977

</div>

## Install

```sh
curl -fsSL https://raw.githubusercontent.com/nyelonong/senpai/main/install.sh | sh
senpai install
```

The installer checks the package’s SHA-256 checksum and puts `senpai` in
`~/.local/bin`. It supports macOS and Linux on ARM64 and x86_64. Run it again to
update, then check it with `senpai --version`. Senpai needs Git and a local
browser, not Node or Python. The skill supports Claude Code, Codex, Pi, and
Antigravity.

## Quick start

Ask your agent: *“When you're done, ask me to review the diff with senpai.”*
Or run this yourself from a Git repository with uncommitted changes:

```sh
senpai review --criterion "Check this change and its tests" --repo "$(pwd -P)"
```

Comment on any line and choose **Approve** or **Request changes**. After approval, run `senpai commit --message "..."`: it commits exactly
what you approved. If the reviewed state changes, review it again.

To review and commit only part of a file, stage that part and pass `--staged FILE`.

## Checks before a commit

senpai can run your own scripts on the changes. `senpai preflight` and `senpai review`
run them before the page opens, so you never read a diff that a check refuses.
`senpai commit` runs them again; if one fails there, nothing is committed and the
approval stays valid. Reviews of a commit range, a pull request or a document run
no checks. There are two config files:

```yaml
# ~/.config/senpai/config.yaml (or the file that SENPAI_CONFIG names)
trusted_roots:
  - ~/work/shop
```

```yaml
# ~/work/shop/.workbench.yaml
senpai:
  require_review: true
  checks:
    - bin/check-comments
    - bin/check-tests --strict
```

- Every `.workbench.yaml` (`senpai:` section) or `senpai.yaml` from the repository up to your home folder (or up to
  `/` for a repository outside it) applies. Each one with senpai settings
  must be under a `trusted_roots` folder; otherwise senpai stops and runs
  nothing. Keeping both files in one folder, or putting corrupt YAML in either, stops it too.
- In `.workbench.yaml`, senpai ignores other top-level tool sections and refuses misplaced keys at the top level.
- Global checks run first, then those of the highest folder, down to the repository.
  A nearer file can add checks but cannot remove one.
- A program path starts at the folder of its config file; `PATH` is not searched.
  A check runs without a shell, so `&&`, `|`, `$VAR` and the like are refused.
- Each check runs once for each repository, in that repository, with the changed
  paths as arguments. These include deleted files and the old name of a renamed
  file, and a path can start with `-`. `SENPAI_ROOT` is the config folder and `SENPAI_REPO` the repository.
- Every check runs before the first commit. A check that edits a reviewed file stops
  the review or the commit.
- A check has 600 seconds, or `SENPAI_CHECK_TIMEOUT` seconds. When it ends, senpai also
  stops every program that it left running in its process group.
- `senpai.require_review: true` (or `guard.require_review: true` in `senpai.yaml` or global config)
  tells `senpai install` to enable the `senpai gate` pre-commit hook for that folder
  (requires Git 2.54 or later). `senpai install` checks each listed `trusted_roots` folder directly
  (and the global config), so place `require_review: true` in a listed `trusted_roots` folder
  rather than an unlisted subfolder. `senpai commit` itself always requires a review.
- For a `--staged` file, the working tree can hold more than the commit. A check that
  needs the exact text reads it with `git show :FILE`.

## What the agent checked

An agent can check its own work before you read it, for example for bugs or for
needless comments. List the checks that you expect, and the review page shows which ones ran:

```yaml
# ~/.config/senpai/config.yaml, or under `senpai:` in a .workbench.yaml
agent_checks: [comments, bugs]
```

```sh
senpai checked --check bugs --result "OK with 1 note" --repo ~/work/shop
```

| State | Meaning |
| --- | --- |
| Checked | every file is as it was at the check |
| Changed since | the named files changed after the check, or it did not cover them |
| Not run | no check is recorded for this work |

This is what the agent reports, not proof. It refuses nothing and approves nothing.
See [REFERENCE.md](REFERENCE.md#what-the-agent-checked).

## Lint new work

`senpai lint` checks what an agent wrote before you read it:

```sh
senpai lint go          # golangci-lint on the new code
senpai lint comments    # the new comments, so that an agent removes the ones that only repeat the code
senpai lint docs        # paths, commands and flags in CLAUDE.md and AGENTS.md that do not exist any more
```

New is what changed since the merge base with `origin/main`, or with `--base REF`.
A lint runs only when you call it, for example from a script in `checks`. See [REFERENCE.md](REFERENCE.md#lint).

## Work that ends

`senpai work` and `senpai task` keep the tasks of your agents. `senpai open` shows one page with
what waits for you, your works and what runs. Press `⌘K` there to jump to anything.
It also shows the Markdown files of the [folders that you add there](REFERENCE.md#documents), and
**Jump to** searches their text.
A work has a goal, and it ends as `done` or as `dropped`:

```sh
senpai work new "Shop checkout" --goal "A buyer can pay by card"
senpai work park shop-checkout --note "Waits for the bank"
senpai work resume shop-checkout
senpai work close shop-checkout --outcome done
```

You can do the same on the page of the work: **Park**, **Finish** and **Drop** are under its title, and a
work that stopped has **Resume** or **Reopen**. An agent that still works on it is
[told once to stop](REFERENCE.md#tell-an-agent-to-stop), when its hooks are set up.

A task can ask you something. You answer it on the page of the task, and the agent that waits
for it goes on:

```sh
senpai task set 4 --status waiting --waits me --note "The bank closes its old form on Monday" \
  --choice "Back to the card" --choice "Shop credit" --why "No new screen" --due "2026-12-28 17:00"
senpai task wait 4      # blocks until you answered, then prints the answer
```

The first choice is what the agent recommends. You can also answer in your own words. Tasks with a
deadline come first in **For you**. senpai starts no agent: when none waits, the page shows the
words to give to one. You can change an answer until an agent read it. It approves no review.

Without a config nothing is limited. To keep fewer things open, add rules to the global config:

```yaml
# ~/.config/senpai/config.yaml
work:
  max_active: 3
  close_questions:
    - What still runs, and who owns it?
```

- `max_active`: once this many works are active, `work new` and `work resume` are refused with a list of them.
  A work without a goal stops counting when all its tasks are done. An open task makes it count again,
  so that is refused too when there is no room.
- `close_questions`: `work close` needs one `--answer` for each, and the log of the work keeps them.
- The rules, tasks and logs stay on your computer, outside your repositories.

## What still runs

**Running** on that page shows the agents and services that run in your projects,
with their memory, on macOS. Docker containers and iOS simulators are in the same table. It marks a
service whose terminal is closed, an agent session that is quiet for 3 days, and a container or
simulator that is on for a day. **Stop** asks a program to end, after you confirm it. senpai looks
only while you have the page open, and never stops an agent session that runs on your Mac.
See [REFERENCE.md](REFERENCE.md#the-programs-that-run-now).

## An address to bookmark

On macOS, `senpai address` gives the page one address that stays the same:

```sh
senpai address          # sets up http://senpai.localhost:7367/
senpai open             # signs your browser in, once
```

- The system starts the service when you open the address, also after a restart of the computer.
  Ten minutes after the last use it stops again, and nothing runs.
- Only this computer can open it, and only a browser that you signed in sees your work.
- `senpai address --remove` takes everything back and signs every browser out.

## Your work on your phone

A phone can show your work, the waiting reviews and the running programs through
[Tailscale](https://tailscale.com), your own private network. You can also decide a review, answer
a question or a task, park or end a work, and stop or keep a program there. The page opens only with Face ID, your
fingerprint or the passcode of the phone.

1. Turn Tailscale on, on the computer and on the phone, and turn on
   [HTTPS certificates](https://tailscale.com/kb/1153/enabling-https) for your network. The
   certificate puts the Tailscale name of the computer in a public log, so choose that name first.
2. Run `senpai address` once and sign your browser in with `senpai open`. Then click **Add a phone**
   under **Phones**. The first time, **Turn on** runs `tailscale serve` for port 443 of that name.
   When another page has port 443, senpai leaves it alone and offers another port. The page stays on
   its port until `senpai phone remove --all`.
3. Point the camera of the phone at the QR code, which holds only the address. Add the page to the
   Home Screen, open it from there and turn on Face ID. A phone without Face ID, a fingerprint or a
   passcode cannot open senpai.
4. The phone and the computer show the same number. Click **Allow** on the computer.

- A phone can ask only while the card of **Add a phone** is open, for at most 10 minutes. Until you
  click **Allow**, it learns nothing about your work. When two phones ask, click **Allow** beside the
  number that your phone shows, and the other one is refused.
- `senpai phone add` in a terminal does the same setup and prints a code, for a computer without a
  screen. Type it on the phone after **I have a code**. It works once, for 5 minutes, and ends after 5
  wrong ones. Then turn on Face ID at once.
- The phone asks for your face or finger each time that you open the page, and again after 5 minutes
  away from it. While you read it stays open. Until you confirm, your computer sends the phone nothing
  of your work. An iPhone that ends the page in the background asks sooner.
- The phone asks again for each action. That signature is for one review, task, work or
  program and for exactly what you send, it works once, and it ends after 2 minutes. Your computer
  still compares the diff with the one that you saw, as it does for each approval.
- When a phone lost its passkey, or cannot open senpai, disconnect it under **Phones** and add it again.
  **Phones** shows which ones cannot open it.
- senpai covers the page when you leave it, but the picture in the list of open apps can still show
  what was on it.
- Each phone has a key of its own. `senpai phone remove NAME`, or **Disconnect** under **Phones** on
  the page of the computer, ends it at once. `senpai phone remove --all` also takes the setup back.
- A page on another port of the same computer name receives the phone's cookie, but opens nothing
  with it.
- The computer must be awake.
- Only the system holds the port for phones, which is the port of the address plus one. When
  senpai cannot be sure of that, it signs every phone out. It cannot notice a program of this
  computer that takes the port while the address is down and gives it back before the address
  returns. A program with your own user can read your work files anyway.

## Guided Diff

When the agent supplies a guide, the review opens on it. You see the parts of the change as boxes, the
order of the steps, the cases you can try and the reasons. Click a part to read what it does beside its
code; senpai checks that these lines are really in the change. **All code** has the complete diff.

A guide can also be in the older format. Then the review opens on the diff, and **Guided** has:

- **Mermaid diagrams** explain a changed flow, call sequence, or state transition.
  Use **Play** or **Step** when the guide includes a highlighted path.
- **Before-and-after screenshots** compare the same UI interaction side by side.
  Choose **Enlarge comparison** for a closer look. The agent supplies the local
  captures; senpai does not take screenshots automatically.

Both are optional. The real diff, line comments, and approval checks are the
same in every tab.

## Review a document

```sh
senpai review-doc --criterion "Check this plan before implementation" --doc "$PWD/plan.md"
```

Read the rendered Markdown and leave comments anchored to source lines.
Use `senpai verify-doc` to check the approval before relying on it.

## Reference

The [technical reference](https://github.com/nyelonong/senpai/blob/main/REFERENCE.md)
covers install options, review scope, guide examples, the inbox, Rex and Tern,
and recovery. See [GitHub Releases](https://github.com/nyelonong/senpai/releases)
for downloads and release notes.

Code: [MIT](LICENSE). Third-party terms: [NOTICE](NOTICE). The film and its
assets have [separate credits and terms](https://github.com/nyelonong/senpai/blob/main/REFERENCE.md#license-and-assets).
