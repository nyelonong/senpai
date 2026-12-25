/// The approval rule of senpai. README.md explains how to run it and what it shows.
///
/// How to read Quint: `s` is the whole state. An action says when it can happen
/// and what `s` is after it, written as s'. `all { }` needs each line to be
/// true, `any { }` picks one line, and `nondet x = oneOf(S)` picks any x of S.
/// The checker tries each choice in each order.
///
/// The model is the code of today plus switches. FIXES names the fixes that are
/// on, and none of them is in the code yet. REMOVED names guards of today that
/// are taken out, to see what they protect.
module approval {
  const FIXES: Set[str]
  const REMOVED: Set[str]
  const GATE: bool           // `senpai gate` is the pre-commit hook
  const HAPPENS: Set[str]    // what may go wrong, see the last part
  const QUIET: bool          // nobody else acts while a window is open
  const CHANGES: int         // how often the world may change something
  const FILES: Set[str]      // "A", "B", and "A+x": A with another file mode
  const REVIEWS: Set[int]    // 1, 2
  const COMMANDS: Set[int]   // 11, 12: runs of `senpai commit`

  // ---- Properties ----------------------------------------------------------

  /// A. A commit holds exactly what the person saw and approved.
  val onlyApproved = ours.forall(c => isApproved(c))

  /// B. One approval gives at most one commit.
  val onlyOnce = ours.forall(c => ours.forall(d => c.id != d.id implies c.review != d.review))

  /// C. Only the approval of a person creates an approval.
  val noFalseApproval = isApprovedNow implies s.notes.word.get(s.ledger.entry.review) == "approve"

  /// E. An approval that somebody else ended is not in the ledger any more, and
  /// no commit uses it.
  val endedStaysEnded = and {
    isApprovedNow implies not(s.notes.ended.contains(s.ledger.entry.review)),
    ours.forall(c => not(c.usedEnded)),
  }

  /// F. A commit that breaks A is never reported as a success.
  val neverSilent = ours.forall(c => c.reportedOk implies isApproved(c))

  /// D. When nothing fails, an approval of unchanged content leads to a commit.
  temporal commitFollows =
    (REVIEWS.forall(r => weakFair(reviewStep(r), s)) and COMMANDS.forall(c => weakFair(commandStep(c), s)))
      implies always(s.notes.word.get(1) == "approve" implies eventually(s.newest > 0))

  /// The commits that a `senpai commit` made.
  val ours = s.commits.keys().map(id => s.commits.get(id)).filter(c => c.command != NOBODY)
  val isApprovedNow = s.ledger.entry.state == "approved"
  def isApproved(c) = and {
    s.notes.word.get(c.review) == "approve",
    c.tree == { files: s.reviews.get(c.review).shown.files, extra: false },
    c.parent == s.reviews.get(c.review).shown.onCommit,
    not(c.isMerge),
  }

  // ---- State ---------------------------------------------------------------

  /// The reviewed files with their modes, and the commit they are compared with.
  /// The fingerprint in src/snapshot.rs stands for this.
  type Content = { files: str, onCommit: int }
  /// What Git stores. `extra`: it also holds a file that is not in the review.
  type Tree = { files: str, extra: bool }
  type Commit = {
    id: int, tree: Tree, parent: int, isMerge: bool,
    command: int, review: int, usedEnded: bool, reportedOk: bool,
  }
  /// The ledger of today does not name the review. The model does, so that the
  /// properties can follow an approval. No step of today decides with it.
  type Entry = { state: str, content: Content, review: int }
  type Review = {
    at: str, snapshot: Content, shown: Content,
    number: int,                         // its place in the list of the service
    decision: str,                       // what the service holds for it
    answer: { says: str, review: int },  // what the client got
  }
  type Command = { at: str, snapshot: Content, review: int, oldIndex: Tree, tree: Tree }
  type State = {
    files: str, index: Tree, isMerging: bool,
    commits: int -> Commit, newest: int, head: int,
    ledger: { entry: Entry, halfLine: bool },
    reviews: int -> Review, commands: int -> Command,
    changes: int, phoneAdded: bool, nextNumber: int,
    // For the properties only. No step decides with a note.
    notes: {
      word: int -> str,   // the first decision of the person that arrived
      ended: Set[int],    // reviews whose approval somebody else ended
    },
  }
  var s: State

