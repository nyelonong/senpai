---
name: senpai
description: Keep the tasks, sketches and next step of a piece of work, record which task this session does, show everything on one page, and get human approval of a plan or a diff. Use when the user asks to track, continue, pause or finish work, to see its tasks or a design before the code, or to prepare for a new session, and when SENPAI_WORK is set or a hook names a senpai task. For a review, use only when the user requests a plan, document or diff review.
---

# senpai

| The user wants | Use |
| --- | --- |
| to track work, know what is left, or pause or end it | Work and tasks |
| to see a design before you write code | `senpai task sketch`, then `senpai open` |
| to clear this session, or to continue in a new one | Sessions |
| new code, comments or instruction files checked | Lint |
| to approve a plan document or a diff | Review. Only on request |

A sketch on the page asks for a yes in chat. It is not a review, and a yes in chat
never replaces a review that the user requested.

`senpai` is the installed binary (`command -v senpai`). `senpai work --help`,
`senpai task --help` and `senpai session --help` print every option.

# Work and tasks

A work is one goal with an end. A task is one result inside it. senpai keeps both in a
private folder, never in the repository, so do not write a second task list in a file there.

Run `senpai work list` first. To continue a work, run `senpai task list --work ID`: it prints
each task and its next step. Create one only when none fits:

```sh
senpai work new "Shop checkout" --goal "A buyer can pay by card" --repo "$PWD"   # {"work": "shop-checkout"}
senpai task add "Pay by card" --work shop-checkout                              # {"work": "shop-checkout", "task": 1}
senpai task set 1 --work shop-checkout --status doing --next "Validate the card number"
senpai task sketch 1 sketch.md --work shop-checkout        # - reads stdin
senpai task attach 1 after.png --work shop-checkout        # a mockup or proof
senpai task wait 1 --work shop-checkout                    # blocks until the user answers a task that waits for `me`
senpai task list --work shop-checkout
senpai work log "Tested with the sandbox bank" --work shop-checkout
```

- Pass only the id, `shop-checkout`, to `--work`. Without `--work`, `SENPAI_WORK` counts.
- Change the status when the state changes, not at the end: `todo`, `doing`, `waiting`,
  `blocked`, `later` or `done`. `done` means that its check passed.
- `waiting` needs `--waits`: a name, `me`, or `task 2`. **`me` is the user who reads the page,
  never you.** Use it when a person or another task must act first, with `--note` for what they
  must do. `blocked` is for a fault or a missing thing, and needs `--note` with the reason.
- **Each decision or action that waits for the user belongs in a task that waits for `me`**, also when you
  ask it in the chat: the chat ends, and the page keeps it. See "Ask with a task" below.
- `--next` is the first action of the next session, written for somebody who knows nothing of
  this one. A result or a decision that must stay belongs in `senpai work log`. To read the
  log, open `log.jsonl` in the `path` that `senpai work list --json` prints for the work.
- `--goal` says in one line when the work is finished. For something outside the goal, propose
  a new work to the user. Set a task that the goal can do without to `later`.
- A sketch is one screen of Markdown: a mermaid diagram and a few points, below 60 lines. Give
  each task its own sketch. Set the task to `waiting --waits me` until the user says yes, then
  back to `doing`, and log the decision.
- `task add` and `task set` take the same fields. A new status drops the old `--waits` and `--note`.
- Keep a task name to 45 characters: the page lists each task on one line. A longer name is saved
  with a warning on stderr. Put details in the sketch, `--note` or `--next`.

## Ask with a task

```sh
senpai task set 4 --work shop-checkout --status waiting --waits me \
  --note "The bank closes its old form on Monday. How are refunds paid?" \
  --choice "Back to the card" --choice "Shop credit" --why "The buyer has the money in 3 days" \
  --due "2026-12-28 17:00"
senpai task wait 4 --work shop-checkout    # {"version": "1", "work": …, "task": 4, "option": "Shop credit", "text": "", "question": {…}}
```

- `--choice` once for each answer, short, and the one that you recommend first. `--why` says why it is the
  best one. For something that the user must do, give one choice, such as `--choice "I restarted it"`.
  For an open question give none. The user can always answer in their own words: then `option` is null.
