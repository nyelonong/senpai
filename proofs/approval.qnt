/// The approval rule of senpai. The README explains how to read and run this.
///
/// The model is the code of today plus switches. OFF names each guard that is
/// switched off. A guard whose name starts with "fix" does not exist in the
/// code yet, so for the code of today all of those are OFF.
module approval {
  const OFF: Set[str]        // guards that are switched off
  const HAPPENS: Set[str]    // what may go wrong, see the last part
  const QUIET: bool          // nobody else acts while a window is open
  const CHANGES: int         // how often the world changes something
  const FILES: Set[str]      // "A", "B", and "A+x": A with another file mode
  const REVIEWS: Set[int]    // 1, 2
  const COMMANDS: Set[int]   // 11, 12: runs of `senpai commit`

  // ---- Properties ----------------------------------------------------------

  /// A. A commit holds exactly what the person saw and approved.
  val onlyApproved = ours.forall(c => isApproved(c))

  /// B. One approval gives at most one commit.
  val onlyOnce = s.commits.indices().forall(i => s.commits.indices().forall(j =>
    (i != j and s.commits[i].command != NOBODY and s.commits[j].command != NOBODY)
      implies s.commits[i].review != s.commits[j].review))

  /// C. Only the approval of a person creates an approval.
  val noFalseApproval =
    s.ledger.entry.state == "approved" implies s.word.get(s.ledger.entry.review) == "approve"

  /// E. An approval that a later entry ended is never used again.
  val endedStaysEnded = and {
    s.ledger.entry.state == "approved" implies s.ledger.entry.review == s.counts,
    ours.forall(c => c.approvalCounted),
  }

  /// F. A commit that breaks A is never reported as a success.
  val neverSilent = ours.forall(c => c.reportedOk implies isApproved(c))

  /// D. When nothing fails, an approval of unchanged content leads to a commit.
  temporal commitFollows =
    (REVIEWS.forall(r => weakFair(reviewStep(r), s)) and COMMANDS.forall(c => weakFair(commandStep(c), s)))
      implies always(s.word.get(1) == "approve" implies eventually(s.commits.length() > 1))

  val ours = s.commits.indices().map(i => s.commits[i]).filter(c => c.command != NOBODY)
  def isApproved(c) = and {
    s.word.get(c.review) == "approve",
    c.tree == { files: s.reviews.get(c.review).shown.files, extra: false },
    c.parent == s.reviews.get(c.review).shown.onCommit,
  }

  // ---- State ---------------------------------------------------------------

  /// The reviewed files with their modes, and the commit they are compared with.
  /// The fingerprint in src/snapshot.rs stands for this.
  type Content = { files: str, onCommit: int }
  /// What Git stores. `extra`: it also holds a file that is not in the review.
  type Tree = { files: str, extra: bool }
  type Commit = {
    tree: Tree, parent: int, command: int, review: int,
    approvalCounted: bool, reportedOk: bool,
  }
  type Entry = { state: str, content: Content, review: int, command: int }
  type Review = {
    at: str, snapshot: Content, shown: Content,
    number: int,                         // its place in the list of the service
    decision: str,                       // what the service holds for it
    answer: { says: str, review: int },  // what the client got
  }
  type Command = { at: str, snapshot: Content, review: int, oldIndex: Tree, tree: Tree }
  type State = {
    files: str, index: Tree, head: int, commits: List[Commit],
    ledger: { entry: Entry, halfLine: bool },
    reviews: int -> Review, commands: int -> Command,
    changes: int, phoneAdded: bool, nextNumber: int,
    // Only the properties read these two. No step decides with them.
    word: int -> str,   // the first decision of the person that arrived
    counts: int,        // the review whose approval counts now
  }
  var s: State

  pure val NOBODY = 0
  pure val NO_CONTENT: Content = { files: "", onCommit: -1 }
  pure val NO_TREE: Tree = { files: "", extra: false }
  pure val NO_ENTRY: Entry = { state: "none", content: NO_CONTENT, review: NOBODY, command: NOBODY }
  pure val NO_ANSWER = { says: "", review: NOBODY }
  pure val NEW_REVIEW: Review = { at: "new", snapshot: NO_CONTENT, shown: NO_CONTENT, number: 0, decision: "", answer: NO_ANSWER }
  pure val NEW_COMMAND: Command = { at: "new", snapshot: NO_CONTENT, review: NOBODY, oldIndex: NO_TREE, tree: NO_TREE }