  pure val NOBODY = 0
  pure val NO_CONTENT: Content = { files: "", onCommit: -1 }
  pure val NO_TREE: Tree = { files: "", extra: false }
  pure val NEW_REVIEW: Review = { at: "new", snapshot: NO_CONTENT, shown: NO_CONTENT, number: 0, decision: "", answer: { says: "", review: NOBODY } }
  pure val NEW_COMMAND: Command = { at: "new", snapshot: NO_CONTENT, review: NOBODY, oldIndex: NO_TREE, tree: NO_TREE }
  pure def byOthers(id, files, parent) = {
    id: id, tree: { files: files, extra: false }, parent: parent, isMerge: false,
    command: NOBODY, review: NOBODY, usedEnded: false, reportedOk: false,
  }

  action init = s' = {
    files: "A", index: { files: "old", extra: false }, isMerging: false,
    commits: Set(0).mapBy(_ => byOthers(0, "old", -1)), newest: 0, head: 0,
    ledger: { entry: { state: "none", content: NO_CONTENT, review: NOBODY }, halfLine: false },
    reviews: REVIEWS.mapBy(_ => NEW_REVIEW), commands: COMMANDS.mapBy(_ => NEW_COMMAND),
    changes: 0, phoneAdded: true, nextNumber: 1,
    notes: { word: REVIEWS.mapBy(_ => ""), ended: Set() },
  }

  // ---- Small helpers -------------------------------------------------------

  pure def fixed(name) = FIXES.contains(name)
  pure def guard(name) = not(REMOVED.contains(name))
  pure def can(event) = HAPPENS.contains(event)
  val now: Content = { files: s.files, onCommit: s.head }
  def setReview(r, review) = s.reviews.set(r, review)
  def setCommand(c, command) = s.commands.set(c, command)
  pure def endOf(review) = { ...NEW_REVIEW, at: "ended", shown: review.shown }
  pure val ENDED_COMMAND: Command = { ...NEW_COMMAND, at: "ended" }

  /// Readers skip a line that is not valid JSON, so an entry that is written
  /// behind half a line is lost with it. read_entries, src/ledger.rs
  pure def write(ledger, state, content, r) = {
    entry: if (ledger.halfLine and not(fixed("newLine"))) ledger.entry else { state: state, content: content, review: r },
    halfLine: false,
  }
  /// A new entry of `who` ends each approval that was recorded before.
  def endOthers(who) = { ...s.notes, ended: s.notes.ended.union(REVIEWS.filter(r => r != who and s.reviews.get(r).at == "ended")) }

  /// With the fix, one command holds a lock from C6_consumeFirst until it and
  /// its git ended. Whoever writes to the ledger waits for it.
  pure val HOLDS_LOCK = Set("ready", "gated", "gitGoesOn", "committed", "compared")
  def mayWrite(who) = fixed("consumeFirst") implies
    COMMANDS.forall(c => c == who or not(HOLDS_LOCK.contains(s.commands.get(c).at)))

  /// The two windows: from the snapshot to the page (R2 to R3), and from the
  /// last snapshot to the end of `senpai commit` (C1 or C3 to C8).
  pure val IN_WINDOW = Set("snapshot", "checked", "staged", "hashed", "written", "ready", "gated", "committed", "compared")
  val windowOwners = REVIEWS.filter(r => s.reviews.get(r).at == "snapshot")
    .union(COMMANDS.filter(c => IN_WINDOW.contains(s.commands.get(c).at)))
  def mayAct(who) = QUIET implies windowOwners.subseteq(Set(who))

  // ---- senpai review -------------------------------------------------------

  /// R1. End the approval before this one. command_review, src/commands.rs
  action R1_endOldApproval(r) = {
    val old = s.ledger.entry
    all {
      s.reviews.get(r).at == "new", mayAct(r), mayWrite(r),
      s' = { ...s,
        reviews: setReview(r, { ...NEW_REVIEW, at: "started" }),
        ledger: if (guard("endOldApproval")) write(s.ledger, "superseded", old.content, old.review) else s.ledger,
        notes: endOthers(r) },
    }
  }

  /// R2. Take the snapshot. The project checks run before it is final.
  /// review_snapshot, src/commands.rs; check_before_review, src/commit.rs
  action R2_takeSnapshot(r) = all {
    s.reviews.get(r).at == "started", mayAct(r),
    s' = { ...s, reviews: setReview(r, { ...s.reviews.get(r), at: "snapshot", snapshot: now }) },
  }

  /// R3. Another process reads the files again and builds the page.
  /// build_payload, src/html.rs
  action R3_buildPage(r) = {
    val review = s.reviews.get(r)
    all {
      review.at == "snapshot", mayAct(r),
      if (fixed("page") and now != review.snapshot) failReview(r)
      else s' = { ...s, reviews: setReview(r, { ...review, at: "built", shown: now }) },
    }
  }

  /// R4. The service puts it in the list, with a number and a secret token.
  /// serve_connection "submit", src/inbox.rs
  action R4_queue(r) = all {
    s.reviews.get(r).at == "built", mayAct(r),
    s' = { ...s,
      reviews: setReview(r, { ...s.reviews.get(r), at: "open", number: s.nextNumber, decision: "waiting" }),
      nextNumber: s.nextNumber + 1 },
  }

  /// R5 and R6. The page of review r sends a decision, and it reaches review
  /// `target`. Example: the page of review 1 is old, the service started again,
  /// and review 2 has the number of review 1 now. The person can send any
  /// decision at any time, twice or late, so no message needs to be repeated
  /// or delayed on its own.
  /// decide and Session::decide, src/html.rs; act_from_phone, src/inbox.rs
  action R5_R6_decisionArrives(r, decision, isFromPhone, target) = {
    val page = s.reviews.get(r)
    val review = s.reviews.get(target)
    val hasAccess = isFromPhone implies s.phoneAdded
    all {
      page.shown != NO_CONTENT,
      target == r or (not(guard("token")) and page.number == review.number),
      guard("phoneAccess") implies hasAccess,
      review.decision == "waiting" or (not(guard("firstWins")) and Set("approve", "changes").contains(review.decision)),
      s' = { ...s,
        reviews: setReview(target, { ...review, decision: decision }),
        notes: if (hasAccess and target == r and s.notes.word.get(r) == "") { ...s.notes, word: s.notes.word.set(r, decision) } else s.notes },
    }
  }

  /// R7. The result comes to the client of review r. `from` is the review that
  /// it is about: only a service with a fault sends the one of another review.
  /// Without a service, or with a broken line, it is "missing" or "damaged".
  /// serve_connection and submit_review, src/inbox.rs
  action R7_resultComes(r, says, from) = {
    val review = s.reviews.get(r)
    val sent = s.reviews.get(from).decision
    all {
      review.at == "open",
      from == r or can("mixUp"),
      or {
        says == sent and Set("approve", "changes", "cancelled").contains(sent),
        Set("missing", "damaged").contains(says) and can("damage") and from == r,
      },
      s' = { ...s, reviews: setReview(r, { ...review, at: "answered", answer: { says: says, review: from } }) },
    }
  }

  /// R8. Only a complete result that the client understands counts.
  /// submit_review, src/inbox.rs; parse_review_result, src/result.rs
  action R8_readResult(r) = {
    val review = s.reviews.get(r)
    val isDamaged = Set("missing", "damaged").contains(review.answer.says)
    all {
      review.at == "answered", mayAct(r),
      if (or { isDamaged and guard("strictResult"), fixed("reviewId") and review.answer.review != r }) failReview(r)
      else s' = { ...s, reviews: setReview(r, { ...review, at: "read",
        answer: { says: if (isDamaged) "approve" else review.answer.says, review: NOBODY } }) },
    }
  }

  /// R9. After an approval, compare the files with the snapshot again.
  /// command_review, src/commands.rs
  action R9_compareAgain(r) = {
    val review = s.reviews.get(r)
    all {
      review.at == "read", mayAct(r),
      if (review.answer.says == "approve" and guard("compareAgain") and now != review.snapshot) failReview(r)
      else s' = { ...s, reviews: setReview(r, { ...review, at: "decided" }) },
    }
  }

  /// R10. Write the decision with the content of R2. append_ledger, src/ledger.rs
  /// R11, which tells the page how it ended, decides nothing and has no action.
  action R10_writeDecision(r) = {
    val review = s.reviews.get(r)
    all {
      review.at == "decided", mayAct(r), mayWrite(r),
      s' = { ...s,
        reviews: setReview(r, endOf(review)),
        ledger: write(s.ledger, if (review.answer.says == "approve") "approved" else "rejected", review.snapshot, r),
        notes: endOthers(r) },
    }
  }

  /// An error in R2 to R10 writes an "error" entry. command_review, src/commands.rs
  action failReview(r) = all {
    mayWrite(r),
    s' = { ...s,
      reviews: setReview(r, endOf(s.reviews.get(r))),
      ledger: write(s.ledger, "error", NO_CONTENT, r),
      notes: endOthers(r) },
  }

  // ---- senpai commit -------------------------------------------------------

  /// C1. Take a snapshot of what is there now. command_commit, src/commit.rs
  action C1_takeSnapshot(c) = all {
    s.commands.get(c).at == "new", mayAct(c),
    s' = { ...s, commands: setCommand(c, { ...NEW_COMMAND, at: "snapshot", snapshot: now }) },
  }

  def entryAllows(content) = and {
    s.ledger.entry.review != NOBODY,
    guard("mustBeApproved") implies isApprovedNow,
    guard("fingerprint") implies s.ledger.entry.content == content,
  }

  /// C2. The newest entry must approve this content. A refused command can be
  /// started again. approval_state, src/ledger.rs
  action C2_checkApproval(c, hasProjectChecks) = {
    val command = s.commands.get(c)
    all {
      command.at == "snapshot", mayAct(c),
      s' = { ...s, commands: setCommand(c,
        if (not(entryAllows(command.snapshot))) NEW_COMMAND
        else { ...command, review: s.ledger.entry.review, at: if (hasProjectChecks) "projectChecks" else "checked" }) },
    }
  }

  /// C3. The project checks can take minutes, so look at both again.
  /// run_checks and command_commit, src/commit.rs
  action C3_checkApprovalAgain(c) = {
    val command = s.commands.get(c)
    val isSame = now == command.snapshot and entryAllows(command.snapshot)
    all {
      command.at == "projectChecks", mayAct(c),
      s' = { ...s, commands: setCommand(c,
        if (not(guard("checkAgain"))) { ...command, at: "checked" }
        else if (isSame) { ...command, at: "checked", review: s.ledger.entry.review }
        else NEW_COMMAND) },
    }
  }

  /// C4, first half. Keep the old index, then Git stores the reviewed files. A
  /// Git filter can change what it stores.
  /// Prepared::new and Prepared::stage, src/commit.rs
  action C4_stage(c, stored) = {
    val command = s.commands.get(c)
    all {
      command.at == "checked", mayAct(c),
      stored == s.files or can("filter"),
      s' = { ...s,
        index: { ...s.index, files: stored },
        commands: setCommand(c, { ...command, at: "staged", oldIndex: s.index }) },
    }
  }

  /// This hash leaves the file mode out, and the commit of a submodule.
  /// hash_working_path, src/snapshot.rs
  pure def bytes(files) = if (files == "A+x") "A" else files

  /// C4, second half. Hash the files again. Prepared::stage, src/commit.rs
  action C4_hashAgain(c) = {
    val command = s.commands.get(c)
    all {
      command.at == "staged", mayAct(c),
      if (guard("hashAgain") and bytes(s.files) != bytes(command.snapshot.files)) failCommand(c)
      else s' = { ...s, commands: setCommand(c, { ...command, at: "hashed" }) },
    }
  }

  /// C5. Write the tree and check it. check_tree, src/commit.rs
  action C5_writeTree(c) = {
    val command = s.commands.get(c)
    val isRefused = or {
      guard("noExtraFile") and s.index.extra,
      fixed("tree") and s.index.files != command.snapshot.files,
    }
    all {
      command.at == "hashed", mayAct(c),
      if (isRefused) failCommand(c)
      else s' = { ...s, commands: setCommand(c, { ...command, at: "written", tree: s.index }) },
    }
  }

  /// Fix for C8, nothing today. Take the lock, look at the ledger once more, and
  /// write "consumed" before the commit.
  action C6_consumeFirst(c) = {
    val command = s.commands.get(c)
    val entry = s.ledger.entry
    val isReady = { ...s, commands: setCommand(c, { ...command, at: "ready" }) }
    all {
      command.at == "written", mayAct(c), mayWrite(c),
      if (not(fixed("consumeFirst"))) s' = isReady
      else if (not(entryAllows(command.snapshot)) or entry.review != command.review) failCommand(c)
      else s' = { ...isReady, ledger: write(s.ledger, "consumed", entry.content, entry.review) },
    }
  }

  /// C6, the hook. The index must be the tree of C5. Git reads the index again
  /// after its hooks. command_gate, src/commit.rs
  action C6_gate(c) = {
    val command = s.commands.get(c)
    all {
      command.at == "ready", mayAct(c),
      if (GATE and not(fixed("exactCommit")) and s.index != command.tree) failCommand(c)
      else s' = { ...s, commands: setCommand(c, { ...command, at: "gated" }) },
    }
  }

  /// C6, the commit. `git commit` takes the index, HEAD and an open merge as they
  /// are at this moment, and another hook can change the index (`fromHook`). The
  /// fix commits the tree of C5 with one parent, and moves HEAD only from the
  /// commit that was compared. Prepared::commit, src/commit.rs
  action C6_commit(c, fromHook) = {
    val command = s.commands.get(c)
    val isExact = fixed("exactCommit")
    val tree = if (isExact) command.tree else { ...s.index, files: fromHook }
    val isRefused = or {
      isExact and s.head != command.snapshot.onCommit,
      not(s.isMerging and not(isExact)) and tree == s.commits.get(s.head).tree,  // nothing to commit
    }
    all {
      Set("gated", "gitGoesOn").contains(command.at), mayAct(c),
      fromHook == s.index.files or (can("hook") and not(isExact)),
      if (isRefused and command.at == "gitGoesOn") s' = { ...s, commands: setCommand(c, ENDED_COMMAND) }
      else if (isRefused) failCommand(c)
      else s' = { ...s,
        commits: s.commits.put(s.newest + 1, {
          id: s.newest + 1, tree: tree, parent: s.head, isMerge: s.isMerging and not(isExact),
          command: c, review: command.review, reportedOk: false,
          usedEnded: s.notes.ended.contains(command.review) }),
        newest: s.newest + 1, head: s.newest + 1,
        isMerging: s.isMerging and isExact,
        commands: setCommand(c, if (command.at == "gitGoesOn") ENDED_COMMAND else { ...command, at: "committed" }) },
    }
  }

  /// C7. Compare the commit with the tree of C5. A difference is an error that
  /// names the commit. Today this reads what HEAD is now. With "reportParent" it
  /// looks at the commit that C6 made, also at its parent. Prepared::commit, src/commit.rs
  action C7_compareCommit(c) = {
    val command = s.commands.get(c)
    val mine = s.commits.keys().filter(id => s.commits.get(id).command == c)
    val seen = if (fixed("reportParent")) mine else Set(s.head)
    val isOk = seen.forall(id => {
      val commit = s.commits.get(id)
      and {
        guard("compareCommit") implies commit.tree == command.tree,
        fixed("reportParent") implies commit.parent == command.snapshot.onCommit and not(commit.isMerge),
      }
    })
    all {
      command.at == "committed", mayAct(c),
      s' = { ...s,
        commits: s.commits.keys().mapBy(id => {
          val commit = s.commits.get(id)
          if (mine.contains(id)) { ...commit, reportedOk: isOk } else commit
        }),
        commands: setCommand(c, { ...command, at: "compared" }) },
    }
  }

  /// C8. The approval is used up. command_commit, src/commit.rs
  action C8_consume(c) = {
    val command = s.commands.get(c)
    all {
      command.at == "compared", mayAct(c),
      s' = { ...s,
        commands: setCommand(c, ENDED_COMMAND),
        ledger: if (guard("consume") and not(fixed("consumeFirst"))) write(s.ledger, "consumed", command.snapshot, command.review) else s.ledger },
    }
  }

  /// A failure before the commit puts the old index back, and the approval
  /// stays. With consumeFirst it writes the approval again.
  /// Prepared::restore, src/commit.rs
  action failCommand(c) = {
    val command = s.commands.get(c)
    val isConsumed = fixed("consumeFirst") and Set("ready", "gated").contains(command.at)
    s' = { ...s,
      index: command.oldIndex,
      commands: setCommand(c, ENDED_COMMAND),
      ledger: if (isConsumed) write(s.ledger, "approved", command.snapshot, command.review) else s.ledger }
  }

  // ---- What can go wrong ---------------------------------------------------

  /// Editors, agents, another person and other Git commands.
  action change(event, after) = all {
    can(event), s.changes < CHANGES, mayAct(NOBODY), after != s,
    s' = { ...after, changes: s.changes + 1 },
  }
  action filesChange(f) = change("edit", { ...s, files: f })
  action indexChanges(f) = change("index", { ...s, index: { ...s.index, files: f } })
  action otherFileIsStaged = change("index", { ...s, index: { ...s.index, extra: true } })
  action otherCommit(f) = change("otherCommit", { ...s,
    commits: s.commits.put(s.newest + 1, byOthers(s.newest + 1, f, s.head)), newest: s.newest + 1, head: s.newest + 1 })
  action commitIsUndone = change("undo", { ...s, head: s.commits.get(s.head).parent })
  action mergeStarts = change("merge", { ...s, isMerging: true })
  action phoneIsRemoved = change("removePhone", { ...s, phoneAdded: false })
  action revoke = all {
    mayWrite(NOBODY),
    change("revoke", { ...s, notes: endOthers(NOBODY),
      ledger: write(s.ledger, "superseded", s.ledger.entry.content, s.ledger.entry.review) }),
  }

  /// The page closes, a time limit ends, or the client goes away.
  /// begin_close and end_at_limits, src/html.rs; on_disconnect, src/inbox.rs
  action endWithoutDecision(r) = all {
    can("timeout"), s.reviews.get(r).decision == "waiting",
    s' = { ...s, reviews: setReview(r, { ...s.reviews.get(r), decision: "cancelled" }) },
  }

  /// The list lives in memory, so a new service starts empty and counts from 1.
  /// run_service, src/inbox.rs
  action serviceStops = all {
    can("serviceStops"),
    s' = { ...s, nextNumber: 1, reviews: REVIEWS.mapBy(r => {
      val review = s.reviews.get(r)
      if (review.decision == "") review else { ...review, decision: "lost" }
    }) },
  }

  action reviewFails(r) = all {
    can("error"), not(Set("new", "ended").contains(s.reviews.get(r).at)), mayAct(r), failReview(r),
  }

  /// An error after the commit skips C8, and today the approval stays.
  /// Prepared::commit and command_commit, src/commit.rs
  action commandFails(c) = {
    val command = s.commands.get(c)
    all {
      can("error"), mayAct(c),
      any {
        all { Set("staged", "hashed", "written", "ready", "gated").contains(command.at), failCommand(c) },
        all { Set("committed", "compared").contains(command.at), not(QUIET), s' = { ...s, commands: setCommand(c, ENDED_COMMAND) } },
      },
    }
  }

  /// kill -9. `isWriting`: it leaves half a line in the ledger.
  action reviewIsKilled(r, isWriting) = {
    val review = s.reviews.get(r)
    all {
      can("kill"), review.at != "ended",
      if (isWriting) can("halfLine") and mayWrite(r) and Set("new", "decided").contains(review.at) else review.at != "new",
      s' = { ...s, reviews: setReview(r, endOf(review)), ledger: { ...s.ledger, halfLine: s.ledger.halfLine or isWriting } },
    }
  }

  /// A git that runs already can go on and commit without senpai.
  action commandIsKilled(c, isWriting) = {
    val at = s.commands.get(c).at
    val writesAt = if (fixed("consumeFirst")) "written" else "compared"
    all {
      can("kill"), not(Set("new", "ended").contains(at)),
      QUIET implies not(IN_WINDOW.contains(at)),
      isWriting implies (can("halfLine") and at == writesAt and mayWrite(c)),
      s' = { ...s,
        commands: setCommand(c, if (at == "gated") { ...s.commands.get(c), at: "gitGoesOn" } else ENDED_COMMAND),
        ledger: { ...s.ledger, halfLine: s.ledger.halfLine or isWriting } },
    }
  }

  // ---- All steps -----------------------------------------------------------

  action reviewStep(r) = any {
    R1_endOldApproval(r), R2_takeSnapshot(r), R3_buildPage(r), R4_queue(r),
    nondet says = oneOf(Set("approve", "changes", "cancelled", "missing", "damaged"))
    nondet from = oneOf(REVIEWS)
    R7_resultComes(r, says, from),
    R8_readResult(r), R9_compareAgain(r), R10_writeDecision(r),
  }

  action commandStep(c) = any {
    C1_takeSnapshot(c),
    nondet hasProjectChecks = oneOf(Bool)
    C2_checkApproval(c, hasProjectChecks),
    C3_checkApprovalAgain(c),
    nondet stored = oneOf(FILES)
    C4_stage(c, stored),
    C4_hashAgain(c), C5_writeTree(c), C6_consumeFirst(c), C6_gate(c),
    nondet fromHook = oneOf(FILES.union(Set("old")))
    C6_commit(c, fromHook),
    C7_compareCommit(c), C8_consume(c),
  }

  action step = any {
    nondet r = oneOf(REVIEWS)
    any {
      reviewStep(r),
      nondet decision = oneOf(Set("approve", "changes"))
      nondet isFromPhone = oneOf(if (can("removePhone")) Bool else Set(false))
      nondet target = oneOf(REVIEWS)
      R5_R6_decisionArrives(r, decision, isFromPhone, target),
      endWithoutDecision(r), reviewFails(r),
      nondet isWriting = oneOf(Bool)
      reviewIsKilled(r, isWriting),
    },
    nondet c = oneOf(COMMANDS)
    any {
      commandStep(c), commandFails(c),
      nondet isWriting = oneOf(Bool)
      commandIsKilled(c, isWriting),
    },
    nondet f = oneOf(FILES)
    any { filesChange(f), indexChanges(f), otherCommit(f) },
    otherFileIsStaged, all { s.head > 0, commitIsUndone }, mergeStarts, phoneIsRemoved, revoke,
    serviceStops,
  }
}