- `--due` only for a real deadline, in the time of this computer. `--due none` takes it away.
- `task wait` blocks like `senpai review`. Run it the way your runtime waits for a long command, with a deadline
  longer than `TASK_REVIEW_TIMEOUT` (default 3600 seconds). Continue with other work that does not need
  the answer. It opens no page, so tell the user in the chat that a question is there.
- Exit 0 prints the answer and sets the task to `doing`. Its `question` holds the name, note and choices that the
  user saw: check that it is what you asked, because another session can change the task. Then write the new
  `--next`. Exit 2 is no answer: read stderr. After a timeout, run
  it again or leave the question for a later session. Never take a missing answer for a yes.
- When you continue a task that says `answered`, or the user says that they answered, run `task wait` first:
  it prints the answer at once. An answer that nobody read stops a `task set` with a new question, and a `work close`.
- An answer approves no plan and no diff. A review that the user requested still needs `senpai review`.

End or pause a work only when the user decided it:

```sh
senpai work park shop-checkout --note "Waits for the bank"
senpai work resume shop-checkout
senpai work close shop-checkout --outcome done                          # no open task is left
senpai work close shop-checkout --outcome dropped --note "Too expensive"
senpai work set shop-checkout --goal "A buyer can pay by card or transfer"
```

- The user can also do this on the page, with **Park**, **Finish**, **Drop**, **Resume** and **Reopen**. A
  hook then tells you once that the work is parked or closed. Finish the step that you are in, write
  `--next` when it is parked, tell the user what is not finished, and stop.
- Never run `work resume` by yourself, also not when a command says that the work is closed.
- Leave the tasks as they are when you park a work, and do not continue them until it is resumed.
- When a command is refused because too many works are active, show the user that list and ask
  which one to close or park. Do not choose, and do not hide the new work in another one.
- When `close` asks questions, get each `--answer` from the user or from a check that you ran.
  Never guess one.

`senpai open` shows one page to the user: **For you** with the waiting reviews, questions and tasks,
then the works with their sketches, and the running programs. Run it once: an open page updates
itself. When the user asks for the address again, `HTML_REVIEW_NO_BROWSER=1 senpai open`
prints it and opens nothing. When the answer has an `address`, tell the user that one: it stays the
same, and `url` only signs a browser in, once. `senpai address` sets such an address up on macOS.
It adds a service to the user's system, so run it only when the user asks for it.
To send the user to one attached file, give a link: the `address`, or the `url` when there is no
`address`, then `#WORK/TASK/FILE`, such as `http://senpai.localhost:7367/#shop-checkout/1/plan.md`.
Write a space in the name as `%20` and a `%` as `%25`. Markdown opens there with its tables and
diagrams. `#WORK/TASK` alone opens the task with its sketch.
A Markdown file in a folder that the page **Documents** lists opens at `#/documents` and its full
path: `http://senpai.localhost:7367/#/documents/home/ada/code/shop/docs/refund.md`. For any other
file, attach a copy to the task. The user chooses the folders on that page, or as `folders` in the
global config. Do not change them, or `folders.json`, unless the user asks: a phone that they added
can read what is in them.
To add a phone, tell the user to click **Add a phone** under **Phones** on the page, at `#/phones`.
It needs no command. `senpai phone add` does the same without that page: it prints an address and a
code for the user to type on the phone, after **I have a code**. Run it only when the user asks for
it: it shows their work on one more device. When it says to choose another port with `--port`, let
the user choose a free one, and run it with `--port PORT`; do not end the other page. The
phone asks for no password, so tell the user to remove a phone that is lost. The user can also decide
and answer on the phone, also a task, and park or end a work, and your command gets that answer like
any other. The user can also disconnect a phone under **Phones**. Run `senpai phone remove NAME`
only when the user asks for it.

# Sessions

`senpai session set shop-checkout --task 1` records the task of this session. Where
the hooks are set up, a new start, a clear or a compaction then gives you the task back. Run it
when you start a task or change to another one. `senpai session show` prints what is recorded.

Before the user clears the session or moves to a new one:

1. Make the status and `--next` of the task true, and log the results that must stay.
2. Run `senpai session set WORK --task N`.
3. Tell the user the task and its next step. If no hook gives the task back, also give them a
   first message for the new session that names the work and the task.

