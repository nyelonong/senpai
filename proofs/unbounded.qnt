/// Properties A and C for the code with the fixes, for any number of steps with
/// 2 reviews, 2 runs of `senpai commit` and up to a million changes.
/// Checked with Apalache by check.sh.
///
/// The proof is by induction. `reason` is true at the start. When `reason` is
/// true and any one step happens, it is still true. So it is always true, and
/// it contains A and C. `anyState` is every state, not only those that senpai can
/// reach, and `oneStep` takes that one step.
module unbounded {
  import approval(
    FIXES = Set("page", "tree", "reportParent", "exactCommit", "newLine", "consumeFirst", "reviewId"),
    REMOVED = Set(),
    HAPPENS = Set("edit", "index", "otherCommit", "undo", "revoke", "removePhone", "damage", "timeout",
      "serviceStops", "error", "kill", "filter", "hook", "merge", "mixUp", "halfLine"),
    QUIET = false, CHANGES = 1000000, FILES = Set("A", "B", "A+x"), REVIEWS = Set(1, 2), COMMANDS = Set(11, 12)
  ).* from "./approval"

  pure val HAS_PAGE = Set("built", "open", "answered", "read", "decided")
  pure val USES_APPROVAL = Set("projectChecks", "checked", "staged", "hashed", "written", "ready", "gitGoesOn")
  pure val HAS_TREE = Set("written", "ready", "gitGoesOn")

  /// The person approved this content in review r, and that review is over.
  def isWord(r, content) = and {
    REVIEWS.contains(r), s.notes.word.get(r) == "approve",
    s.reviews.get(r).at == "ended", s.reviews.get(r).shown == content,
  }

  def reviewIsSound(r) = {
    val review = s.reviews.get(r)
    val word = s.notes.word.get(r)
    and {
      Set("new", "started", "snapshot").contains(review.at) implies review.shown == NO_CONTENT,
      review.shown == NO_CONTENT implies word == "",
      HAS_PAGE.contains(review.at) implies review.shown == review.snapshot,
      Set("new", "started", "snapshot", "built", "ended").contains(review.at) implies review.decision == "",
      review.at == "built" implies word == "",
      review.decision == "waiting" implies word == "",
      review.decision == "approve" implies word == "approve",
      review.at == "answered" and review.answer.says == "approve" and review.answer.review == r implies word == "approve",
      Set("read", "decided").contains(review.at) and review.answer.says == "approve" implies word == "approve",
    }
  }

  def commandIsSound(c) = {
    val command = s.commands.get(c)
    and {
      USES_APPROVAL.contains(command.at) implies isWord(command.review, command.snapshot),
      HAS_TREE.contains(command.at) implies command.tree == { files: command.snapshot.files, extra: false },
    }
  }

  val reason = and {
    REVIEWS.forall(r => reviewIsSound(r)),
    COMMANDS.forall(c => commandIsSound(c)),
    isApprovedNow implies isWord(s.ledger.entry.review, s.ledger.entry.content),
    onlyApproved,
  }

  // ---- One step from any state ---------------------------------------------

  pure val SOME_FILES = Set("A", "B", "A+x", "old", "")
  pure val SOMEBODY = Set(0, 1, 2)
  pure val REVIEW_AT = Set("new", "started", "snapshot", "built", "open", "answered", "read", "decided", "ended")
  pure val COMMAND_AT = Set("new", "snapshot", "projectChecks", "checked", "staged", "hashed", "written", "ready",
    "gitGoesOn", "committed", "compared", "ended")
  pure val DECISION = Set("", "waiting", "approve", "changes", "cancelled", "lost")
  pure val SAYS = Set("", "approve", "changes", "cancelled", "missing", "damaged")
  pure val WORD = Set("", "approve", "changes")
  pure val ENTRY = Set("none", "approved", "rejected", "superseded", "consumed", "error")

  var moment: str

