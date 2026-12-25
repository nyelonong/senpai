/// Property A for the code with the fixes, without a bound on the number of
/// steps. `reason` is true at the start, each step keeps it true, and it
/// contains property A. README.md says how to run it.
module unbounded {
  import approval(
    FIXES = Set("page", "tree", "reportParent", "exactCommit", "newLine", "consumeFirst", "reviewId"),
    REMOVED = Set(), GATE = false,
    HAPPENS = Set("edit", "index", "otherCommit", "undo", "revoke", "removePhone", "damage", "timeout",
      "serviceStops", "error", "kill", "filter", "hook", "merge", "mixUp", "halfLine"),
    QUIET = false, CHANGES = 1000000, FILES = Set("A", "B", "A+x"), REVIEWS = Set(1, 2), COMMANDS = Set(11, 12)
  ).* from "./approval"

  pure val HAS_PAGE = Set("built", "open", "answered", "read", "decided")
  pure val USES_APPROVAL = Set("projectChecks", "checked", "staged", "hashed", "written", "ready", "gated", "gitGoesOn")
  pure val HAS_TREE = Set("written", "ready", "gated", "gitGoesOn")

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
}