`senpai session hook` and `senpai session report` are for the settings of an agent. Do not run
them yourself. The page lists each running agent whose settings call `report`, with its project,
its task and whether it needs the user; the task is the one that `senpai session set` recorded.
`senpai install --agents` puts them, and the guard below, into those settings. It changes how the
user's agents run, so run it only when the user asks for it.

`senpai guard` asks the user before a command that `ask_before` lists in a `.workbench.yaml`. When it asks,
wait for the answer. Do not write the command in another form to pass it, and do not change the
list. When it says that it cannot read a file, tell the user which one.

**Running** on the same page shows the user which programs, containers and simulators run, and which
look forgotten. The user can stop one there. A mark is no permission for you to stop it: ask
the user first.

# Lint

Run these on your own work, before you call it done or open a review:

```sh
senpai lint go          # golangci-lint on the new Go code, from the root of the module
senpai lint comments    # each new comment of the repository
senpai lint docs        # paths, commands and flags in CLAUDE.md and AGENTS.md that do not exist
```

- Exit 1 means findings. Fix the code or the document, never the check or its config.
- Remove a listed comment that tells what the code does. Keep one only when it states a constraint
  that the code cannot show.
- New is what changed since the merge base with `origin/main`. When that branch does not exist, pass `--base REF`.

# Review

The gate launches the runtime's review surface, hands it the real working-tree
change, blocks until a human decides, and records an approval bound to exactly
that state. It owns the diff; you never restate it.

## Run it

- Run the gate only when the user requests a review, after the last focused check
  for the unit and before committing it.
- Pass the criterion the user approved for this unit and the repository paths
  the task owns. Scope narrows what the human sees; it never widens it.
- Never summarize, paste, or reconstruct the diff, and never ask a human to
  approve a description of the change. The gate reads the working tree itself.
- Never launch the reviewer yourself, and never drive its UI. The gate is the
  only supported way to reach it.
- Read-only investigation, review, and verification need no gate.

## Who runs it

Your workflow policy decides when a review runs and which agent or model runs
the command. This skill covers using senpai. Wherever it says "runner", read the
agent that runs `senpai review`, whether that is you or a delegated helper.

## Tell what you checked

When `agent_checks` in the config lists checks, record each one right after it ran, with the
scope that it covered:

```sh
senpai checked --check bugs --result "OK with 1 note" --repo ROOT --paths a,b
```

Report what came out, also when it is bad. Record a check only when it ran. When you change a file after it, the page
names that file; run the check again for that file if the change is more than a small fix.

## Guided diff view

A guide helps the reviewer understand the change before they read the diff. Write one for every
diff review except a single small file, which opens as a plain diff. A small UI change with
before/after screenshots is still worth a guide. A guide is a best-effort enhancement, not a
prerequisite for human review.

Use version 2. Its page opens on the first section; a click on a part shows the explanation beside
its lines, and **All code** is the last tab. senpai compares each line you name with the change and
refuses the guide when one is wrong.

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

- **Parts** are the things the reviewer must know: a function, a check, a file, a person. `kind` is
  `new`, `changed`, `same` or `removed`. Each part must be in at least one section.
- **`code`** names after-side lines, at most 60 in a row, of a file in the diff. Add
  `"side": "before"` for lines that the change removed. `starts` is the beginning of the first line,
  copied from the file. Read the file before you write the numbers.
- **`says`** explains some of these lines in one sentence each. `code` is the index of the snippet
  when the part has more than one.
- Write the text in the language of the reviewer, in plain words, and say what the lines do for a
  user of the program. Do not repeat the code in words.

Choose the sections that answer a question of the reviewer, the most important one first. One or two are often enough.

| Question | `kind` | Fields |
| --- | --- | --- |
| Which parts are there, and what is new? | `map` | `boxes` (at most 12), `arrows` |
| Who does what, in what order? | `sequence` | 2–4 `actors`; `steps` with `from`, `to`, `text` and `part` |
| What happens in this case? | `cases` | `gates` in order; `cases` with `name`, `shows` and, when a gate stops it, `stops_at` |
| Why is it so, and where do I change it? | `reasons` | `reasons` with `part`, `instead` and `source`; `knobs` with `part`, `name` and `value` |