  /// Any state at all. One old commit is enough: `reason` looks at one commit at
  /// a time, and without the others a step can only do more. It does not read
  /// `reportedOk`.
  action anyState = {
    nondet files = oneOf(SOME_FILES)
    nondet indexFiles = oneOf(SOME_FILES)
    nondet indexExtra = oneOf(Bool)
    nondet isMerging = oneOf(Bool)
    nondet newest = oneOf(Int)
    nondet headIs = oneOf(Int)
    nondet changes = oneOf(Int)
    nondet phoneAdded = oneOf(Bool)
    nondet nextNumber = oneOf(Int)
    nondet word = oneOf(REVIEWS.setOfMaps(WORD))
    nondet ended = oneOf(REVIEWS.powerset())

    nondet entryState = oneOf(ENTRY)
    nondet entryFiles = oneOf(SOME_FILES)
    nondet entryOn = oneOf(Int)
    nondet entryReview = oneOf(SOMEBODY)
    nondet halfLine = oneOf(Bool)

    nondet id = oneOf(Int)
    nondet treeFiles = oneOf(SOME_FILES)
    nondet treeExtra = oneOf(Bool)
    nondet parent = oneOf(Int)
    nondet isMerge = oneOf(Bool)
    nondet by = oneOf(COMMANDS.union(Set(NOBODY)))
    nondet review = oneOf(REVIEWS)
    nondet usedEnded = oneOf(Bool)

    nondet rAt = oneOf(REVIEWS.setOfMaps(REVIEW_AT))
    nondet rFiles = oneOf(REVIEWS.setOfMaps(SOME_FILES))
    nondet rOn = oneOf(REVIEWS.setOfMaps(Int))
    nondet shownFiles = oneOf(REVIEWS.setOfMaps(SOME_FILES))
    nondet shownOn = oneOf(REVIEWS.setOfMaps(Int))
    nondet number = oneOf(REVIEWS.setOfMaps(Int))
    nondet decision = oneOf(REVIEWS.setOfMaps(DECISION))
    nondet says = oneOf(REVIEWS.setOfMaps(SAYS))
    nondet about = oneOf(REVIEWS.setOfMaps(SOMEBODY))

    nondet cAt = oneOf(COMMANDS.setOfMaps(COMMAND_AT))
    nondet cFiles = oneOf(COMMANDS.setOfMaps(SOME_FILES))
    nondet cOn = oneOf(COMMANDS.setOfMaps(Int))
    nondet cReview = oneOf(COMMANDS.setOfMaps(SOMEBODY))
    nondet oldFiles = oneOf(COMMANDS.setOfMaps(SOME_FILES))
    nondet oldExtra = oneOf(COMMANDS.setOfMaps(Bool))
    nondet cTree = oneOf(COMMANDS.setOfMaps(SOME_FILES))
    nondet cExtra = oneOf(COMMANDS.setOfMaps(Bool))
    nondet made = oneOf(COMMANDS.setOfMaps(Int))
    all {
      moment' = "before",
      s' = {
        files: files, index: { files: indexFiles, extra: indexExtra }, isMerging: isMerging,
        commits: Set({ id: id, tree: { files: treeFiles, extra: treeExtra }, parent: parent, isMerge: isMerge,
          command: by, review: review, usedEnded: usedEnded }),
        newest: newest, head: headIs, reportedOk: Set(),
        ledger: { entry: { state: entryState, content: { files: entryFiles, onCommit: entryOn }, review: entryReview }, halfLine: halfLine },
        reviews: REVIEWS.mapBy(r => {
          at: rAt.get(r), snapshot: { files: rFiles.get(r), onCommit: rOn.get(r) },
          shown: { files: shownFiles.get(r), onCommit: shownOn.get(r) }, number: number.get(r),
          decision: decision.get(r), answer: { says: says.get(r), review: about.get(r) },
        }),
        commands: COMMANDS.mapBy(c => {
          at: cAt.get(c), snapshot: { files: cFiles.get(c), onCommit: cOn.get(c) }, review: cReview.get(c),
          oldIndex: { files: oldFiles.get(c), extra: oldExtra.get(c) },
          tree: { files: cTree.get(c), extra: cExtra.get(c) }, made: made.get(c),
        }),
        changes: changes, phoneAdded: phoneAdded, nextNumber: nextNumber,
        notes: { word: word, ended: ended },
      },
    }
  }

  /// The real start, for the first half of the proof.
  action start = all { init, moment' = "after" }

  action oneStep = any {
    all { moment == "before", reason, s' = s, moment' = "reason holds" },
    all { moment == "reason holds", step, moment' = "after" },
  }

  /// `anyState` really has every state: a step never leaves these sets.
  val isAnyState = and {
    SOME_FILES.contains(s.files), SOME_FILES.contains(s.index.files),
    ENTRY.contains(s.ledger.entry.state), SOME_FILES.contains(s.ledger.entry.content.files),
    SOMEBODY.contains(s.ledger.entry.review), s.notes.ended.subseteq(REVIEWS),
    s.commits.forall(c => SOME_FILES.contains(c.tree.files)),
    REVIEWS.forall(r => {
      val review = s.reviews.get(r)
      and {
        REVIEW_AT.contains(review.at), SOME_FILES.contains(review.snapshot.files), SOME_FILES.contains(review.shown.files),
        DECISION.contains(review.decision), SAYS.contains(review.answer.says), SOMEBODY.contains(review.answer.review),
        WORD.contains(s.notes.word.get(r)),
      }
    }),
    COMMANDS.forall(c => {
      val command = s.commands.get(c)
      and {
        COMMAND_AT.contains(command.at), SOME_FILES.contains(command.snapshot.files), SOMEBODY.contains(command.review),
        SOME_FILES.contains(command.oldIndex.files), SOME_FILES.contains(command.tree.files),
      }
    }),
  }

  val staysTrue = moment == "after" implies (reason and isAnyState)
  /// Must fail. It shows that a commit is among the steps that were tried.
  val nothingIsCommitted = moment == "after" implies s.commits.size() <= 1
}