  action init = s' = {
    files: "A", index: { files: "old", extra: false }, head: 0,
    commits: [{ tree: { files: "old", extra: false }, parent: -1, command: NOBODY, review: NOBODY, approvalCounted: true, reportedOk: false }],
    ledger: { entry: NO_ENTRY, halfLine: false },
    reviews: REVIEWS.mapBy(_ => NEW_REVIEW), commands: COMMANDS.mapBy(_ => NEW_COMMAND),
    changes: 0, phoneAdded: true, nextNumber: 1,
    word: REVIEWS.mapBy(_ => ""), counts: NOBODY,
  }

  // ---- Small helpers -------------------------------------------------------

  pure def on(guard) = not(OFF.contains(guard))
  pure def can(event) = HAPPENS.contains(event)
  val now: Content = { files: s.files, onCommit: s.head }

  /// Readers skip a line that is not valid JSON, so an entry that is written
  /// behind half a line is lost with it. read_entries in src/ledger.rs
  pure def write(ledger, entry) =
    { entry: if (ledger.halfLine and not(on("fixNewLine"))) ledger.entry else entry, halfLine: false }

  def setReview(r, review) = s.reviews.set(r, review)
  def setCommand(c, command) = s.commands.set(c, command)
  pure def ended(review) = { ...NEW_REVIEW, at: "ended", shown: review.shown }
  pure def entryOf(state, content, r) = { state: state, content: content, review: r, command: NOBODY }

  /// The two windows: from the snapshot to the page (R2 to R3), and from the
  /// last snapshot to the end of `senpai commit` (C1 or C3 to C8).
  val windowOwners = REVIEWS.filter(r => s.reviews.get(r).at == "snapshot")
    .union(COMMANDS.filter(c => IN_WINDOW.contains(s.commands.get(c).at)))
  pure val IN_WINDOW = Set("snapshot", "checked", "staged", "hashed", "written", "claimed", "committed", "compared")
  def mayAct(who) = QUIET implies windowOwners.subseteq(Set(who))

  // ---- senpai review -------------------------------------------------------

  /// R1. End the approval before this one. command_review, src/commands.rs
  action R1_endOldApproval(r) = {
    val review = s.reviews.get(r)
    val old = s.ledger.entry
    all {
      review.at == "new", mayAct(r),
      s' = { ...s,
        reviews: setReview(r, { ...review, at: "started" }),
        ledger: if (on("endOldApproval")) write(s.ledger, entryOf("superseded", old.content, old.review)) else s.ledger,
        counts: NOBODY },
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
      if (on("fixPage") and now != review.snapshot) failReview(r)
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

  /// R5 and R6. A decision arrives from the page of review r. The person can
  /// send any decision at any time, twice, late, or from a page that is old,
  /// so this covers messages that are repeated or delayed.
  /// decide, src/html.rs; act_from_phone, src/inbox.rs; Session::decide, src/html.rs
  action R5_R6_decisionArrives(r, decision, isFromPhone, target) = {
    val page = s.reviews.get(r)
    val review = s.reviews.get(target)
    val hasAccess = isFromPhone implies s.phoneAdded
    val isFirst = review.decision == "waiting"
    all {
      page.shown != NO_CONTENT,
      if (on("token")) target == r else page.number == review.number or target == r,
      on("phoneAccess") implies hasAccess,
      isFirst or (not(on("firstWins")) and Set("approve", "changes").contains(review.decision)),
      s' = { ...s,
        reviews: setReview(target, { ...review, decision: decision }),
        word: if (hasAccess and target == r and s.word.get(r) == "") s.word.set(r, decision) else s.word },
    }
  }

  /// R7. The service sends the result to the client, or it gets lost or damaged.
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
  /// parse_review_result, src/result.rs
  action R8_readResult(r) = {
    val review = s.reviews.get(r)
    val isDamaged = Set("missing", "damaged").contains(review.answer.says)
    all {
      review.at == "answered", mayAct(r),
      if (or { isDamaged and on("strictResult"), on("fixReviewId") and review.answer.review != r }) failReview(r)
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
      if (review.answer.says == "approve" and on("compareAgain") and now != review.snapshot) failReview(r)
      else s' = { ...s, reviews: setReview(r, { ...review, at: "decided" }) },
    }
  }

  /// R10. Write the decision with the content of R2. append_ledger, src/ledger.rs
  /// R11, which tells the page how it ended, decides nothing and has no action.
  action R10_writeDecision(r) = {
    val review = s.reviews.get(r)
    val isApproval = review.answer.says == "approve"
    all {
      review.at == "decided", mayAct(r),
      s' = { ...s,
        reviews: setReview(r, ended(review)),
        ledger: write(s.ledger, entryOf(if (isApproval) "approved" else "rejected", review.snapshot, r)),
        counts: if (isApproval) r else NOBODY },
    }
  }

  /// An error at any step writes an "error" entry. command_review, src/commands.rs
  action failReview(r) = s' = { ...s,
    reviews: setReview(r, ended(s.reviews.get(r))),
    ledger: write(s.ledger, entryOf("error", NO_CONTENT, r)),
    counts: NOBODY }

  // ---- senpai commit -------------------------------------------------------

  /// C1. Take a snapshot of what is there now. command_commit, src/commit.rs
  action C1_takeSnapshot(c) = all {
    s.commands.get(c).at == "new", mayAct(c),
    s' = { ...s, commands: setCommand(c, { ...NEW_COMMAND, at: "snapshot", snapshot: now }) },
  }

  def entryAllows(content) = and {
    s.ledger.entry.review != NOBODY,
    on("mustBeApproved") implies s.ledger.entry.state == "approved",
    on("fingerprint") implies s.ledger.entry.content == content,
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
        if (on("checkAgain") and not(isSame)) NEW_COMMAND
        else { ...command, at: "checked", review: if (on("checkAgain")) s.ledger.entry.review else command.review }) },
    }
  }

  /// C4, first half. Git stores the reviewed files. A Git filter can change
  /// what it stores. Prepared::stage, src/commit.rs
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

  /// The hash leaves the file mode out. hash_working_path, src/snapshot.rs
  pure def bytes(files) = if (files == "A+x") "A" else files

  /// C4, second half. Hash the files again. Prepared::stage, src/commit.rs
  action C4_hashAgain(c) = {
    val command = s.commands.get(c)
    all {
      command.at == "staged", mayAct(c),
      if (on("hashAgain") and bytes(s.files) != bytes(command.snapshot.files)) failCommand(c)
      else s' = { ...s, commands: setCommand(c, { ...command, at: "hashed" }) },
    }
  }

  /// C5. Write the tree and check it. check_tree, src/commit.rs
  action C5_writeTree(c) = {
    val command = s.commands.get(c)
    all {
      command.at == "hashed", mayAct(c),
      if (or { on("noExtraFile") and s.index.extra, on("fixTree") and s.index.files != command.snapshot.files }) failCommand(c)
      else s' = { ...s, commands: setCommand(c, { ...command, at: "written", tree: s.index }) },
    }
  }

  /// Fix for C8: check the ledger once more and write "consumed" before the
  /// commit, both under one file lock.
  action C6_consumeFirst(c) = {
    val command = s.commands.get(c)
    val entry = s.ledger.entry
    all {
      on("fixConsumeFirst"), command.at == "written", mayAct(c),
      if (not(entryAllows(command.snapshot)) or entry.review != command.review) failCommand(c)
      else s' = { ...s,
        commands: setCommand(c, { ...command, at: "claimed" }),
        ledger: write(s.ledger, { ...entry, state: "consumed", command: c }),
        counts: NOBODY },
    }
  }

  /// C6. Git commits the index as it is at this moment, on the HEAD of this
  /// moment. With the gate as pre-commit hook, the index must be the tree of C5.
  /// With "fixExactCommit" it commits the tree of C5, and moves HEAD only from
  /// the commit that was compared. Prepared::commit and command_gate, src/commit.rs
  action C6_commit(c) = {
    val command = s.commands.get(c)
    val tree = if (on("fixExactCommit")) command.tree else s.index
    val isRefused = or {
      on("gateHook") and s.index != command.tree and not(on("fixExactCommit")),
      on("fixExactCommit") and s.head != command.snapshot.onCommit,
      tree == s.commits[s.head].tree,  // Git: nothing to commit
    }
    all {
      command.at == if (on("fixConsumeFirst")) "claimed" else "written", mayAct(c),
      if (isRefused) failCommand(c)
      else s' = { ...s,
        commits: s.commits.append({
          tree: tree, parent: s.head, command: c, review: command.review, reportedOk: false,
          approvalCounted: command.at == "claimed" or s.counts == command.review }),
        head: s.commits.length(),
        commands: setCommand(c, { ...command, at: "committed" }) },
    }
  }

  /// C7. Compare the commit with the tree of C5. A difference is an error that
  /// names the commit. Prepared::commit, src/commit.rs
  action C7_compareCommit(c) = {
    val command = s.commands.get(c)
    val i = s.commits.indices().filter(i => s.commits[i].command == c).fold(0, (_, i) => i)
    val commit = s.commits[i]
    val isOk = and {
      on("compareCommit") implies commit.tree == command.tree,
      on("fixReportParent") implies commit.parent == command.snapshot.onCommit,
    }
    all {
      command.at == "committed", mayAct(c),
      s' = { ...s,
        commits: s.commits.replaceAt(i, { ...commit, reportedOk: isOk }),
        commands: setCommand(c, { ...command, at: "compared" }) },
    }
  }

  /// C8. The approval is used up. command_commit, src/commit.rs
  action C8_consume(c) = {
    val command = s.commands.get(c)
    val isWritten = on("consume") and not(on("fixConsumeFirst"))
    all {
      command.at == "compared", mayAct(c),
      s' = { ...s,
        commands: setCommand(c, { ...NEW_COMMAND, at: "ended" }),
        ledger: if (isWritten) write(s.ledger, entryOf("consumed", command.snapshot, command.review)) else s.ledger,
        counts: if (on("fixConsumeFirst")) s.counts else NOBODY },
    }
  }

  /// Before the commit, a failure puts the old index back, and the approval
  /// stays. Prepared::restore, src/commit.rs
  action failCommand(c) = {
    val command = s.commands.get(c)
    val isOurs = command.at == "claimed" and s.ledger.entry.command == c
    s' = { ...s,
      index: command.oldIndex,
      commands: setCommand(c, { ...NEW_COMMAND, at: "ended" }),
      ledger: if (isOurs) write(s.ledger, entryOf("approved", command.snapshot, command.review)) else s.ledger,
      counts: if (isOurs) command.review else s.counts }
  }

  // ---- What can go wrong ---------------------------------------------------

  action worldChanges = all {
    s.changes < CHANGES, mayAct(NOBODY),
    any {
      all { can("edit"), nondet f = oneOf(FILES); all { f != s.files, change({ ...s, files: f }) } },
      all { can("index"), nondet f = oneOf(FILES); change({ ...s, index: { ...s.index, files: f } }) },
      all { can("index"), change({ ...s, index: { ...s.index, extra: true } }) },
      all { can("otherCommit"), nondet f = oneOf(FILES); change({ ...s,
        commits: s.commits.append({ tree: { files: f, extra: false }, parent: s.head, command: NOBODY, review: NOBODY, approvalCounted: true, reportedOk: false }),
        head: s.commits.length() }) },
      all { can("undo"), nondet i = oneOf(s.commits.indices()); all { i < s.head, change({ ...s, head: i }) } },
      all { can("revoke"), change({ ...s, counts: NOBODY,
        ledger: write(s.ledger, { ...s.ledger.entry, state: "superseded" }) }) },
      all { can("removePhone"), s.phoneAdded, change({ ...s, phoneAdded: false }) },
    },
  }
  action change(after) = s' = { ...after, changes: s.changes + 1 }

  pure val DONE = Set("new", "ended")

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
    s' = { ...s, nextNumber: 1, reviews: s.reviews.keys().mapBy(r => {
      val review = s.reviews.get(r)
      if (review.decision == "") review else { ...review, decision: "lost" }
    }) },
  }

  action reviewFails(r) = all {
    can("error"), not(DONE.contains(s.reviews.get(r).at)), mayAct(r), failReview(r),
  }
  action commandFails(c) = all {
    can("error"), Set("staged", "hashed", "written", "claimed").contains(s.commands.get(c).at), failCommand(c),
  }

  /// kill -9 or a power cut. `isWriting`: it leaves half a line in the ledger.
  action reviewIsKilled(r, isWriting) = {
    val review = s.reviews.get(r)
    all {
      can("kill"), review.at != "ended",
      if (isWriting) can("halfLine") and Set("new", "decided").contains(review.at) else review.at != "new",
      s' = { ...s, reviews: setReview(r, ended(review)), ledger: { ...s.ledger, halfLine: s.ledger.halfLine or isWriting } },
    }
  }
  action commandIsKilled(c, isWriting) = {
    val at = s.commands.get(c).at
    all {
      can("kill"), not(DONE.contains(at)),
      IN_WINDOW.contains(at) and QUIET implies can("killInWindow"),
      isWriting implies and { can("halfLine"), at == if (on("fixConsumeFirst")) "written" else "compared" },
      s' = { ...s, commands: setCommand(c, { ...NEW_COMMAND, at: "ended" }), ledger: { ...s.ledger, halfLine: s.ledger.halfLine or isWriting } },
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
    C4_hashAgain(c), C5_writeTree(c), C6_consumeFirst(c), C6_commit(c), C7_compareCommit(c), C8_consume(c),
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
    worldChanges, serviceStops,
  }
}