`source` tells where a reason comes from: `commit`, `code`, `person`, or `guess` when you worked it out
yourself. The page shows a guess as a guess. You can add `chapters` as below, to group the files in
All code, and `ui` for screenshots. `REFERENCE.md` has every limit.

### Version 1

Version 1 still works. Use it when the change needs a diagram that version 2 does not have, such as
an ERD, a state machine or a rollout timeline. Its page opens **Diff** and offers **Guided** beside it.
It needs `version` (integer `1`), `fingerprint` (the scoped one from
`status`), `summary`, `before`, `after` and `chapters`; each chapter has a
`title`, a `summary` and at least one file. `flow`, `diagram`, `ui` and chapter
`steps` are optional; `flow` is `{"before": [labels], "after": [labels]}`.
Start from this example and replace its fingerprint, root and path:

```json
{
  "version": 1,
  "fingerprint": "<fingerprint from status>",
  "summary": "What this change achieves",
  "before": "The previous behavior",
  "after": "The new behavior",
  "flow": {"before": ["Input", "Old path"], "after": ["Input", "New path", "Result"]},
  "chapters": [
    {
      "title": "Core change",
      "summary": "Why these files belong together and what to inspect",
      "files": [{"repository": "/absolute/repo/root", "path": "src/example.py"}]
    }
  ]
}
```

Give a chapter `steps` when it changes more than one function: one step per
function or region, `{"title", "note", "repository", "path", "lines": [start, end]}`,
with a title of at most 80 characters, a one-line note, one of the chapter's files
and after-side line numbers (before-side for a deleted file). Each changed line
shows under the first step whose range holds it; changed lines outside every
range show as "Other lines", so cover each function's whole range.
Keep chapter summaries to two sentences; the page shows only their first lines
in the flow. The real complete diff remains authoritative.

### Pick a diagram only if it explains the change

Start with the most important review question the diff alone makes hard to
answer. Default to no diagram or one diagram. Use existing `flow` labels for a
short linear path; do not duplicate that path in a diagram. Show the changed
behavior and only the unchanged context needed to read it.

| Question | `diagram.kind` | First line of `source` |
| --- | --- | --- |
| Which branch or failure path changed? | `flowchart` | `flowchart LR` |
| Who calls whom, in what order? | `sequence` | `sequenceDiagram` |
| Which transitions are valid? | `state-machine` | `stateDiagram-v2` |
| What data relationships changed? | `erd` | `erDiagram` |
| What must happen before the next rollout phase? | `rollout` | `timeline` |
| What data moves, and where does it end up? | `data-flow` | `flowchart LR` |
| Which components depend on one another now? | `components` | `flowchart LR` |
| Who owns each step or handoff? | `swimlane` | `flowchart LR` with a subgraph per owner |
| Where do data or requests cross an access boundary? | `trust-boundary` | `flowchart LR` with a subgraph for the boundary |
| What overlaps or races, and what wins? | `concurrency` | `sequenceDiagram` with `par` |

Write `diagram` as `{"kind":"flowchart","title":"Which path blocks invalid imports?","source":"flowchart LR\n select[Select CSV] --> validate{Rows valid?}\n validate -->|No| block[Show row error]"}`.
Use the supported Mermaid syntax without config blocks, HTML, or links. A flowchart
can add `"traces":[{"label":"Invalid row","nodes":["select","validate","block"]}]`
only if the interactive path helps; list actual node IDs in order. The renderer
provides Play and Step. For a small schema delta use a sentence and the SQL diff;
if a migration needs an ERD or rollout timeline, name the original migration file
in the relevant chapter rather than restating DDL or inventing a rollout plan.

### Capture visible UI changes

When a change affects what the user sees, supply one before/after pair for each
scenario the reviewer must see, most useful first, at most 8. Capture locally with
the same viewport, fixture data and interaction. Use synthetic or redacted data; do not open a live app with private
data or send images to a model or external image host. Use a private directory
(`mktemp -d`) outside the reviewed inputs, with `before.png` and `after.png`.
Add `"ui":{"scenario":"Open the import preview with a missing amount on row 2"}`
to the guide and pass `--ui-screenshots ABS_DIR` with `--guide` to both `preflight`
and `review`. For more than one scenario, make `ui` a list of such objects and
name the files `1-before.png`, `1-after.png`, `2-before.png` and so on, in list
order. If the baseline cannot run, capture only that scenario's after file and add
`"before_unavailable":"<why>"` to it. If neither capture is possible, omit `ui` and
report why. Never synthesize a before screenshot or put PNG bytes in the guide.

