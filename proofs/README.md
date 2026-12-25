# The approval rule of senpai

No sequence of events ends in "approved" and then in a commit, unless the person approved exactly the content that is committed.

**Nothing is proven yet.** This page prepares a formal model: the parts, the properties and the
guards that the model must have. `gaps.sh` already shows 12 cases on a real senpai where the rule,
or one of the properties below, does not hold. Three need no lucky moment: 4, 7 and 12.

```sh
cargo build --profile fast
proofs/gaps.sh target/fast/senpai   # about 10 seconds; exit 1 while a gap is open
```

The script uses a private home, a private `SENPAI_HOME` and no inbox. It needs `curl` and `python3`,
and it ran on macOS only. To write at an exact moment, it puts a `git` first in `PATH` that stands for
another program.

## Who takes part

| Actor | What it holds | Where in the code |
| --- | --- | --- |
| Person | The page that they look at, and one decision for each review | `assets/`, `src/tui.rs` |
| Client, `senpai review` | The snapshot, the answer, the entry to write | `command_review` in `src/commands.rs` |
| Reviewer process | The content that the page shows | `build_payload` in `src/html.rs`, `submit_review` in `src/inbox.rs` |
| Service, `senpai serve` | The open reviews and the first decision of each, only in memory | `Session` in `src/html.rs`, `serve_connection` in `src/inbox.rs` |
| Phone | A key that can be removed at any time | `Phones::signed_in` in `src/phone.rs` |
| Ledger | Lines of JSON. Readers use the newest line that is valid | `src/ledger.rs` |
| Committer, `senpai commit` | The approval, the snapshot, the old index, the written tree | `command_commit` in `src/commit.rs` |
| World | Files, index and `HEAD`. It can change them at any moment | no code: editors, agents, Git |

"Content" means the reviewed files with their modes, plus the commit that they are compared with.
The fingerprint in `collect_snapshot` (`src/snapshot.rs`) covers both.

States of a ledger entry: `approved`, `rejected` (changes or a new plan wanted), `cancelled`,
`superseded` (a new review or `revoke`), `consumed` (committed or `consume`) and `error`.
Only `approved` can lead to a commit.

## Steps

Anything in "World" can happen between two steps. Each process can stop or be killed between two steps.

| # | Step | Where |
| --- | --- | --- |
| R1 | A review writes `superseded`, which ends the approval before it | `command_review` |
| R2 | It takes the snapshot, runs the project checks and compares again | `review_snapshot`, `check_before_review` |
| R3 | The reviewer process reads the files a second time and builds the page | `build_payload`, `build_document_payload` |
| R4 | The service queues the review under a new random token | `serve_connection`, `"submit"` |
| R5 | A decision arrives. From a phone, its access is read after the last byte | `decide`, `decide_value`, `act_from_phone` |
| R6 | The first decision stays. Later ones get "not waiting" | `Session::decide` |
| R7 | The service sends the result on the connection of that review | `serve_connection`, `submit_review` |
| R8 | The client reads the result strictly | `run_reviewer`, `parse_review_result`, `validate_decision_semantics` |
| R9 | For an approval, it takes the snapshot again and compares | `command_review` |
| R10 | It writes `approved` with the fingerprint of R2, or `rejected`, `cancelled`, `error` | `append_ledger` |
| R11 | It tells the page how it ended. This decides nothing | `outcome::tell` |
| C1 | `commit` finds the newest entry of this checkout and takes a snapshot | `newest_for`, `command_commit` |
| C2 | The entry must be `approved` for this fingerprint | `approval_state` |
| C3 | If project checks ran, it repeats C1 and C2 | `run_checks`, `command_commit` |
| C4 | It keeps the old index, stages the files and hashes them again | `Prepared::new`, `check_staged`, `stage` |
| C5 | It writes the tree and looks for files outside the approval. It compares content only for `--staged` files | `check_tree` |
| C6 | It writes the tree id to the pass file and runs `git commit`. The hook compares the two | `Prepared::commit`, `command_gate` |
| C7 | It compares the tree of the commit with the tree of C5 | `Prepared::commit` |
| C8 | It writes `consumed` | `command_commit` |

What else can end a review: the page closes (only without the inbox, `begin_close`), a time limit
(`end_at_limits`), the client goes away (`on_disconnect`), or the service stops. A new service starts
empty (`run_service`), so an old page reaches nothing.

- A plan or document has the same steps R1 to R11, with one file (`command_review_doc`). Its approval
  leads to `verify-doc` and `consume-doc`, and to no commit.
- Questions and "take back" (`src/talk.rs`) are about questions only. A decision cannot be taken back,
  and no question or answer writes a decision or the ledger. The model can leave them out.

## Properties

