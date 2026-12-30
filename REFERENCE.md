# Senpai technical reference

Start with the [README](README.md) for installation and your first review.

[Review](#review) · [Checks](#checks-before-a-commit) · [Guided Diff](#guided-diff) · [Document reviews](#document-reviews) · [Recovery](#delegated-launch-and-recovery) · [Questions](#questions-in-an-open-review) · [Phone](#add-your-phone) · [Inbox](#inbox) · [Rex](#rex) · [Tern](#tern) · [Privacy](#privacy-and-trust)

## Install options

The [installer](install.sh) puts `senpai` in `~/.local/bin` and checks the package's SHA-256
checksum. It has builds for macOS and Linux on ARM64 and x86_64. Run it again to update, and check
the result with `senpai --version`. senpai needs Git and a local browser, not Node or Python.

Set `SENPAI_INSTALL_DIR` to change the prebuilt binary's installation directory
or `SENPAI_VERSION` to select a release tag, such as `v0.10.0`.

With Rust:

```sh
cargo install --git https://github.com/nyelonong/senpai
cargo install --path .  # from a clone; rerun after pulling updates
```

Cargo installs the binary in `~/.cargo/bin` by default.

## Review

To start a review yourself, run this in a Git repository with uncommitted changes:

```sh
senpai review --criterion "Check this change and its tests" --repo "$(pwd -P)"
```

With every option that an agent uses:

```sh
SENPAI=/absolute/path/to/senpai   # e.g. ~/.local/bin/senpai or ~/.cargo/bin/senpai, expanded
TARGET="$(cd /path/to/your/git-repository && pwd -P)"

"$SENPAI" review \
  --criterion "The approved change and its tests are correct" \
  --repo "$TARGET" --paths src/example.py,tests/test_example.py \
  --recovery-dir /absolute/private/new-review
```

| Input | Rule |
| --- | --- |
| Client | **Trusted harness's absolute path**, never a script supplied by the target |
| Criterion / paths | Replace with your approved unit; paths are repo-relative, directories include descendants |
| Whole change | Omit `--paths` only when **everything** belongs to the unit; repeat `--repo` for multiple roots |
| Part of a file | Stage that part, then pass `--staged FILE`, alone or beside `--paths`; one `--repo` and the bundled HTML reviewer only |
| Branch range | `--base REF` reviews everything since the merge base with `REF` (committed and uncommitted, like a pull request); add `--head REF` to review a commit range and ignore the working tree. Single `--repo` only; pass the same flags to `verify`, `status` and `consume` |
| Pull request | `--pr N` (or a PR URL) reviews a GitHub pull request's commits, read with `gh`; the page shows its title, description and commits. Both commits must already be fetched (`git fetch origin pull/N/head`); senpai never fetches or writes to GitHub. A push to the PR stops `verify` passing |
| Pending review | Actual diff opens in the browser; client blocks. Add line-anchored comments; no edits or competing reviews in the same ledger context |

| Decision | Next step |
| --- | --- |
| **Approve** | Verify the captured state before staging |
| **Request changes** | Correct, check, review again |
| `return-to-planning`, only from another reviewer | Stop; revisit scope/plan |
| **Cancelled** | Stop |

## Delegated launch and recovery

Invoke the canonical client in the native gate subagent's foreground command, or in a background
command of a runtime that wakes the agent when it ends. Only the second lets the agent answer
[questions](#questions-in-an-open-review).
Do not generate launch scripts, PID files, shell redirection or detached commands.
The native async run supplies ownership, waiting and cancellation; optional
child-side progress messaging is not required. Set native run/tool deadlines
longer than the client timeout (default 3600 seconds) plus preparation time.

`--recovery-dir` works with both `review` and `review-doc`. It is optional for
manual callers and required by the delegated workflow. Supply a new or empty
private directory outside the reviewed inputs; the client creates it with mode
0700 and artifacts with mode 0600. Existing nonempty directories are refused.

| Artifact | Meaning |
| --- | --- |
| `request.json` | Exact canonical request, criterion, scope and review ID |
| `process.json` | Client/reviewer PIDs and reviewer argv; diagnostic ownership evidence, not permission to blindly kill a reused PID |
| `state.json` | `starting`, `reviewing`, `finished`, or `error`; finished state includes decision/exit code |
| `stderr.log` | Live reviewer diagnostics, including the browser URL |
| `browser-url.txt` | HTML page URL while waiting; withdrawn on normal completion |
| `result.json` | Validated decision after ledger recording; approval also requires unchanged reviewed inputs |
| `answer-key.json` | A random key that lets `senpai answer` answer questions of this review, and nothing else. Only with the HTML reviewer and the inbox |

Reviewer stderr is forwarded immediately, independently of stdout's single
validated result line. An open native tool while the client is `reviewing` is
normally waiting for a human, not a launch failure. Exit 0 means approve; exit 1
with a decision means human non-approval; exit 2 means an error. Missing result or
an error never grants approval. Inspect native state and saved artifacts before
relaunching; recovery does not replace `verify`/`verify-doc` or `consume`.

## Questions in an open review

A person can ask about a line, a box, a section or the whole change without a decision, and the answer
comes at the same place. **Add comment** goes with the decision, **Ask now** goes to the agent at once.

```sh
"$SENPAI" answer --recovery-dir /absolute/private/path
"$SENPAI" answer --recovery-dir /absolute/private/path --question 1 --text "They stay held." [--change TEXT]
```

The command waits without a poll and prints one JSON line:

```json
{"version": "1", "review_id": "…", "code_changed": false,
 "question": {"number": 1, "text": "…", "about": {"scope": "line", "path": "…", "start_line": 25, "…": "…"}, "before": [], "given_before": false}}
```

`about` has the form of a comment target, `{"scope": "part", "id", "name"}`, `{"scope": "section", "name"}` or `{"scope": "review"}`.

| Exit | Meaning |
| --- | --- |
| `0` | A question. Answer it with `--question N` |
| `1` | The review is over: `{"question": null, "ended": true}` |
| `2` | An error, such as another `senpai answer` that waits already, or a different second answer to one question |

- The page offers questions after this command connected once. Older clients, `SENPAI_INBOX=0`, a custom reviewer and a
  review without `--recovery-dir` take none, and the page says so.
- The agent gets one question at a time, the oldest first. It counts as delivered only after the command
  printed it; a command that was killed before leaves it for the next one. `answer` without `--question` gives an unanswered question again.
- After 5 minutes without an answer the page says that it cannot see if the agent still works. The person can take
  the question back or make it a comment. The command ends with the agent that started it.
- A question or an answer never writes a decision, a result or the ledger. **Approve** asks first while a question is open.
  **Request changes** sends open questions as comments. A proposed `--change` becomes a comment only when the person accepts it.
- Each `answer` compares the reviewed files with the review. When they changed, the page says so and turns
  **Approve** off. The check of the client after the decision stays as it is.
- Questions and answers stay only in the memory of `senpai serve`. A page that you look at after the end still shows
  them, for at most the last 50 reviews or 4 MB of them, until the service stops.

## Guided Diff

A guide has one of three formats. [Version 3](#guide-version-3) opens on one sentence and one diagram, and a
click on a box shows its code. [Version 2](#guide-version-2) opens on sections whose parts are
linked to lines of the change. Both have **All code** as the last tab. With version 1, or without a guide,
**Diff** is the default and **Guided** shows an overview, before/after cards,
optional flow labels, a diagram, UI screenshots, and explained chapters beside
the same real diffs. Comments, drafts, layout controls and approval checks are
shared. Chapter checkboxes track reading for this page session, not approval.

Guides are best-effort and written by the calling agent itself from the diff it
has already inspected; there is no separate preparation step or deadline. If a
guide fails preflight, the agent corrects it once, then skips it and opens the
complete actual diff without a guide, reporting why.

No model/network call is made by this harness. Store the guide outside reviewed
repositories and client recovery artifacts. Obtain the fingerprint using the
**same repo/path scope**:

```sh
"$SENPAI" status --repo "$TARGET" --paths src/example.py,tests/test_example.py
# Exit 1 is normal when no approval exists; read the fingerprint in its JSON output.
"$SENPAI" preflight \
  --criterion "The approved change and its tests are correct" \
  --repo "$TARGET" --paths src/example.py,tests/test_example.py \
  --guide /absolute/private/path/guide.json
"$SENPAI" review \
  --criterion "The approved change and its tests are correct" \
  --repo "$TARGET" --paths src/example.py,tests/test_example.py \
  --guide /absolute/private/path/guide.json
```

`preflight` returns 0 only for valid scope/guide inputs whose [checks](#checks-before-a-commit)
pass; it opens no browser and does not change any approval ledger. Duplicate, stale or out-of-scope guide
references fail. The best-effort runtime workflow skips a guide that still fails
after one correction and preflights the unchanged base request without one; it
does not weaken validation or retry a failed review. Manually supplied `--guide` requests still fail strictly.

In the Guided tab, **Play** or **Step** walks a diagram that has a highlighted path, and
**Enlarge comparison** shows the screenshots larger.

### Guide version 1

Replace the fingerprint and repository root:

```json
{
  "version": 1,
  "fingerprint": "<64-character scoped fingerprint from status>",
  "summary": "What this change achieves",
  "before": "The previous behavior",
  "after": "The new behavior",
  "flow": {"before": ["Input", "Old path"], "after": ["Input", "New path", "Result"]},
  "chapters": [
    {
      "title": "Core change",
      "summary": "Why these files belong together and what to inspect",
      "files": [{"repository": "/absolute/repository/root", "path": "src/example.py"}],
      "steps": [
        {
          "title": "load_config",
          "note": "Reads the file once and caches it",
          "repository": "/absolute/repository/root",
          "path": "src/example.py",
          "lines": [12, 40]
        }
      ]
    }
  ]
}
```

- `steps` is optional and splits a chapter into small boxes, one per function or
  region: a title (80 characters), a one-line note (300), one of the chapter's
  files and `[start, end]` after-side line numbers (before-side for a deleted
  file), at most 10,000,000. Each changed line shows under the first step whose
  range holds it, so one hunk can be split between steps; context lines follow
  the nearest changed line. Changed lines outside every step, and chapter files
  no step names, show as **Other lines**. 1–64 steps.
- `flow`, `diagram`, `ui`, and chapter `steps` are optional. Total serialized size is
  at most 48 KiB, for every version. Text fields allow 8,000 characters, titles/flow labels 200;
  at most 128 chapters and 1–20 flow labels per side. Each chapter has at least one file.
- File references use canonical repository roots and current diff paths (rename
  destinations), never old paths. Unknown or duplicate references fail locally;
  unassigned scoped files appear under **Other changes**.
- Explanations are labeled **Agent-authored**, not verified behavior. A stale
  fingerprint fails; regenerate after code or scope changes. Narration is captured
  once and is advisory, not part of the existing code-approval fingerprint/ledger.
- Without a guide, Guided offers explicitly labeled directory groups, not invented
  behavior explanations. All existing guide-free callers continue working.
- `--guide` and `--json` cannot be combined; complete JSON review requests may carry
  an inline `guide` object. Guide-bearing reviews require the bundled `html` backend;
  other backends fail explicitly rather than silently ignoring it.
- Guides apply to diff reviews only.

### Guide version 2

The agent sends data and senpai draws it. Replace the fingerprint and the repository root:

```json
{
  "version": 2,
  "fingerprint": "<fingerprint from status>",
  "title": "A cup costs 14",
  "summary": "The price is new, and a negative order now fails.",
  "parts": [
    {"id": "order", "name": "Order", "kind": "same", "note": "The number of cups that somebody asks for."},
    {
      "id": "total", "name": "Total", "kind": "changed", "note": "Works out the price of one order.",
      "code": [{"repository": "/absolute/repo/root", "path": "src/example.py", "lines": [3, 6], "starts": "def total("}],
      "says": [
        {"text": "An order below zero stops here.", "lines": [4, 5], "starts": "if cups < 0"},
        {"text": "Every other order pays 14 per cup.", "lines": [6, 6], "starts": "return cups"}
      ]
    }
  ],
  "sections": [
    {
      "kind": "map", "name": "Overview", "title": "What changed", "summary": "One function decides the price.",
      "boxes": ["order", "total"], "arrows": [{"from": "order", "to": "total"}]
    },
    {
      "kind": "cases", "name": "Try it", "title": "Which orders pass?", "summary": "One question decides.",
      "gates": ["total"],
      "cases": [
        {"name": "2 cups", "shows": "28"},
        {"name": "-1 cups", "stops_at": "total", "shows": "ValueError", "note": "Nobody pays."}
      ]
    }
  ]
}
```

| Field | Content |
| --- | --- |
| `version`, `fingerprint` | Integer `2`, and the scoped fingerprint from `status` |
| `title`, `summary` | At most 100 and 600 characters |
| `parts` | 1–40 parts. Each one must be in a section |
| `sections` | 1–8 sections, one tab each |
| `chapters` | Optional, as in version 1. They group the files in All code |
| `ui` | Optional [screenshots](#before-and-after-ui-screenshots). The first section shows them |

A part has:

- `id`: 1–40 lowercase letters, digits, `-` or `_`, starting with a letter.
- `name` (60 characters), `note` (600) and `kind`: `new`, `changed`, `same` or `removed`.
- `code`, optional: at most 4 snippets with `repository`, `path`, `lines` as `[start, end]` (at most 60
  lines) and `starts`. `side` is `after` unless you write `before`.
- `says`, optional: at most 10 sentences with `text` (300), `lines` inside a snippet, `starts`, and
  `code`, the index of the snippet, which is 0 when left out.

`starts` is the beginning of the first line. senpai compares it with the change, without the spaces around it. If it
differs, the guide is refused, and the message names the right line when only one line starts like that.
The after side has every line of the file when the page can highlight it; otherwise, and on the before
side, only the lines that the diff shows can be named.

Every section has `kind`, `name` (the tab, 24 characters), `title` (100) and `summary` (300), and:

| `kind` | Fields |
| --- | --- |
| `map` | `boxes`: 1–12 part ids. `arrows`, optional: at most 24 `{"from", "to"}` between two boxes |
| `sequence` | `actors`: 2–4 names (24). `steps`: 1–12 `{"from", "to", "text", "part"}`, with a `text` of 40 characters |
| `cases` | `gates`: 1–8 part ids in order. `cases`: 1–8 `{"name", "shows"}` with 40 and 200 characters, plus optional `stops_at` (a gate) and `note` (300) |
| `reasons` | `reasons`: 1–8 `{"part", "instead", "source"}`; `source` is `commit`, `code`, `person` or `guess`. `knobs`, optional: at most 10 `{"part", "name", "value"}` |

senpai places the boxes of a map itself, from the arrows, with at most three in a row. **Before** hides the
new parts and **After** the removed ones. A line of a snippet that is in the diff takes a comment, the
same one as in All code. The arrow keys ← and → move between the tabs.

### Guide version 3

One sentence, one diagram, and the code behind each box. `skills/senpai/SKILL.md` has a complete example.

| Field | Content |
| --- | --- |
| `version`, `fingerprint` | Integer `3`, and the scoped fingerprint from `status` |
| `title`, `story` | At most 100 and 160 characters |
| `boxes` | 1–7 boxes |
| `arrows` | Optional: at most 12 `{"from", "to"}` between two boxes, with an optional `text` (60) |
| `decide`, `existing` | Optional: the question for the reviewer, and what stays the same for old code (200 each) |
| `language` | `en` (when left out) or `id`: the words that senpai adds to the guide |
| `chapters` | Optional, as in version 1. They replace the groups of All code |
| `ui` | Optional [screenshots](#before-and-after-ui-screenshots), below the code of the open box |

A box has an `id` as in version 2, a `text` (60) and:

- `kind`: `step` (when left out), `question` (a diamond) or `missing` (dashed, not built yet, and without code).
- `code`, optional: at most 3 snippets of at most 12 lines, with `repository`, `path`, `lines`, `starts` and `side` as
  in version 2. Each one needs a `text` (200). `mark`, optional, is `[start, end]` inside `lines` and lights these lines.

senpai writes the Mermaid source itself, so a label is always plain text. The diagram runs from left to right, and
from top to bottom on a phone or when it is too wide to read. The frame that draws it can tell the page only which
box was clicked. When the diagram cannot be drawn, the boxes with code become buttons. A line of a snippet that is in
the diff takes a comment.

**Story** lists each file that existed before and that no box names, with the tests in a folded list. **All code** has one group for
each box with code, then **Other changes**, then **Tests and test data**. A file is in the group of the first box that
names it. senpai knows a test by its folder, such as `tests` or `testdata`, or by its name, such as `test_*` or `*.spec.*`.
A file that moved into such a folder counts as code.

**Story** shows only the title and the repository above the tabs, and a check of the agent that did not run or is out
of date. The criterion, the Review brief and the pull request are above **All code**.

### Mermaid diagrams

A version 1 guide can include one Mermaid `diagram`. Use the simplest visual that answers
an actual review question; existing `flow` labels are enough for small linear changes.
`source` is at most 8 KiB and starts with the corresponding Mermaid type, without
configuration directives. The isolated local renderer falls back to the real diff
if it cannot draw the diagram. Supported pairings:

| `kind` | Mermaid type |
| --- | --- |
| `flowchart`, `data-flow`, `components`, `swimlane`, `trust-boundary` | `flowchart` or `graph` |
| `sequence`, `concurrency` | `sequenceDiagram` |
| `state-machine` | `stateDiagram` or `stateDiagram-v2` |
| `erd` | `erDiagram` |
| `rollout` | `timeline` |

Example `diagram` field (only flowcharts accept optional `traces`):

```json
{
  "kind": "flowchart",
  "title": "Which imports are blocked?",
  "source": "flowchart LR\n select[Select CSV] --> validate{Rows valid?}\n validate -->|No| block[Show row error]",
  "traces": [{"label": "Invalid row", "nodes": ["select", "validate", "block"]}]
}
```

### Before-and-after UI screenshots

For a user-visible UI change, add a guide field such as
`"ui": {"scenario": "Open the CSV preview with an invalid second row"}`. Supply
screenshots yourself; senpai does not capture them. Pass
`--ui-screenshots /absolute/private/directory` with `--guide` to both `preflight`
and `review`. Create the directory with `mktemp -d` outside the reviewed inputs,
and place matching local `before.png` and `after.png` in it. If no baseline can
run, add `before_unavailable` with a reason and supply only `after.png`. For more
than one scenario, make `ui` a list of 1 to 8 such objects and number the files
from 1 in list order: `1-before.png`, `1-after.png`, `2-before.png` and so on; the
Guided tab, the first section of a version 2 guide, or the Story of a version 3 guide shows one comparison per scenario. Screenshots must be static PNGs of at
most 2 MiB each and 16 MiB in all, up to 4096 px per side and 8 million pixels,
with equal dimensions for a pair. Use the same synthetic or redacted
fixture data, viewport and interaction. The client checks the format and bounds;
the browser decodes the images.

Only the current local review page can load the captured attachments. Their bytes
stay out of the request and recovery records, and neither a screenshot nor a diagram
changes what the approval covers. They are guidance, not proof of the behavior.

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
  (requires Git 2.54 or later). See [which folders it checks](#verify-and-commit).
  `senpai commit` itself always requires a review.
- For a `--staged` file, the working tree can hold more than the commit. A check that
  needs the exact text reads it with `git show :FILE`.

## What the agent checked

An agent can check its own work before you read it, for example for bugs or for needless
comments. `agent_checks` in the global config, or `senpai.agent_checks` in a `.workbench.yaml`,
lists the checks that the review page expects. The lists of all levels add up, the global one
first. Without a list the page stays as it is, and `checked` refuses to record.

```yaml
# ~/.config/senpai/config.yaml, or under `senpai:` in a .workbench.yaml
agent_checks: [comments, bugs]
```

```sh
"$SENPAI" checked --check bugs --result "OK with 1 note" --repo "$TARGET" --paths src/example.py
```

| State on the page | Meaning |
| --- | --- |
| Checked | every file is as it was at the check |
| Changed since | the named files changed after the check, or it did not cover them |
| Not run | no check is recorded for this work |

This is what the agent reports, not proof. It refuses nothing and approves nothing.

- Run it right after the check, with the scope that the check covered: `--paths`, `--staged`,
  `--base`, `--head` and `--pr` mean the same as for `review`. A review with another kind of scope,
  such as a pull request after a check of uncommitted work, can show unchanged files as changed.
- senpai keeps the content hash of each changed file. A later check with the same name replaces
  only the files in its scope, and the page shows each result that still speaks for a file.
- Once a file is committed, the check no longer counts for later work on it. senpai forgets a
  check after 30 days.
- senpai does not look into a submodule or another repository inside, so it always shows as changed.
- The record is `senpai-checked.json` in the Git folder of the checkout, so each worktree has its own.
  When it is damaged, the checks count as not run.
- It is not part of the fingerprint, the ledger or the result.

## Verify and commit

```text
review → approve → senpai commit
                   ↑
          changed state? review again
```

```sh
"$SENPAI" commit --repo "$TARGET" --message "Describe the verified change"
```

`commit` takes the scope from the approval. It stages the reviewed files and runs
`git commit` in every approved repository, with your hooks, your signing and an open merge
as usual. If a Git hook fails before the first commit, the index and the approval stay as
they were. `verify` and `consume` remain for range and pull request reviews.

### What the approval covers

- **Content.** The fingerprint names the tree that Git will store and the parents of the commit.
  The page takes its diff from that tree, also for a new file that a Git filter changes. It sends the
  fingerprint back with the decision, and the client refuses an approval of other content.
- **The last check.** Git asks senpai when the commit exists and the branch is locked, but has not
  moved. Another tree or parent, a `revoke` or a new review stops the commit there. So a hook
  that changes a staged file commits nothing: review the changed file, then commit again.
- **One commit.** The last check writes `consumed` with the id of the commit before the branch moves.
  Two commands at once, a kill or an undone commit never give a second commit. When a kill
  comes before Git finishes, the next `senpai commit` says so: review again, then commit.
- **`revoke`.** After the last check its `reason` says that it is too late, and names the commit.
- **No commit possible.** When Git cannot store the files as they are, `preflight` and `review` say why and no page opens.
- **The same commit as Git makes.** senpai stages what `git status` lists as changed on the disk, and leaves the rest of
  the index alone. So a file that a sparse checkout leaves out stays in the commit as it is in the index. When Git
  hides a change, as for a file with the `skip-worktree` or `assume-unchanged` flag, that change is not on the page and
  not in the commit.
- **Each row is in the commit.** `preflight` and `review` compare the rows with the tree that Git will store. When they
  do not agree, no page opens and the message names the file.
- **Accents.** A Mac and Linux can spell the same accent as one letter or as two. senpai keeps the name as Git tracks it, and
  on a Mac `--paths` and `--staged` find it in both spellings.
- **Conflicts.** `preflight` and `review` refuse a repository with merge conflicts, also outside `--paths`: resolve the
  file, run `git add` for it, then review. A review of a part of an open merge is refused too: review without `--paths`.
- **Nothing to store.** When a repository has changed files and Git would store what the last commit has already,
  `preflight` and `review` say so and no page opens. `commits` in the result is empty only when the page listed no file.
- **A submodule beside its repository.** Name the submodule first. The repository then gets the commit that
  senpai just made from the approved files of the submodule. With the repository first, `commit` stops with an
  error before it commits anything.
- **An older approval.** An approval of uncommitted changes from senpai 0.7.0 or older needs a new review.

What remains open:

- A program that runs as you can change `.git`, the ledger or the senpai program itself, or commit with
  `--no-verify`; senpai finds a changed commit at best afterwards.
- The approval trusts the service and the browser to show what the page process sent.
- The page does not say that a merge is open, and a submodule shows only its commit. When the merge keeps your files,
  the page lists no file, and your approval still makes the merge commit.
- When a commit fails, senpai puts the index back. What another program staged during that commit is then no
  longer staged.
- A Git filter that stores the same file differently each time needs a `git add` for that file before the review.
- A repository inside the reviewed one, which Git does not track, is on the page but not in the commit.
- Reviews of a range or a pull request have no last check, because senpai does not make their commit.

`preflight` and `review` of uncommitted changes run the checks before the page opens.
Before it stages anything, `commit` runs them again: the checks of the global config and
of every `.workbench.yaml` (`senpai.checks`) or `senpai.yaml` (`commit.checks`) above the repository; see [Checks before a commit](#checks-before-a-commit).
A failed check keeps the review closed; in `commit` it commits nothing and keeps the approval. The global config is the file
in `SENPAI_CONFIG`, else `$XDG_CONFIG_HOME/senpai/config.yaml`, else
`~/.config/senpai/config.yaml`.

To refuse every other commit in trusted folders that set `require_review: true` (or
globally when the global config sets `guard.require_review: true`), use Git 2.54 or
later and run:

```sh
"$SENPAI" install          # write managed Git hook includes and install the agent skill
"$SENPAI" install --check  # report missing, stale or foreign hooks and skill without writing
"$SENPAI" install --remove # remove senpai-managed hook includes and skill
```

`--agents` adds [the hooks in the settings of your agents](#hooks-for-the-agents) to each of the three.

`senpai install` checks each listed `trusted_roots` folder directly (and the global config),
so `require_review: true` must live in a listed `trusted_roots` folder rather than an
unlisted subfolder. It keeps `~/.gitconfig` untouched and writes `senpai.inc` and
`senpai-gate.inc` beside `$XDG_CONFIG_HOME/git/config` (or `$GIT_CONFIG_GLOBAL`), adding
`include.path = senpai.inc`. Corrupt configs fail closed without dropping existing
hooks, and foreign files are preserved.

The gate lets a cherry-pick, a revert, a rebase and a message-only amend pass.
`git commit --no-verify` skips it, as it skips every pre-commit hook.

- **Stop on failure.** A refused commit is a real difference from the approval.
- Changed state requires another review, never a waived fingerprint check.
- Local approval grants **no push, merge, deployment, recipient contact or publication authority**.
- Read-only work needs no gate.

## Ask before a command

An agent can ask you before it runs a command that others notice, such as a push. List these commands for a folder:

```yaml
# ~/work/shop/.workbench.yaml
senpai:
  ask_before:
    - git push
    - gh pr merge
    - kubectl apply
```

Then run `senpai install --agents` once. Before each command of an agent, its hook calls `senpai guard`, which
asks you when the command holds the words of a listed one, one after the other. Options may stand between them. It asks about `git push`,
`git -C api push`, `kubectl -n shop apply`, `if true; then git push; fi`, `bash -c "git push"` and
`$(git push)`. It also asks when a command only mentions the words, such as `echo git push`.

- An entry is words, not a pattern: `make deploy-*` and `psql|mysql` find nothing. An option in an entry
  counts only as you wrote it: `git push --force` does not find `git push -f`.
- The list counts for the folder of the file and all folders in it. Every `.workbench.yaml` above a folder
  applies, up to your home folder, a folder without a list stays as it is, and a nearer one cannot take a command off the list. The folder needs no
  `trusted_roots` entry for the list, but the other commands of senpai, such as `senpai commit`, refuse a folder
  with a `senpai:` section until it has one.
- The folder is the one in which the command runs, and each one that the command names: `cd X`, `git -C X`,
  `--git-dir`, `--work-tree`, or the path of a script or a file.
- **What passes without a question**: a command inside a script file or a Makefile, an alias, another program that
  does the same (`git-push`), another word between the words (`make clean deploy` for `make deploy`), a word or a folder
  that comes from a variable (`$HOME` is known) or from braces (`cd {shop,blog}/api`), `make -C` with its options in one
  word (`make -kC ../shop`), a text that is encoded or put together from parts, a pattern
  such as `gi? push`, a redirect between the words, a folder that `cd` finds through `CDPATH`, `cd` without
  a folder, `cd -`, a folder written as a pattern (`cd ../sh*p`), a repository that is named without its folder
  (`gh pr merge 3 -R ada/shop`), a folder with a
  space in its name after a stray quote (`# it's`), and a copy or a worktree of the
  repository in a folder without the list. A tool of an agent that is not its shell is not checked. This guard
  stops a mistake; an agent that wants to pass it can.
- When a settings file above the folder cannot be read, the hook asks before **every** command there and names
  the file. It also asks when it cannot read the event, when it needs more than 5 seconds, and when the
  senpai program is missing or broken.
- In a Pi session without a screen for the question, the command is refused.
- An older senpai refuses a `.workbench.yaml` that has `ask_before`, so install this version first.

## Lint

```sh
senpai lint go [--base REF]
senpai lint comments [--with-doc] [--base REF]
senpai lint docs [--hook] [FILE ...]
```

`senpai lint` exits with 0 when it finds nothing, 1 with findings on stdout, and 2 on an error.
`go` passes on the output and the exit code of golangci-lint. New is what changed since the merge base with `REF`
(default: `origin/main`), committed or not. No other command of senpai runs a lint by itself;
call it, for example, from a script in [`checks`](#checks-before-a-commit).

```yaml
# ~/.config/senpai/config.yaml
lint:
  doc_tools: [shop]
```

```yaml
# ~/work/shop/.workbench.yaml
senpai:
  lint:
    go_config: bin/go.golangci.yml
```

- `go` needs golangci-lint on `PATH`. It uses the config of the repository. A repository without one gets
  the `go_config` of the nearest `.workbench.yaml`, which starts at the folder of that file. No other golangci-lint
  run reads that one, so `make lint` stays the same as in CI. Each checkout gets its own cache in its Git folder,
  because a cached finding names the checkout that first had it; `GOLANGCI_LINT_CACHE` wins.
- `comments` also reads files that Git does not track yet. It skips licenses, links, directives such as
  `nolint` and `eslint-disable`, and Go doc of exported names. `--with-doc` lists that Go doc too.
- `docs` reads `~/.claude/CLAUDE.md`, `CLAUDE.md` and `AGENTS.md`, or each `FILE`, and the files that they import.
  It asks senpai and the tools in `doc_tools` for the `--help` of each command that a document names, so list
  only tools for which `--help` changes nothing.
- In a document, write an argument as a placeholder, such as `<work>`. `docs` takes a plain word for a subcommand.
- `docs --hook` is for the start of a session. It prints the findings for the agent and exits with 0; an
  error exits with 1, because Claude Code takes 2 as a reason to stop.
- `doc_tools` is only for the global config. An older senpai refuses a config with these keys, so install this
  version first.

## Document reviews

```sh
"$SENPAI" review-doc \
  --criterion "This technical plan settles the outcome, material design and executable tasks" \
  --doc /absolute/path/to/technical-plan.md
"$SENPAI" verify-doc --doc /absolute/path/to/technical-plan.md
"$SENPAI" consume-doc --doc /absolute/path/to/technical-plan.md
```

- Rendered headings/tables/code and outline; comments retain source line ranges.
- Keep unchanged through verification and authorized use; consume **after** use.
- One technical-plan approval → bounded implementation; no separate specification stage.
- Private planning files belong in ignored `docs/`, not releases.

## Exit codes and reviewers

| Exit | Meaning |
| --- | --- |
| `0` | Approval, or successful commit/verify/consume |
| `1` | Non-approving decision or verification mismatch |
| `2` | Error |

- Successful result commands emit JSON; help/usage/errors retain their conventions.
- Failed reviewer, malformed result, timeout or mid-review edits grant **no approval**; inspect before retrying.

| Reviewer | Selection / requirement |
| --- | --- |
| **HTML** | Default; `TASK_REVIEW_REVIEWER=html`; loopback browser and bundled assets, no editor/CDN |
| Custom | `TASK_REVIEW_REVIEWER` command; trusted process: one JSON request argument → one JSON result line |

- A custom reviewer can add `fingerprint` to its result: the one that `senpai status` prints for the content that it
  showed. The client then refuses an approval of other content. Without it, as before, the client only
  knows that the files were the same before and after the review.

- Surface choice never relaxes protocol/fingerprint rules. Client/reviewer own timeout/parent-loss handling; runtime owns async waiting/wake-up/cancellation integration.

## Inbox

The built-in HTML reviewer sends every review to one local inbox. The first
review starts `senpai serve` in the background, and later reviews from any
agent session join the same list: **For you** on [the page](#the-page). The service
stops itself after 10 minutes with nothing waiting.

```sh
"$SENPAI" inbox                       # open the page on what waits for you; prints {"inbox": URL, "pending": N}
"$SENPAI" serve --stop                # stop the service; waiting reviews fail with exit 2
"$SENPAI" ask --question "Which port should the dev server use?" \
  --option 8080 --option 9090 --context /path/to/repo
```

- **Same contract.** `review` still blocks and returns the same JSON and exit codes. The client still fingerprints, rechecks and writes the ledger; the service only queues, shows and relays. If it dies or is stopped, the review fails with exit 2 and nothing is approved.
- **Withdrawal.** A client that ends early (interrupt, timeout, killed) withdraws its item. Closing a review tab does not: the item stays until you decide, within the usual `HTML_REVIEW_LIFETIME` and `HTML_REVIEW_IDLE` page limits.
- **Unsent comments.** The service keeps them in memory while the review waits, up to 256 KB, also a line comment that you still type, so they come back wherever you open the review again. Only the page that you opened last can change or decide the review. An older page is paused: you can still read it, and **Continue here** makes it the active one. The page says when your words are not saved, such as without a connection, above the limit or in a question that you did not ask yet. A decision waits until you add, ask or remove text that you still type. If another page wrote in the meantime, it shows them to copy. A draft never counts as a decision. At the [fixed address](#an-address-that-stays-the-same) the browser also keeps them, for 7 days.
- **Attention.** A new item opens the page in the browser, or shows a macOS notification when the page is already open. On another system an open page shows the item itself, and a hidden one gets a new tab. `HTML_REVIEW_NO_BROWSER=1` turns both off. Inside Rex it opens in a split instead (see below).
- **`ask`.** Prints `{"version": "1", "question_id": N, "option": …, "text": …}`. Exit 0 answered, 1 dismissed, 2 error or `TASK_REVIEW_TIMEOUT`. No ledger is written.
- **One-off page.** `SENPAI_INBOX=0` gives each review its own page and server, as before the inbox.
- **Files.** `~/Library/Application Support/senpai/` (mode 0700): `senpai.sock`, `serve.lock`, `serve.log`. `SENPAI_HOME` moves them; a Unix socket path must stay under 104 bytes. `SENPAI_SERVE_IDLE` sets the idle exit in seconds.
- **Updates.** After an update, an idle service from the old build restarts on the next request. One with items still waiting keeps running, and new requests fail until those items finish or you run `senpai serve --stop`.

## Work and tasks

`senpai work` and `senpai task` keep the tasks of each piece of work outside your
repositories, so an agent can update a status without a change in the code.

```sh
senpai work new "Checkout redesign" --repo ~/work/shop --label shop   # prints {"work": "checkout-redesign"}
export SENPAI_WORK=checkout-redesign                                  # or pass --work to each command
senpai task add "Pay button"                                          # prints {"work": "checkout-redesign", "task": 1}
senpai task set 1 --status waiting --waits "Alex" --note "The pull request is open"
senpai task sketch 1 sketch.md
senpai task attach 1 mockup.html after.png
senpai work log "The trial passed"
senpai task list
```

- A status is `todo`, `doing`, `waiting`, `blocked`, `later` or `done`. `waiting`
  needs `--waits`: a name, `me` for the person who reads the page, or `task 2`.
  `blocked` needs `--note` with the reason. A new status drops the old reason.
A task can ask the person something, with choices to click:

```sh
senpai task set 4 --status waiting --waits me --note "The bank closes its old form on Monday" \
  --choice "Back to the card" --choice "Shop credit" --why "No new screen" --due "2026-12-28 17:00"
senpai task wait 4      # blocks until the person answered, then prints the answer
```

senpai starts no agent: when none waits for the answer, the page shows the words to give to one.

- A name of more than 45 characters is saved with a warning on stderr, because the page lists each
  task on one line.
- `--due "2026-12-28 17:00"` is a day and a time of this computer. It stays until the task is done,
  and `--due none` takes it away. `task list --json` gives it in UTC.
- `--choice TEXT`, once for each, gives answers to pick for a task that waits for `me`. The first one
  is the recommended one, and `--why TEXT` says why. A single one is an action, such as `I restarted it`.
  Without any, the person writes the answer. New `--choice` options replace all the old ones, and
  a new status drops them.
- The files are in `work/<id>/` in the senpai folder (`SENPAI_HOME`; on macOS
  `~/Library/Application Support/senpai`): `work.yaml`, `tasks/<n>.yaml`,
  `tasks/<n>.question.json` with the deadline, the choices and the answer, `sketches/<n>.md`, `files/<n>/` and `log.jsonl`. The folder is private to you.
- The status and the sketch are separate files, because `review-doc` approves the
  exact bytes of a document.
- `work/` is a Git repository of its own with one commit for each change, so an
  old sketch stays readable with `git log -p`. It has no remote and ignores your
  Git configuration and hooks. Only read it with Git: a senpai command removes a
  Git lock that it finds there.
- Commands can run at the same time; each waits for the one before it.
- `work list` and `task list` take `--json`. Exit 2 means that the command refused
  or failed; when the message says that a change is saved, do not repeat it.
- `work new --goal TEXT` or `work set ID --goal TEXT` says when the work is finished.
  `work park ID --note TEXT` puts it aside, `work close ID --outcome done|dropped` ends it, and
  `work resume ID` makes it active again. `done` needs a work without open tasks, and
  `dropped` needs a `--note`. A closed work takes no changes. `log.jsonl` keeps each park, resume and
  close with its reason.
- [The page](#park-finish-and-drop-on-the-page) can do the same, with the same rules,
  but it never asks the closing questions.
- `work.close_questions` in the global config makes `work close` ask for one `--answer` each. The
  answers are in `log.jsonl`. It is refused in a `.workbench.yaml`, and without it nothing is asked:

  ```yaml
  # ~/.config/senpai/config.yaml
  work:
    close_questions:
      - What still runs, and who owns it?
  ```

- `work.yaml` can hold keys of your own. senpai keeps them, and refuses a change that it
  cannot make without touching them.
- An attachment can be up to 20 MiB, and its content stays in the history.

#### Wait for the answer to a task

`senpai task wait N [--work ID]` blocks until the person answers the task on the page, as `ask` does. It
prints `{"version": "1", "work": …, "task": N, "option": TEXT or null, "text": TEXT, "question":
{"name": …, "note": …, "choices": […]}}` with exit 0, and sets the task to `doing`. `question` is what the
person saw. `task list --json` keeps it with an answer that was read.

- Exit 2 means that there is no answer: the task does not wait for `me`, its question changed since the
  command started, its work closed, another
  agent read the answer first, or `TASK_REVIEW_TIMEOUT` seconds passed (3600; `0` waits without an end).
  After a timeout the question stays on the page, so run the command again.
- An answer that came before the command is printed at once. The same command prints it again
  while the task is `doing`, so an interrupted wait loses nothing.
- It needs no service and opens no page. The system wakes it when a file of the work changes, and when
  the program that started it ends. Before Linux 5.3 it sees that end only at the next change of a file.
- When a shell stands between the agent and the command, a wait can outlive its agent and read the answer. So
  the [session hook](#the-agents-that-run-now) names an answer that was read until the first `task set` after it.
- The first agent that reads an answer locks it. Until then the person can change it, and a `task set` that
  would ask something else, and a `work close`, are refused. `task list --json` shows only the time of such an answer.
- An answer counts for the question that the person saw. When its name, note or choices changed
  in the meantime, the page keeps the typed words and asks to read the question again. When another
  device answered first, it keeps your choice and words too, and names the other answer. Words that you did not send stay until you close the tab.
- An answer is no approval of a review: it writes no ledger, and `verify` does not see it.
- An older senpai still reads and changes the tasks, but does not know the deadline, the choices and the
  answer. When it changes the question, the choices and the answer to the old one do not count any more.

`senpai open` opens the page with your work and its tasks and prints
`{"url": URL}`. While that page is still open in a browser tab, it opens no second one
and says so. `HTML_REVIEW_NO_BROWSER=1` only prints the address.

### The page

One page shows everything, on a laptop and on a phone. Its parts are on the left, or at the bottom
of a small screen:

- **For you** lists the tasks of active works that wait for you and have a deadline, the nearest
  first, then the reviews and questions that an agent waits for, then the other tasks that wait for you, one
  line each with its age, under the name of their work. Tasks that you answered and no agent read yet
  are at the end, and do not count. On a wide screen the first one is open.
- **Works** lists every work. A work shows one line for each task. The tasks that wait for you, are
  blocked or are in progress are in view; each other state, **Done** too, is one row with its count
  that opens its tasks. A task that waits for you or is blocked also shows the first sentence of its
  reason or next step, and its age. A click on the title of the work shows its goal and
  the buttons to [park or end it](#park-finish-and-drop-on-the-page). A task shows
  its reason, next step, deadline, age, sketch and files. A task that waits for you
  [takes your answer](#wait-for-the-answer-to-a-task) there.
- The agents that run are one folded row below the list. An agent that needs you stays at the top.
- **Running** shows [the programs that run now](#the-programs-that-run-now).
- **Documents** lists [your Markdown files](#documents), from the folders that you choose there. On a
  phone it opens from **Jump to**, once there is a folder.
- **Pull requests** lists your open pull requests on GitHub and shows one with its checks, comments
  and diff. It is there after `gh auth login`, asks GitHub only when you open it, and changes nothing
  there. `SENPAI_GH` names another `gh`, or `none` to hide it. For an approval, use `senpai review --pr`.
- **Phones** shows [the phones that have access](#the-phones-that-have-access). It is there only at the
  fixed address. On a phone, open it with **Jump to**.
- **Jump to** finds a work, a task, a review or a question by its name, a task also by the words in
  its sketch, and [a document by the words in it](#documents).

A question is answered on the page. Then the next item opens on a wide screen, and on a phone you are
back at the list. An item that opened by itself takes no press for the first 0.7 seconds, so a double
click does not answer it too. A long task name shows only the part before its `: ` or ` (`, or else
ends with `…`; the whole name is in the detail and, with a mouse, on the row. A direct link to a task
in a folded state opens that state, and a row that you opened stays open while the page updates. Text that you did not send yet stays while the page is open. A review has a page of its own. At the [fixed address](#an-address-that-stays-the-same)
it opens in the same tab, and you are back at **For you** after the decision. At an address with a token
it opens in a new tab.

The page says **Approved** only after the command of your agent has checked once more that nothing
changed and has recorded the approval. **Changes requested** also waits for that record, but it still
counts when the code changed. When the command fails, the page stays open and says **Not approved** or
**Request failed**, with the reason. When no answer comes within 30 seconds, it says that your decision
is not confirmed. In both cases your comments stay on the page, with **Copy comments**. The page of a
review with `SENPAI_INBOX=0` is never confirmed, because it ends with the decision.

| Key | What it does |
| --- | --- |
| `⌘K` or `Ctrl+K` | Opens **Jump to**, also from a review at the fixed address |
| `↑` `↓` `Enter` `Esc` | Choose a result, open it, or close **Jump to** |

- In your work, the page changes only what you answer to a task, and the state of a work when you press its button. A visible page updates itself every 3 seconds, and a
  hidden one about every 15 seconds, or once a minute when the browser slows it down. A review at the
  fixed address updates the list beside it once a minute, and only on a wide screen.
- When the works cannot be read, the page still shows each waiting review and question, with the error.
- A sketch is **Approved** when the newest `review-doc` decision about that file
  approved exactly its current text. `consume-doc` does not end the label. The label
  is only information: `verify-doc` checks an approval.
- Each diagram is drawn in a sandboxed frame without a token, so a sketch cannot reach
  the inbox or change the label.
- Of a sketch longer than 60 lines, the page shows the diagrams first and folds the
  text.
- An attached Markdown file up to 1 MB opens on the page like a sketch, with its tables and diagrams.
  The page reads it when you open it and when you come back to the tab, not every 3 seconds. While
  the page shows an error in its place, it asks again every 30 seconds.
- Each attached file has an address that stays the same while the page has one, such as
  `http://senpai.localhost:7367/#shop-checkout/1/plan.md`: the id of the work, the number of the
  task and the name of the file.
- An attached Markdown file with text that looks like a key is not sent to a phone. senpai knows
  private key blocks and the tokens of common services; a key of another shape can pass. This does
  not check sketches, reviews and other attached files.
- An attached HTML or SVG file opens in a sandbox: its scripts run, but cannot
  fetch data or reach the inbox. It can load images, styles and scripts from other attached
  files, and nothing from the internet.
- While the page is open, the service keeps running.

#### Park, Finish and Drop on the page

A click on the title of a work shows **Park**, **Finish** and **Drop**. A work with all tasks done shows
**Finish** below its title. A parked work has **Resume**, and a closed one **Reopen**.

| Button | Command | What it needs |
| --- | --- | --- |
| **Park** | `work park` | A reason. Choose one, write one, or both |
| **Finish** | `work close --outcome done` | No open task, and no answer that waits for an agent |
| **Drop** | `work close --outcome dropped` | A reason, and no answer that waits for an agent |
| **Resume**, **Reopen** | `work resume` | Nothing |

- The buttons are at [the fixed address](#an-address-that-stays-the-same) and on
  [a phone](#the-page-for-phones) that you added. At an address with a token there are none.
- The box shows the agents that have the work open, the tasks that wait for you, and on macOS the
  services that run in its repositories. The page stops no service: use
  [**Running**](#the-programs-that-run-now).
- When the work changed after you opened the box, senpai changes nothing and says so. A failed write
  also leaves everything as it was.
- Your typed text stays while the page updates, and also when you close the box, until you close the tab.
- An answer that `work close` got to a closing question is under the title of the closed work.

### Documents

The page can also show the Markdown files that you keep in folders of your own. Press **Folders**
beside the title **Documents** to see, add and stop them, or write them in the config:

```yaml
# ~/.config/senpai/config.yaml
folders:
  - ~/notes              # this folder and all below it
  - ~/code/**/docs       # each folder `docs`, however deep it is under ~/code
```

- **Add a folder** shows the folders in your home folder. Choose one, then **Everything inside** or, when
  it has more than one folder `docs`, **Only `docs` folders**. You see the number of documents before you
  add. The count stops after 5,000 documents or 4 seconds: such a list opens slowly.
- **Stop listing** changes only the list. No file is touched, and **Undo** puts the folder back. A folder
  of the config stays in the table on this computer, with **List again**; a phone does not show it. When another listed folder has the same
  documents, the row names it, because the page and your phones still show them.
- The page keeps its changes in `folders.json` in the senpai folder: the folders that you added, and
  those of the config that you stopped. A path in your home folder starts with `~` there. The page never writes `config.yaml`, so a stopped folder is still in
  there. When one of the two files is damaged, the page says so and lists what it can still read. A
  damaged `folders.json` hides the folders of the config too, because senpai does not know which ones
  you stopped. Repair it, or delete it to start again from the config.
- Only a browser at the [fixed address](#an-address-that-stays-the-same) on this computer can look for
  folders and change the list. A phone and an address with a token only show it.
- The page offers no link, no name that starts with a dot, and nothing outside your home folder. The
  config accepts them: `/`, another disk, a folder such as `~/.notes`, and a link, which then lists the
  folder that it leads to. The home folder itself can be listed, but it is usually too large.
- A folder inside a listed one says so, and its documents show once. A folder that is gone or cannot be
  read stays in the table with the reason, and its documents come back when it does. The same is
  true for a folder that you added on the page and that is a link now.
- The list has the last changed document first. What did not change this week is in folded groups. A
  document opens with its tables and diagrams, and **Copy path** gives its full path for your editor.
  senpai never changes a document.
- A link to another listed document opens it on the page, also at a heading, and Back returns to the
  place where you were. A link to an address outside opens in a new tab. A link that leads nowhere
  stays text with **(not found)**, and one to another kind of file, such as code or HTML, with **(not a document)**.
- `[[Note]]`, `[[Note|text]]`, `[[Note#Heading]]` and `[[folder/Note]]` open the note that Obsidian
  opens. senpai looks in the listed folder that has the document. When that is inside another listed
  folder, it looks in the outer one. The full path from that folder comes first. Else, when more
  notes have the name, it takes one below the folder of the document that you read, then any other,
  each time the one with the shortest path.
- `![text](cup.png)` and `![[cup.png]]` show an image from a listed folder: PNG, JPEG, GIF or WebP, up to
  10 MB. A drawing (SVG) shows its text or file name with **(drawing, not shown)**. `![[cup.png|300]]` makes an image
  300 pixels wide. An image loads when you scroll near it. One from the
  internet is not loaded: you see its address as a link. When the connection fails, the
  image says **(not loaded)** and has a **Try again** button.
- The text of a document shows before a slow answer about its links. senpai looks up 2,000 links in
  one document, and each one after that says **(too many links)**.
- The field above the list searches all listed folders. From 2 characters, the titles and file names
  that match show at once, and the documents with the words in their text follow when you pause. The
  document that you read stays open until you click another one.
- **Jump to** also searches the documents, from 2 characters, when you pause. A document must have
  all the words, in any case, in its file name or text. First come those with all the words in the
  title or file name, then those where a heading has the rest, then the others, each group with the
  last changed first. A hit opens at the first place with the words. The field shows up to 50
  hits. Jump to shows 4, and up to 50 when you ask for all.
- A search reads the documents that the list shows. It leaves out a document larger than 1 MB,
  finds one that is only in iCloud by its file name alone, and says how many it did not read. On a
  phone, a document with text that looks like a key gives no hit.
- A document has an address that ends with its full path, such as
  `http://senpai.localhost:7367/#/documents/home/ada/code/shop/docs/refund.md`. It also opens after
  you sign in. At an address with a token, the link works until the service stops.
- `**` can stand once in a path, with a folder name after it. `folders` is only for the global config,
  and an older senpai refuses a config that has it.
- senpai leaves out links to other places, names that start with a dot, `node_modules`, `vendor`,
  `worktrees`, linked worktrees of Git, and `target`, `build`, `dist`, `DerivedData`, `Pods`, `__pycache__` and `venv`.
- On macOS, the list shows the file name of a document that is only in iCloud, because reading its
  title would download it. Opening the document downloads it.
- The check is on the file that senpai opened: only a regular Markdown file in a listed folder, up to
  1 MB, or an image that a document can show. An address outside the folders gives the same answer as a missing file.
- senpai reads the kind of an image from its content. The page asks for it with your key in
  a header, so the key is in no address, log or history.
- A phone that you added reads the same documents and images. A document with text that looks like a key is not
  sent to it, and the page says so.
- There is no index and nothing runs in the background. A search reads the files when you search.
  The list is read when you open it, and again
  when you come back to the tab after 30 seconds. While the page shows an error for the list or a
  document, it asks again every 30 seconds. senpai remembers for 10 minutes which folders match
  `**`, so a new one can be missing from the list for that long. Its documents open by their address at once.

### The agents that run now

The page can also list the agents that run on this computer: the project, the task, and
whether each one works, needs you or has finished its turn. Each agent reports that itself
through its hooks, so nothing scans in the background. Without the hooks the list is empty.

[`senpai install --agents`](#hooks-for-the-agents) sets the hooks up.

- A report keeps the name of the agent, its process and session, its folder, its state, the
  time and its task, in `agents/` of the senpai folder. It keeps no text of the conversation, and it
  tells the agent nothing.
- An agent whose process ended is not shown. The next start of an agent removes its report.
- The task is the one of `senpai session set`, or else of `SENPAI_WORK` and `SENPAI_TASK`.
- Agents without a report for a day are folded together.
- A subagent counts as a part of its parent.
- One process shows one conversation, the newest.
- Claude Code does not tell when you answer a permission question. The page says that the agent
  needs you until that tool has finished.
- Antigravity has no hook for a permission question, so it still shows as working then. It
  shows up at its first message, not at its start, and works until its background tasks end.

### Hooks for the agents

```sh
senpai install --agents            # put the hooks of senpai into the settings of your agents
senpai install --check --agents    # report missing or stale hooks without writing
senpai install --remove --agents   # take them out again
```

| Hook | Claude Code | Antigravity | Pi | What it does |
| --- | --- | --- | --- | --- |
| `senpai guard` | yes | yes | yes | [asks before a listed command](#ask-before-a-command) |
| `senpai session hook` | yes | yes | yes | gives the task back, and [tells the agent to stop](#tell-an-agent-to-stop) |
| `senpai session report` | yes | yes | yes | fills [the list of agents](#the-agents-that-run-now) |
| `senpai lint docs --hook` | yes | no | no | [checks the instruction files](#lint) at the start of a session |

- Without `--agents`, `install` and `--remove` never touch these settings. `--check` reports the hooks when
  `--agents` was used before.
- Claude Code: `~/.claude/settings.json`, and each other `~/.claude-*/settings.json` that exists. Antigravity:
  `~/.gemini/config/hooks.json`. Pi: a link `~/.pi/agent/extensions/senpai` to a copy in the folder of senpai. Remove a link
  that you made by hand under another name. An agent without its folder is skipped.
- Hooks of others keep their place and their text. Older or changed hooks of senpai are replaced,
  also those that you wrote by hand from an older version of this page.
- In Pi, the extension also gives a session its task back, when it has one, and asks each session at 60% of its context to save its state.
- A session is asked to propose a new one only after its context was summarized once, when a large part of
  the work is done and none of its workers runs.
- All files are read before the first one is written. When one of them is not valid JSON, nothing changes.
- The hooks hold the full path of the senpai that installed them. Run the command again after you move it.
- An agent that already runs can need a restart to use new hooks.
- Take the hooks out before you go back to a senpai that does not have `guard`: that one cannot answer,
  so every command would ask.

#### Tell an agent to stop

When a work is parked or closed, `senpai session hook` tells each agent that works on it, once, after its
next tool call, and again only after a compaction. A closed work also says that the agent must not reopen it. The same hook gives an agent
its task back after a start, `/clear` or a compaction, and asks it at 60% of its context to save its
state. [`senpai install --agents`](#hooks-for-the-agents) sets it up.

- The task must be recorded with `senpai session set`, or come from `SENPAI_WORK`.
- The page says **senpai tells it to stop** only for an agent whose hook ran in the last 10 minutes before
  its last report. For another one it says **Tell it to stop**: do that yourself.
- After the change, the work shows each agent that still has it open, with **Not told yet** or **Told to
  stop**. Told means that the hook gave it the text. An agent can still go on.

### The programs that run now

**Running** on the page shows the programs that run in the folder of a Git repository: the agents,
the services with their ports, their age and the memory they use. Filter the table by type or
project, and click the name of a column to sort by it. It needs macOS for now.

- senpai reads the processes only while you look at **Running**: when it opens, and then every 30
  seconds. Nothing scans while the page is closed or hidden.
- A program belongs to the repository of its folder, or else to that of the program that started
  it. A worktree counts for its main checkout. Each process counts once.
- **Name** also counts what runs inside a program, such as `xargs, 7 node`: the programs that it
  started and whose memory counts for it. Shells and the helpers of an agent are left out.
- The page gets the name of a program and its ports, never its arguments, because they can hold a
  password.

**Look forgotten** lists what you may have forgotten, and **Why** gives the reason:

- **No owner**: a program whose terminal, app or agent has ended. One without a port gets an
  hour first, because browsers and tests leave small helpers that end by themselves. A service that `launchd` runs in such a folder looks
  the same to senpai, so use **Keep** for it.
- **Left on**: a container or a simulator that is on for 1 day or more. Nothing records who started
  it, so its age is the only sign.
- **No report**: an agent that sent no report for 3 days; without any report its start counts.
  It needs [the hooks above](#the-agents-that-run-now); give them to each kind of agent that you use,
  or one without them is marked 3 days after its start. Other limits go into the global config:

  ```yaml
  running:
    old_session_days: 7
    left_on_days: 2
  ```

- **Keep** moves a program to **In use**, and **Stop keeping** there brings it back. A
  service is kept by its name, ports and project, so also after a restart. An agent or a program
  without a port is kept until it ends. The list is `kept.json` in the senpai folder.
- **Stop** asks a program to end (`SIGTERM`), after you confirm its name, ports, project and what ends
  with it: everything that it started, also a service in another project. The question leaves shells
  out. The program is asked first, and what still runs below it 1 second later, also what started in the
  meantime. If anything still runs after 5 seconds, **Force stop** ends all of it at once (`SIGKILL`);
  that is always a second click. A program that detached itself, before or during the stop, is not
  included; it has its own row when it runs in a project.
- When a number belongs to another program by now, that program is not stopped. senpai stops no agent
  session, no program with an agent session or its own service inside, and not its own service. An agent
  that [the hooks above](#the-agents-that-run-now) do not know is a program like others. When a program
  of another user, such as `root`, does not end and senpai may not stop it, the page says so.
- For 15 seconds after a stop the page looks every 3 seconds, and it tells you when something, such
  as `launchd`, started the program again. A program without a port is known only by its name, so
  that message can be about another one.

**Containers** come from the Docker that the `docker` command uses, through its socket on this
computer (`DOCKER_HOST`, else the current context). A Docker on another computer is not asked.

- A container belongs to the repository of its Compose file, and shows the name of its service.
  Others are **Not in a project**. The memory is the number that `docker stats` shows.
- **Keep** knows a container by its project and its name, so also after Compose creates it again.
- **Stop** uses the stop signal of the container. Docker keeps the container and its data, except
  for one that was started with `--rm`; the question before the stop says so.
- senpai does not look inside a container, so an agent session in one is not known and not protected.
- Without Docker, or when it is off, the list has no containers. When Docker gives an error, the
  page shows it, and names a container that it could not read.

**Simulators** are those of Xcode. senpai calls `xcrun simctl` only while one is on. **Stop** shuts
the simulator down and has no **Force stop**; **Keep** knows it by its device.

### An address that stays the same

`senpai address [--port PORT]` sets up `http://senpai.localhost:7367/` and prints
`{"address": URL, "state": "current"}`. It needs macOS. Without it nothing changes.

- The system starts the service when you open the address, also after a restart of the computer.
  Ten minutes after the last use it stops again, and nothing runs. Only this computer can open it,
  and only a browser that you signed in sees your work.
- It writes a launchd agent, `~/Library/LaunchAgents/senpai.address.plist`, that holds the
  port on `127.0.0.1` and `::1`, and starts `senpai serve --activated` at the first visit or
  command. With `SENPAI_HOME` set, the agent has a name of its own and keeps that value.
- `/` is [the page](#the-page), and so are the older `/work/` and `/inbox/`. The addresses with a token
  work as before.
- `senpai open` then prints `{"url": URL, "address": URL}`. `url` signs one browser in: it works
  once, for five minutes. A `#work/task` at its end is kept.
- The browser keeps a key in the storage of this address and port, and the pages send it as
  `X-Senpai-Key`. There is no cookie, because a cookie goes to every port. Without the
  key the pages are empty. The service keeps the same key in the file `login`.
- When another program holds the port on one of the two loopback addresses, the service
  refuses to start and drops the key. A browser can show the page of that program then.
- `--check` reports `current`, `stale`, `blocked` or `missing`, with exit 1 when it is not
  `current`. It starts the service to see whether the address answers. After you move the binary
  it is `stale`; run `senpai address` again. An address of an older version in a `SENPAI_HOME` is
  `stale` too, because its agent file has no `HOME` yet. It is `blocked` when the service cannot answer,
  such as when another program holds the port; end that program, then run `senpai address`.
- Setup makes a new key when the address did not work before, so each browser signs in again.
- When a senpai of another build has an item waiting, an open page says that it cannot be
  updated and asks again every 30 seconds.
- A senpai of another build, such as one in a checkout, starts a service of its own when it
  needs one. The address takes over again once nothing waits there.
- `--remove` ends the service, and deletes the agent, the port and the key, which signs
  every browser out.
- Setup and removal are refused while a review or a question waits, or when the service does not
  answer within 5 seconds. A change that fails leaves the old address as it was. A removal ends the
  [phones](#the-page-for-phones) before that, also when it is refused.
- Setup never opens the port for phones, but keeps it when it is open. When it is closed and there
  are phones, setup says to run `senpai phone add`.
- An open page starts the service again after `senpai serve --stop`.

### The page for phones

#### Add your phone

A phone can show your work, the waiting reviews and the running programs through
[Tailscale](https://tailscale.com), your own private network. You can also decide a review, answer
a question or a task, park or end a work, and stop or keep a program there. Only a phone that you
allowed gets in, and it asks for no password: whoever can use that phone can use senpai on it.

1. Turn Tailscale on, on the computer and on the phone, and turn on
   [HTTPS certificates](https://tailscale.com/kb/1153/enabling-https) for your network. The
   certificate puts the Tailscale name of the computer in a public log, so choose that name first.
2. Run `senpai address` once and sign your browser in with `senpai open`. Then click **Add a phone**
   under **Phones**. The first time, **Turn on** runs `tailscale serve` for port 443 of that name.
   When another page has port 443, senpai leaves it alone and offers another port. The page stays on
   its port until `senpai phone remove --all`.
3. Point the camera of the phone at the QR code, which holds only the address. Add the page to the
   Home Screen and open it from there.
4. The phone and the computer show the same number. Click **Allow** on the computer.

- A phone can ask only while the card of **Add a phone** is open, for at most 10 minutes. Until you
  click **Allow**, it learns nothing about your work. When two phones ask, click **Allow** beside the
  number that your phone shows, and the other one is refused.
- `senpai phone add` in a terminal does the same setup and prints a code, for a computer without a
  screen. Type it on the phone after **I have a code**. It works once, for 5 minutes, and ends after 5
  wrong ones.
- When you lose a phone, end its access at once: **Disconnect** under **Phones** on the page of the
  computer, or `senpai phone remove NAME`. `senpai phone remove --all` also takes the setup back.
- senpai does an action only when it comes from its own page. Your computer still compares the diff
  with the one that you saw, as it does for each approval.
- Share only programs that you trust on the other ports of the same Tailscale name. The browser sends
  the phone's cookie to each of them, and a program that keeps it can use senpai as that phone.
- The computer must be awake.
- Only the system holds the port for phones, which is the port of the address plus one. When
  senpai cannot be sure of that, it signs every phone out. It cannot notice a program of this
  computer that takes the port while the address is down and gives it back before the address
  returns. A program with your own user can read your work files anyway.

#### The command

`senpai phone add [NAME] [--port PORT]` prints
`{"address": URL, "code": CODE, "name": NAME}`. [Add your phone](#add-your-phone)
has the steps. It needs [the address that stays the same](#an-address-that-stays-the-same) and
Tailscale.

- `--port` is the HTTPS port in Tailscale, 1 to 65535. Browsers do not open some of them, such as
  5060 and 6000. The first `add` chooses it, and the default
  is 443. Later ones use the same port and refuse another, because the phones and their Home
  Screen icons open the old address. To move the page, run `senpai phone remove --all` and add
  the phones again.
- `add` refuses a port where Tailscale shows another page, or that Tailscale Funnel shows to the
  internet. It also refuses when Tailscale already shows a program on the port after the one of the
  address, which senpai needs.
- senpai counts that port as its own only when the running service says that the system passed it
  a socket for it on `127.0.0.1`. The LaunchAgent only asks for the port, so it proves nothing.
- `remove --all` and `senpai address --remove` first end the access of every phone, and of a code
  that still waits. Then they ask the service for its port, end the page of Tailscale that uses
  it, and close the port. They end no other page.
- When a later step fails, they say that no phone has access any more and what to do, and exit 2.
  Until the port is closed, `add` refuses. Run the same command again to finish the removal. An
  `add` that runs at the same time prints no code and exits 2.
- When senpai does not hold the port, they leave Tailscale as it is. When Tailscale shows a page
  that uses the port, they print how to end it, and exit 2.
- When you delete both the file `phones` and the port for phones in the LaunchAgent by hand, a
  removal does not see the setup: nobody has access, but the page can stay in Tailscale. Find it
  with `tailscale serve status`, and end it with `tailscale serve --https=PORT off`.
- The host and the origin of each request must have exactly this port.
- The file `phones` keeps the port as a part of `host`. Without one it means 443.

#### Add a phone from the page

**Add a phone** under **Phones** needs no code. The phone asks to come in when you open the page and
shows a number from 10 to 99. The computer shows the same number with the device and its Tailscale account.

- Only a browser that is signed in at the fixed address can open the card, turn the setup on, allow or
  refuse. No phone can, also when it is added already.
- A phone can ask only while the card is open. It closes after 10 minutes, after **Allow** or
  **Cancel**, after a restart of the service, and 75 seconds after the last page that shows it closed.
- A request holds a new key in the cookie of the phone. The file `phones` gets the hash of that key
  only at **Allow**. **Allow** adds one phone and refuses the others.
- One device has one request at a time, also when it uses its IPv4 and its IPv6 address, and a new one
  replaces the old one with another number. A card
  takes 5 requests from one device, 20 in all, and shows at most 4 at the same time.
- The phone asks for the answer every 2 seconds, only while its number is in front.
- A click on **Add a phone** first checks that Tailscale is on and has HTTPS certificates and a free
  port. The check ends after 8 seconds.
- **Turn on** does the first setup, as `senpai phone add` does. The setup restarts the service, so it
  runs in a process of its own. senpai refuses it while a review or a question waits. A setup that
  fails, or waits more than 15 seconds for one command of Tailscale, is taken back, and the page says why.

#### What a phone can do

A phone that you added gets in with the key in its cookie, and asks for no password.

- It reads what the page of the computer shows. An attached Markdown file or a document under
  **Documents** with text that looks like a key is not sent to it; a review shows all its text. It
  decides reviews, asks about them, answers questions and tasks, changes the state of a work, and stops
  or keeps programs. It cannot add or remove a phone, or change the folders of the documents.
- An action needs the `Origin` of the page itself and the header `Senpai-Page`. A page of another
  site, a page on another port, an attached file and a form cannot send both. No other page can show
  senpai in a frame or read its answers.
- A program on another port of the same Tailscale name gets the cookie of the phone from the browser.
  When you do not trust such a program, do not share it there.
- The service reads the list again for each request, also after the last byte of an action and before
  a late answer. So a phone that you remove gets nothing more, also while its request waits.
- The address of an attached file holds a key of its phone, and ends with it.

#### The phones that have access

**Phones** on the page shows each phone, when it was added and when it was last used. A
phone that was added in the last 24 hours is **New**. A phone sees the same list, but cannot change it.

**Disconnect** asks first, then does the same as `senpai phone remove NAME`: the next request of that
phone is refused. Only a browser that is signed in at the fixed address can do it. A page that is open
on the phone empties within a few seconds. To come back, the phone must be added again.

| What it shows | Where it comes from |
| --- | --- |
| iPhone, iPad or Android, and the browser | What the browser says. An icon on the Home Screen of an iPhone does not say its browser, and an iPad says that it is a Mac |
| Name of the device, iOS or Android, account | `tailscale status --json`, for the address that Tailscale gives with each request |
| Model | The name of the device in Tailscale, such as `iphone-15-plus`. Tailscale has no other field for it, so the model is not known when the name does not hold it, and wrong when somebody changed the name |

- The device and the last use are only to look at. No access depends on them.
- The page runs `tailscale status --json` only while somebody looks at **Phones**, at most every 30
  seconds, or every 9 seconds while it waits for a phone and none is online. It ends that program after
  5 seconds, with all that it started. When Tailscale does not answer, the list still opens.
- The service finds `tailscale` in `PATH`, `/usr/local/bin`, `/opt/homebrew/bin` or the Tailscale app.
  `SENPAI_TAILSCALE` names another program for this, or `none`. **Add a phone** needs a program with the
  name `tailscale`, and `none` turns it off.
- **In use now** means a request in the last minute. The exact time is only in memory. The file
  `phones-seen` gets the time, the address and the browser of a phone at most once a day, so after a
  restart of the service the page shows only the day. A removal deletes the entry of the phone.

## Tern

When an agent runs in a Tern pane (`TERN_PANE` is set), each new review opens the
real review page in a Tern browser block docked beside that pane, with the same
HTML, CSS and mouse support as the browser; a question opens its own page there.
The block closes once the item is decided or its agent goes away. If Tern can't
show it, the item still waits in the inbox and the browser opens instead. Tern
and Rex panes open even with `HTML_REVIEW_NO_BROWSER=1`; use
`SENPAI_SURFACE=none` to turn them off.

## Rex

- **Inside Rex.** `REX_BLOCK` identifies the pane; `REX_SESSION` is not required. With `terminal-browser` installed, a split beside the pane shows the real review page (or the page of the question), and closes after the decision. Without it, new items open in the browser as they do outside Rex. If the split cannot open, the item still waits in the inbox and the browser opens instead. `SENPAI_TERMINAL_BROWSER` names the program, or `none` to always use the browser.
- **Delegated launches.** Capture the full original `REX_BLOCK` before dispatch.
  If the launcher might lose the environment, pass the saved value as
  `--rex-block BLOCK` in the arguments to `review` or `review-doc`. The flag
  requires the bundled HTML reviewer and inbox. It selects Rex even without
  inherited pane variables, except when `SENPAI_SURFACE=none`. If the split
  fails, the review stays in the inbox without opening a default browser.
  Senpai does not select a focused pane on your behalf.
- **`SENPAI_SURFACE`** chooses where new items appear: `auto` (default: Tern inside Tern, Rex inside Rex, else the browser), `browser`, `tern`, `rex` or `none`.

## Agent skill

`skills/senpai/SKILL.md` teaches coding agents to use senpai: works, tasks, sketches
and sessions, when to run a review, the guide format, waiting and recovery, acting on
the decision, and verify/consume. When a review runs and which model runs it is your workflow's
policy, not this skill's.

`senpai install` sets up both the Git hooks and this skill. To manage only the skill:

```sh
"$SENPAI" skill install   # link it for Claude, ~/.agents, Pi and Codex; copy it for Antigravity (~/.gemini/config)
"$SENPAI" skill check     # linked, stale, missing, foreign or skipped, per agent
"$SENPAI" skill remove    # remove only senpai's own links and copies
```

Agents that are not installed are skipped, and anything at `skills/senpai` that
senpai did not put there is reported and left alone. A binary built from a clone
links to that clone's `skills/senpai`, so pulling a new skill needs no reinstall;
rerun `skill install` after moving the clone. A downloaded or `cargo install --git`
binary carries the skill inside it: `skill install` writes it to senpai's own
folder and links there, and `skill check` reports `stale` until you run
`skill install` again after an update. `SENPAI_SKILL_DIR` names another skill
folder, or `built-in` to use the binary's copy even from a clone. `skill remove`
takes away the agents' links and copies but keeps the stored copy in senpai's folder.

## Privacy and trust

| Boundary | Rule |
| --- | --- |
| Browser | `127.0.0.1`, session token, same-origin JS/fonts; **keep the URL private** |
| Reviewed text | The review page runs only its own scripts, and Mermaid draws each diagram in a sandboxed frame without the token, so a document or a guide cannot send a decision |
| Inbox | Private directory and socket; client and service each refuse a peer run by another user; every review, the page and the attached files have their own random token |
| Tern | The page opens in a browser block the agent's own `tern browser` commands can drive, so an agent could click it; like the URL itself, this is not a barrier against a local agent |
| Data | Local by default, accessible to unrestricted local processes; custom reviewers must be trusted |
| Ledger | `task-review-approval.jsonl` in Git metadata; document reviews use their resolved context; contains criteria, paths, comments/decisions |
| Private files | Never commit ledgers, live URLs, sessions or scanner reports; never delete ledgers as retry cleanup |
| Security | **Not a sandbox or tamper-proof barrier** against unrestricted shell/write access |
| Fingerprint | State identity—not correctness, ownership or external-action permission |

## Verification and release

```sh
cargo clippy --profile fast --all-targets -- -D warnings
cargo test --profile fast
node --test tests/test_diff_view.js tests/test_pi_extension.ts
```

The `fast` profile is `release` without LTO, so a rebuild takes a fraction of the
time and the binary is larger. `cargo build --release` and `cargo install` keep
the small LTO build.

`cargo test --profile fast` runs the unit tests in `src/` and the black-box suite
in `tests/black_box/`, which drives the built binary from the outside
(`SENPAI_BINARY` overrides it) and checks its exit codes, JSON, ledger, pages and
inbox. Every command it starts has the inbox, Rex, Tern and terminal-browser
switched off unless a test turns one on with a private `SENPAI_HOME` and fake
`rex`/`tern` commands, which the test binary plays itself. Golden cases recorded
from the last Python client live in `tests/golden/` and are replayed by the unit
tests.

Run these checks locally before a change. Pushing a `v*` tag runs them on macOS and
Linux in GitHub Actions, there with `--release` in place of `--profile fast`, then
builds the release binaries and publishes them with their checksums
(`.github/workflows/release.yml`).

## License and assets

- Owner-controlled code: [MIT](LICENSE).
- Vendors retain their own MIT, ISC, BSD, Apache, dual MPL/Apache and OFL terms: [NOTICE](NOTICE).
- Builds, hashes, existing modifications and version limits: [asset provenance](assets/PROVENANCE.md).
- The film in the README is not MIT-licensed. Its music is "anime" by PuyoPuyoMegaFan1234, an AI-generated track used
  under the [Pixabay Content License](https://pixabay.com/service/license-summary/); the pictures of Senpai and of the
  hand with the stamp were generated for this project with Google's Gemini image tools. Everything else in it is drawn
  by code and rendered with [Bloodshot](https://github.com/anomalyco/bloodshot). Share the film as it is; don't
  extract or reuse its music.