Write the guide yourself from the diff you have already inspected. Store guide JSON privately
outside reviewed repositories and the client recovery directory. Obtain the exact
scoped fingerprint with `status --repo ROOT [--paths a,b]` or `status --json
REQUEST`; exit 1 for no approval is normal. Each `(repository, path)` belongs to
one chapter. Preflight the criterion, scope and guide before running the review; preflight
opens no reviewer, changes no ledger and never establishes approval.

If the guide fails preflight, correct it once from the reported error and preflight
again. If it still fails, skip the guide: run without `--guide` with the
same criterion and scope, omitting `--ui-screenshots` too. Require plain preflight
to pass and report why the guide was skipped. Repository, scope, permission or other non-guide
failures remain blockers. Pass `--guide PATH` or an inline guide, never both. The
actual review repeats strict validation; a failure after the canonical review is
invoked follows the gate's normal stop/recovery rules, not a guide fallback.

No harness model/network calls are made. Without an authored guide, Guided uses
honestly labeled directory groups. Chapter checkboxes are session-only reading
progress, not decisions or exemptions. Guide-bearing reviews require the bundled
`html` backend; leave existing non-HTML and document flows unchanged.

## Waiting and recovery

Before capture, retain the criterion, exact scope/document, authorized phase and recovery location in supported history or an existing plan. Keep private command records outside the reviewed tree; do not create a plan merely to wait. Your runtime owns the command's handle and the waiting. Keep reviewed inputs unchanged through approval verification and use/consumption; record interim operational state externally. Recover the original command and result before relaunching. Unknown ownership or consequential outcome blocks replay and progression; it never implies approval.

Pass a new or empty private recovery directory outside the
reviewed inputs. Do not prepopulate it; the client creates it with mode 0700 and
files with mode 0600. Existing nonempty directories are refused, never overwritten.
Inspect `request.json`, `process.json`, `state.json`, `stderr.log`, and the running
command before deciding whether a new invocation is safe. Recorded PIDs aid diagnosis;
use your runtime's cancellation, not blind PID-based killing or replay.