| | In one sentence | Today |
| --- | --- | --- |
| A | Each commit that `senpai commit` makes holds exactly the content that the person saw and approved, on the commit that it was compared with | broken by 1 to 6 |
| B | One approval gives at most one commit | broken by 8 and 9 |
| C | A step that fails, stops or gets a damaged answer never creates an approval | no gap found |
| D | When nothing fails and the person approves content that stays the same, the commit becomes possible | to check |
| E | An approval that a later entry ended cannot be used again | broken by 7, 10 and 11 |
| F | A commit that breaks A is never reported as a success | broken by 1 to 5 |

E and F are not in the rule. They are here because the guards R1, C7 and C8 exist for them.

## Guards to remove, one at a time

The model must find a counterexample for each row. The last column is a guess until the model ran.

| Guard | Step | Expected to break |
| --- | --- | --- |
| The new review ends the old approval | R1 | E |
| A decision reaches only the review of its token | R4, R5 | A, after a restart gives the same number to another review |
| The access of a phone is read when the decision arrives | R5 | C |
| The first decision wins | R6 | A |
| A damaged or missing result is an error | R8 | C |
| The fingerprint is compared after the decision | R9 | maybe nothing in A: C2 compares again. It protects who trusts the exit code of `review` |
| The entry must be `approved` | C2 | A, C |
| The entry must have this fingerprint | C2 | A |
| Snapshot and ledger again after the project checks | C3 | A, E |
| Hash the files after staging | C4 | A, when content changes once and stays changed |
| No file outside the approval | C4, C5 | A |
| The hook compares the tree with the pass | C6 | A. Without the hook, F still holds through C7 |
| The commit is compared with the tree | C7 | F |
| The approval is consumed | C8 | B, but only when someone undoes the commit, because the fingerprint holds `HEAD` |

The check of the review id in `parse_review_result` is only for custom reviewers. With the inbox,
`submit_review` writes the id of its own review into the result, so that check can never fail (gap 12).

## What a service that lies could do

The model lets the service lose, delay and repeat messages, stop at any moment and restart empty.
It does not let it lie. A program that takes the place of the service could:

- say "approve" when nobody decided. The client has no proof that a person clicked;
- give the decision of one review to another one;
- show the person other content than the reviewer process sent.

It could not make the client approve content that differs from its own snapshot, because the client
compares and writes the ledger itself. The socket is in a folder with mode 0700, and both sides refuse
another user. So the service must be trusted as much as any program of the same user, and such a
program can also write the ledger or run `git commit` directly.

## Gaps in senpai today

The numbers are those of `gaps.sh`. "Moment" means that another program must write at an exact time.

| # | What happens | Needs | Smallest fix |
| --- | --- | --- | --- |
| 1 | The page shows B, the client took A. When A is back before the decision, A is approved and committed | moment | Give the reviewer the fingerprint of the client in a variable. It hashes the patches that it shows and refuses another result |
| 2 | A new file mode between C2 and C4 is committed, because the hash in C4 leaves the mode out | moment | In `check_tree`, compare the patch of the written tree with the approved `patch_hash` of each file |
| 3 | Content that is there only while Git stages it is committed | moment | same as 2 |
| 4 | A Git filter that is set after the approval changes a new file | access to `.git` or the attributes | same as 2; a repository with a wanted filter, such as LFS, also needs the filtered content in the patch of a new file |
| 5 | Another commit lands before `git commit`, and the approved tree undoes it | moment | After the commit, compare its parent with the approved baseline and report it, as C7 does for the tree |
| 6 | The index changes before `git commit`. senpai exits with 2, but the commit exists. With the gate as pre-commit hook, nothing is committed | moment, no hook | Commit from a private copy of the index, or keep it and correct the message, which blames a Git hook |
| 7 | A half-written ledger line swallows the next entry, so `revoke` says done and the approval stays | a full disk or a kill during a write | Start a new line when the file does not end with one |
| 8 | senpai is killed after `git commit`, the commit is undone, and the approval works again | a kill and an undo | Write `consumed` before `git commit`, and put the approval back when the commit fails |
| 9 | Two `senpai commit` run at once, the first commit is undone, and the second one commits too | moment and an undo | same as 8, with a file lock around the check and the write |
| 10 | A `revoke` after C2 comes too late, and nobody says so | moment | same as 9 |
| 11 | A killed `senpai commit` leaves its pass file, which opens the gate for the same tree after a `revoke` | a kill | Write the process id into the pass, and ignore the pass of a process that is gone |
| 12 | The client takes a result that names another review | a wrong service | Compare the id in `submit_review` |

Gap 1 also exists for documents by reading the code: `build_document_payload` reads the file again.
This was not tried. For a document, `text_fingerprint` on the bytes that the page shows is enough.

A first trial of the fix for 2 and 3: for a changed, deleted, binary and renamed file and a new mode,
`git diff` gave the same patch for the files and for the tree that was written from them.

## What this does not cover

The browser, what the person really reads, Git itself, the file system, SHA-256, two worktrees that
share one ledger, more than one repository in one review, reviews of a range or a pull request (their
commit is made by hand), custom reviewers, and a commit with plain `git commit`.
