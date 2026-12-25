# The approval rule of senpai

No sequence of events ends in "approved" and then in a commit, unless the person approved exactly the content that is committed.

`approval.qnt` is a model of this rule in [Quint](https://quint-lang.org). A checker goes through every
order of events that fits in the bounds below.

**The old code broke the rule.** "The old code" is senpai at commit 6e77fad. 15 trials on a real build
of it showed gaps. Eight of them ended in a commit that nobody approved: 1 to 6, 14 and 15. Number 12
ended in an approval that nobody gave. The other six broke a weaker promise, such as one commit for one
approval. Many needed another program that writes at an exact moment. Gaps 4 and 14 did not: a Git
filter or a `git merge` at any time after the approval was enough.

**The code closes all 15 now.** `gaps.sh` shows it on a real build, and `tests/black_box/promise.rs` has a
test for each one.

**With seven fixes, the model keeps the rule**, for any number of steps with 2 reviews and 2 commits.
The code does the same in another way, see [What the code does](#what-the-code-does).

This is a proof about the model, not about the code. The browser, Git and the file system are not
proven. Of the Rust code, only the small part in [What is proven about the code](#what-is-proven-about-the-code) is.

```sh
proofs/check.sh                     # the model, 18 minutes, 4 threads
proofs/check.sh --long              # also the second checker for all properties, 17 minutes more
proofs/check.sh gap                 # only the runs with this word in the name
cargo build --profile fast
proofs/gaps.sh target/fast/senpai   # the real program, 15 seconds; exit 1 when a gap is open
proofs/kani.sh                      # a part of the Rust code, 1 minute; exit 1 when a proof fails
```

`check.sh` needs Node, Python 3, and Java or Nix. quint puts the checkers into `~/.quint`, about 200 MB.
One checker runs at a time, and `limit.py` stops it when it uses more than 4 GB of memory. `check.sh`
exits with 0 when each run ends as expected, also when the expected end is a counterexample.
`gaps.sh` uses a private home, a private `SENPAI_HOME` and no
inbox. It needs `curl` and `python3`, and it ran on macOS only.

## Read the model

1. The properties are at the top of `approval.qnt`, after the switches.
2. The steps follow in the order of the old code: R1 to R10 for a review, C1 to C8 for a commit. Each one
   names its function in `src/` at commit 6e77fad.
3. The last part holds what can go wrong: edits, other commits, kills, errors.

| | Property | Name in the model |
| --- | --- | --- |
| A | A commit holds exactly what the person saw and approved, on the commit that it was compared with | `onlyApproved` |
| B | One approval gives at most one commit in a repository | `onlyOnce` |
| C | A step that fails, stops or gets a damaged answer never creates an approval | `noFalseApproval` |
| D | When nothing fails and the content stays the same, an approval leads to a commit | `commitFollows` |
| E | An approval that somebody ended is not used again | `endedStaysEnded` |
| F | A commit that breaks A is never reported as a success | `neverSilent` |

## What was checked

"Changes" is how often the world may change something: an edit, a commit, a revoke and so on. Kills,
errors and time limits have no limit.

| Code | What may happen | Bounds | States | Result |
| --- | --- | --- | --- | --- |
| old | anything | 1 or 2 changes | stops at the first case | A, B, C, E and F each break |
| old | the assumption below | 1 change, 2 reviews, 2 commits | 692,439 | A, B, C, E and F hold |
| old | the assumption below | 3 changes, 1 review, 1 commit | 136,672 | A, B, C, E and F hold |
| fixed | anything | 1 change, 2 reviews, 2 commits | 7,221,114 | A, B, C, E and F hold |
| fixed | anything | 3 changes, 1 review, 1 commit | 463,066 | A, B, C, E and F hold |
| both | nothing fails | no change, 1 review, 1 commit | 39 | D holds |

Two checkers looked at it:

| Checker | What it did | Result |
| --- | --- | --- |
| TLC | Every order of events within the bounds, and the runs with one guard or fix less | the table above, and the two lists below |
| Apalache | A proof by induction for A and C of the fixed code, in `unbounded.qnt` | both hold |
| Apalache | A, B, C, E and F again with 1 change, 1 review and 1 commit, for at most 18 steps. That is one whole review and commit without project checks | hold for the fixed code, and for the old code under the assumption |

The proof by induction has **no bound on the number of steps**. It still has bounds on the rest: 2
reviews, 2 runs of `senpai commit`, 4 different contents and a million changes. It fails, as it
should, without `page`, `tree`, `exactCommit` or `reviewId`. B, D, E and F have no such proof, only
the bounds of the table. With one commit, B cannot fail, so for B only the rows with 2 commits count.

### The assumption for the old code

Nobody else acts in two windows, and senpai is not killed and has no error in the second one:

- from the snapshot of a review until its page is built;
- from the snapshot of `senpai commit` (C1) until it wrote `consumed` (C8).

It also leaves out Git filters, hooks that change the index, an open merge, a half-written ledger line
and a service that mixes up two reviews. The gaps below are what happens without this assumption.

## The gaps of the old code

All of them are closed now. The numbers are those of `gaps.sh`. "Moment" means that another program must write at an exact time.

| # | What happens | Needs | Breaks | Fix |
| --- | --- | --- | --- | --- |
| 1 | The page shows B, the client took A. When A is back before the decision, A is approved and committed | moment | A, F | `page` |
| 2 | A new file mode between C2 and C4 is committed, because the hash in C4 leaves the mode out | moment | A, F | `tree` |
| 3 | Content that is there only while Git stages it is committed | moment | A, F | `tree` |
| 4 | A Git filter that is set after the approval changes a new file | access to `.git` or the attributes | A, F | `tree` |
| 5 | Another commit lands before `git commit`, and the approved tree undoes it | moment | A, F | `exactCommit` |
| 6 | The index changes after C5 wrote the tree. senpai exits with 2, but the commit exists | moment | A | `exactCommit` |
| 7 | A half-written ledger line swallows the next entry, so `revoke` says done and the approval stays | a full disk, or a kill during a write | E | `newLine` |
| 8 | senpai is killed after `git commit`, the commit is undone, and the approval works again | a kill and an undo | B | `consumeFirst` |
| 9 | Two `senpai commit` run at once, the first commit is undone, and the second one commits too | moment and an undo | B | `consumeFirst` |
| 10 | A `revoke` after C2 comes too late, and nobody says so | moment | E | `consumeFirst` |
| 11 | A killed `senpai commit` leaves its pass file, which opens the gate for the same tree after a `revoke` | a kill | not in the model | the gate ignores the pass of a process that is gone |
| 12 | The client takes a result that names another review | a wrong service | A, C | `reviewId` |
| 13 | `git commit` made the commit and then failed. senpai names no commit, and after an undo the approval works again | an error and an undo | B | `consumeFirst` |
| 14 | A merge that starts after the approval gets into the commit as a second parent, and senpai reports success | a `git merge` in between | A, F | `exactCommit` |
| 15 | The index changes between the last hash in C4 and the tree of C5. senpai commits it and reports success | moment | A, F | `tree` |

The gate as a pre-commit hook made gap 6 smaller and did not close it: Git reads the index again
after its hooks, so a later hook can still change what is committed. It still allows any tree while a
cherry-pick or revert is open.

Two more came from reading the old code. They have no trial and no place in the model:

- another reviewer than the page may not show a new file mode, so a person can approve it unseen there;
- the hash of a file did not see that the commit of a submodule changed. The tree in the approval sees it now.

## What each fix does in the model

The results hold for these exact conditions. A different version needs its own check.

| Fix | Condition |
| --- | --- |
| `page` | The person sees the same content that the client took a fingerprint of. The diff, the text view and the Markdown view come from the same bytes, or the reviewer hashes what it sends and refuses a difference. For a document, `text_fingerprint` of the shown bytes is enough. Pass the fingerprint of the client in a variable |
| `tree` | After C5 wrote the tree, its patch of each approved file equals the approved `patch_hash`, with the mode. The check reads the tree, not the files. A new file had a patch made from raw bytes in the old code, so with LFS or `autocrlf` the page and the snapshot must first use what Git would store |
| `exactCommit` | The commit has the tree of C5 and exactly one parent, the approved `HEAD`. `HEAD` moves only if it still is that commit, in one step: `git commit-tree TREE -p BASE`, then `git update-ref HEAD NEW BASE`. The first commit has no `-p`, and its old value is all zeros. An open merge is refused, and so is a tree without a change |
| `reportParent` | C7 reads the tree and the parents of the commit that C6 made, by its id, and not of `HEAD`. Needed only while `git commit` stays |
| `newLine` | Each entry is written as a new line, the entry and a new line, in one write. Empty lines are skipped already |
| `consumeFirst` | One lock for everybody who writes to the ledger: R1, R10, errors, `revoke`, `consume` and `commit`. Under the lock, `commit` reads the newest entry again, writes `consumed` and then commits. It refuses when that entry does not approve the same content, or comes from another review than the one in C2. The ledger names no review, so an entry needs a new field for this. It keeps the lock until its Git has ended, also when senpai is killed. It puts the approval back only when `HEAD` surely did not move. A `revoke` that waited for the lock then says that the approval was already used |
| `reviewId` | `submit_review` refuses a result that names another review |

`exactCommit` is a decision about the product: `commit-tree` runs no commit hook and ignores
`commit.gpgSign`. Without it, but with the other six and `git commit`, B, C, E and F still hold
(9,931,974 states, with 1 change, 2 reviews and 2 commits). Then a wrong commit can exist, and senpai says so.

## What the code does

The code keeps `git commit`, so the hooks and the signing of the person still run, and it does not
take the weaker version of the model either. Git calls its `reference-transaction` hook when the
commit exists and the branch is locked, but has not moved. senpai is that hook for its own commit. There
it reads the tree and the parents of the commit and the newest ledger entry, writes `consumed`, and lets the
branch move, or refuses. See `src/commit_hook.rs`, and `src/rule.rs` for the rule itself.

| Fix | The same as in the model | Different |
| --- | --- | --- |
| `page` | The page is built from the tree that the fingerprint names, and sends that fingerprint back | A custom reviewer may leave it out. Then only the check of the files before and after the review is left, as in the old code |
| `tree` | The tree of the index must be the approved tree | The approval holds the id of the tree, so no patch is compared |
| `exactCommit` | The branch moves only for a commit with the approved tree and parents, and only from the commit that it was on | An open merge is allowed when it was open at the review with the same parents. The page does not show it |
| `newLine` | A new entry never joins a half-written one | |
| `consumeFirst` | One lock for each write, and `consumed` is there before the branch moves | The lock ends before Git does. A new approval of the same content counts for a commit that already runs. An approval stays used when Git fails in that last step |
| `reviewId` | The client refuses the result of another review | |
| `reportParent` | A commit is reported by its id, also when a hook puts another commit on top | Its tree and parents are compared before the branch moves, not after |

Property D says that an approval leads to a commit. In the code it can also lead to no commit, when Git
would store what the last commit has already. Then the approval is used up and senpai lists no commit.

No checker looked at these differences. The tests and `gaps.sh` cover them, and the model does not.

## What is proven about the code

[Kani](https://model-checking.github.io/kani/) checks the real functions of `src/` for every input within a
bound. The proofs are in `src/rule.rs` and `src/ledger.rs`, behind `cfg(kani)`, so a
normal build does not contain them.

| Function | What holds | Bound |
| --- | --- | --- |
| `rule::decide` | It allows only when there is an approval, the page showed the approved content, the content is still the same, and the commit has the planned tree and parents. The page and the commit count only when the question names them | Each commit has at most 3 parents |
| `rule::decide` | When exactly one of these is missing, it refuses and names that one. When none is missing, it allows | Each commit has at most 3 parents |
| `ledger::word_of` | An entry is an approval only with exactly the producer, the state and the decision of one. A missing field or a field without text is none | Texts of at most 15 bytes. The longest right text has 14 |
| `ledger::word_of` | A used approval lets only the run go on that used it | Producer of 14 bytes, state of 8, run of 1 ASCII character |
| `ledger::newest_place` | The newest entry that names the repository is taken, never an older one | 3 entries, each with one repository. A name has 1 byte |

The last three together say: after `consumed`, `revoked` or any other newer entry for the repository, an
older approval does not count, within these bounds.

`decide` is proven with numbers in the place of the ids. It only asks if two ids are equal, so the kind of
id does not matter.

Not proven:

- Text to entry. A half-written line and the JSON of a reviewer (`parse_review_result`) are left to the
  tests. With 2 bytes of input, Kani already needed more than 4 GB.
- That the callers ask the right question: the fingerprints, the tree of a commit, the lock, the files.
- `newest_entry`, which takes the last line of the ledger without a look at the repository.
- `PyStr::display`, which the proof of the used approval replaces by a simple copy of the text.

To run it: `cargo install --locked kani-verifier`, then `cargo kani setup`. This downloads 120 MB and a
Rust toolchain, and takes about 1.7 GB of disk. `kani.sh` runs one proof at a time, and stops
it after 5 minutes or above 4 GB of memory. The largest one used 2 GB.

## Take one guard away

`check.sh` takes one guard away and expects a counterexample. It starts from the fixed code. Where a
fix would hide the guard, it starts without that fix or from the old code.

| Guard | Step | What breaks without it |
| --- | --- | --- |
| A new review ends the old approval | R1 | E |
| A decision reaches only the review of its token | R4 | C, after a restart gives the same number to another review |
| The access of a phone is read when the decision arrives | R5 | C |
| The first decision wins | R6 | C |
| A damaged or missing result is an error | R8 | C |
| The fingerprint is compared after the decision | R9 | nothing: C2 compares again. It protects who trusts the exit code of `senpai review` |
| The entry must be `approved` | C2 | A |
| The entry must have this fingerprint | C2 | A |
| Check again after the project checks | C3 | A with a new commit, E with a revoke |
| Hash the files after staging | C4 | A. With this guard, two changes are needed (gap 3) |
| No file outside the approval | C5 | A |
| Compare the commit with the tree | C7 | F |
| Consume the approval | C8 | B, after an undo |

Without one of the seven fixes, the fixed code breaks as in the table of gaps. `reportParent` matters
only without `exactCommit`.

## What this does not cover

- The browser and what the person really reads. Git, the file system, SHA-256.
- That the model says the same as the code. Two readers compared them, no tool did. Kani looks only at the
  functions in the table above, and not at the model.
- More changes, reviews or commits than the bounds.
- Two worktrees that share one ledger, more than one repository in one review, reviews of a range or a
  pull request, custom reviewers, and a commit with plain `git commit`.
- Reviews with `--staged`. Their content is the index, and `senpai commit` takes another path for them.
- Plans and documents. They have the same steps R1 to R10 and end in no commit.
- Questions and "take back" in `src/talk.rs`: they write no decision.

The service can lose, delay and repeat messages, stop and start empty. Only gap 12 lets it send the
result of another review. Apart from that it does not lie in the model. A program in its place could
say "approve" when nobody decided, or show the person something else. Its socket is in a folder with
mode 0700 and both sides refuse another user, so such a program could also write the ledger or run
`git commit` itself.