Run the client directly with `--recovery-dir PATH`. Use a background command of your runtime if it wakes
you when such a command ends, so that you can [answer questions](#answer-questions-in-an-open-review);
otherwise a foreground command. The client owns the request, process, diagnostic and decision files. Do not write launcher
scripts, PID files, output redirection, process substitution or detached
processes. Give the command a deadline longer than the client's own review
timeout (`TASK_REVIEW_TIMEOUT`, default 3600 seconds) plus the time of the checks
(`SENPAI_CHECK_TIMEOUT`, default 600 seconds for each); `state.json` says `starting` while they run. A command still open while
`state.json` says `reviewing` is a human deciding, not a stuck review; check the
recovery files before interrupting it. While it waits, live stderr and
`browser-url.txt` give the review URL. A report from whoever ran the command never
proves approval on its own: check `state.json`, `result.json` and `verify`.

`state.json` distinguishes `starting`, `reviewing`, `finished`, and `error`.
`finished` includes the human decision and exit code: exit 1 with
`request-changes`, `return-to-planning`, or `cancelled` is not a launcher failure.
`result.json` exists only after protocol, decision and ledger checks succeed;
approval additionally requires unchanged reviewed inputs. Read `browser-url.txt`
while waiting; it is withdrawn on normal
completion, while the URL remains in `stderr.log`. Error state or missing result
never grants approval. Recovery artifacts do not replace parent verification.

## Answer questions in an open review

The user can ask about a line, a box, a section or the whole change while the review stays open, and read
your answer at the same place. The page offers this only after `senpai answer` ran once, so start it right
after the review, also as a background command. Without a runtime that wakes you when a background command ends, skip it:
the page then says that you take no questions, and comments still work.

```sh
senpai answer --recovery-dir PATH                         # waits, then prints one question and ends
senpai answer --recovery-dir PATH --question 1 --text "They stay held for ten minutes."   # answers, then waits again
```

- `about` names the place, and `before` holds the earlier questions and answers of the same thread. `given_before`
  says that this question came before and has no answer yet.
- Read the code and answer in short plain text, in the language of the user. `--text -` reads stdin.
- Never change a reviewed file while the review is open: the page then turns Approve off. If the code should
  change, add `--change "Let go of the hold when the payment fails."` The user puts it into the comments or keeps the code.
- Exit 0 is a question; run the command again with your answer. Exit 1 is the end of the review: read the result of the review command. Exit 2 is an
  error: read stderr.
- A question or an answer decides nothing. Only the review command returns the decision.

## Act on the decision

The command exits 0 only for `approve`.

- `approve` — continue; `verify` must still pass at commit time.
- `request-changes` — apply the annotations in scope, rerun focused checks, and
  gate the corrected state again.
- `return-to-planning` — only another reviewer sends this; senpai's page does not
  offer it. The criterion was wrong, not the code. Stop and plan again with the user.
- `cancelled` — the human withdrew. Stop.

Every other outcome is an error: a failed reviewer, a malformed result, a
timeout, or a repository state that changed under the reviewer. Report it and
stop. Never route around a failed gate. The one exception is a failed check before
the page opens: fix its cause as the Commit section says.

## Reviewers

Use the bundled HTML page unless the user selects another supported reviewer.
Choose the reviewer before launch, never mid-decision: one human decision for
the captured state.

## Commit

- Commit with `senpai commit --repo ROOT --message TEXT`. It checks the approval,
  stages exactly the reviewed files, commits each approved repository and retires
  the approval. Do not stage files, or run `verify` or `consume`, around it. Give
  one `--message` for all repositories, or one for each in the order of the review.
- If a file also holds changes that are not yours, stage only your part
  (`git add -p`) and review it with `--staged FILE`, alone or beside `--paths` for
  whole files. The review shows the staged part, and `commit` commits that part and
  leaves the rest of the file uncommitted. Do not stage the file again after approval.
- `preflight`, `review` and `commit` run the checks of the global config and of every
  `.workbench.yaml` (`senpai.checks`) or `senpai.yaml` (`commit.checks`) above the repository.
  Run `preflight` without `--guide` first, because a fix changes the fingerprint of the guide.
  A failed check keeps the review closed: fix the cause, repeat `preflight` until it passes, then
  run `review` with a new recovery directory. A `review` ends an earlier approval even when a
  check fails; `preflight` does not. In `commit`, a failed
  check commits nothing and keeps the approval; review again if the fix changed a reviewed file.
  Range, pull request and document reviews run no checks. Never edit a config or set
  `SENPAI_CONFIG` to get past a check.
- Exit 1 means that the state is not the approved one. Any change to the reviewed
  paths since approval causes it; that failure is real and must be re-reviewed,
  not waived. If you staged new files after the approval,
  unstage them with `git restore --staged FILE` and try again.
- Exit 2 names the problem, such as a failed Git hook. When no repository was
  committed, the approval still stands, unless the message says that it is used up.
  A hook that changes a staged file also stops the commit: review the changed file.
- For a range or pull request review, which has nothing left to commit, use
  `verify`, then `consume`.
- A repository can have `senpai gate` as its Git pre-commit hook. It refuses each
  commit that `senpai commit` did not prepare. Never pass it with `--no-verify`.
- A correction after approval invalidates it. A passing test suite does not
  renew an approval. Executable evidence follows your workflow's freshness
  contract; approval alone is not a reason to rerun it.

## Technical-plan documents

Present the single technical plan through the document gate. Its approval
authorizes the listed implementation scope directly, not a second planning phase:

```sh
senpai review-doc --criterion "<the question this document must answer>" --doc <path>
senpai verify-doc --doc <path>
senpai consume-doc --doc <path>
```

The page renders the document as a document: headings, paragraphs, tables and
code, with a heading outline in the sidebar. A comment names the **source range**
of the block it was written on, so a comment on a paragraph spanning lines 5-7
comes back as `start_line: 5, end_line: 7` and the agent edits the right place.
Fenced code is tokenized only when the fence names a language the reviewer
handles; anything else stays plain.

Apply the returned annotations, edit the document, and run `review-doc` again:
the approval is bound to a fingerprint of the exact text, so an edit after
approval invalidates it.

- `request-changes` — revise the document against every comment, then re-review.
- `approve` — the document is approved as written; `consume-doc` retires the
  approval once the next phase has used it.
- `cancelled` — the human withdrew. Stop.

When requested, this is the pre-implementation document approval used by your planning step. Do not add a
separate specification gate, mandatory walkthrough or competing chat confirmation.
If the page cannot be opened, report the failure and stop. No automatic unbound
chat fallback is permitted; a supported replacement requires explicit authorization.

## Commands

The client is the installed `senpai` binary, never a script in the repository under review. Call it by its absolute path (usually `~/.local/bin/senpai` or `~/.cargo/bin/senpai`, expanded; `command -v senpai` finds it); `senpai` below means that path.

- `review --criterion TEXT --repo ROOT [--paths a,b] [--staged c,d] [--base REF [--head REF] | --pr N] --recovery-dir PATH`
  opens the review, retains client-owned artifacts, and waits for a human decision.
- `review-doc --criterion TEXT --doc PATH --recovery-dir PATH` does the same for
  the technical plan.
- `answer --recovery-dir PATH [--question N --text TEXT [--change TEXT]]` waits for a question in that open review and answers it.
- `preflight --criterion TEXT --repo ROOT [--paths a,b] [--staged c,d] [--base REF [--head REF] | --pr N] [--guide PATH]`
  checks inputs and runs the checks without opening a review or changing an approval.
- `commit [--repo ROOT] --message TEXT` commits the approved state and retires the approval.
- `verify --repo ROOT [--paths a,b] [--staged c,d] [--base REF [--head REF] | --pr N]` checks the recorded
  approval against the current tree.
- `consume --repo ROOT [--base REF [--head REF] | --pr N]` retires the approval after the commit.

By default a review covers uncommitted changes against `HEAD`. `--base REF`
covers everything since the merge base with `REF`, committed and uncommitted,
as a pull request diff does. Adding `--head REF` reviews that commit range
alone; the working tree is ignored. Both need a single `--repo`. Pass the same
range flags to every later command. An approval is bound to the resolved merge
base, head commit and content, not to the ref names: a ref that moves so either
commit changes no longer verifies.

`--staged c,d` reviews the staged changes of those paths. Without `--paths`, nothing
else is in the review. It needs a single `--repo` and the bundled HTML reviewer, and
cannot be combined with a range.

`--pr N` (or a pull request URL) reviews a GitHub pull request: `gh pr view`
gives its base and head commits, which are reviewed as a commit range, and the
page shows the title, description and commits as context. Both commits must
already be local; if one is missing the command stops with the `git fetch` to
run. Every later command asks `gh` again, so a push to the pull request stops
`verify` passing, and a failing or missing `gh` fails the command closed.
senpai never fetches, comments or approves on GitHub. GitHub reports the base branch's current
tip, so a push to the base branch also needs a fetch before `verify` passes.
If `gh` is offline, `revoke --repo ROOT` without `--pr` still retires the
approval. Range and pull request reviews need the bundled HTML reviewer.

The bundled HTML reviewer puts every review in one local inbox that `senpai`
starts on demand; the client still blocks and returns the same result. An
interrupted, timed-out or killed client withdraws its item, and a stopped or
crashed inbox fails the review closed (exit 2). `senpai inbox` reopens the page, where the
review waits under **For you**;
`SENPAI_INBOX=0` gives a review its own one-off page instead. Inside Tern, a new
review opens the page in a browser block beside the agent's pane; inside Rex,
a split there shows the page through terminal-browser when it is installed; `SENPAI_SURFACE=browser` keeps the browser.
The terminal-browser split is the default when `REX_BLOCK` identifies the Rex
pane; `REX_SESSION` is not needed. If the delegate might lose that environment,
capture the original full pane ID before dispatch and pass it as `--rex-block`
to the review command. Do not guess from current focus. If the explicit target
fails, the item waits in the inbox without a browser fallback. When
terminal-browser is not on `PATH`, `SENPAI_TERMINAL_BROWSER` names its path.

The reviewer is any process that takes one JSON request argument and prints one
JSON result line. `TASK_REVIEW_REVIEWER` selects it and defaults to the bundled
HTML page.
