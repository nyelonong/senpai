/// Property A for the code with the fixes, without a bound on the number of
/// steps: `reason` is true at the start, each step keeps it true, and it
/// contains property A.
module unbounded {
  import approval(
    OFF = Set(),
    HAPPENS = Set("edit", "index", "otherCommit", "undo", "revoke", "removePhone", "filter", "mixUp",
      "damage", "timeout", "serviceStops", "error", "kill", "halfLine"),
    QUIET = false, CHANGES = 1000000, FILES = Set("A", "B", "A+x"), REVIEWS = Set(1, 2), COMMANDS = Set(11, 12)
  ).* from "./approval"

  pure val HAS_PAGE = Set("built", "open", "answered", "read", "decided")
  pure val USES_APPROVAL = Set("projectChecks", "checked", "staged", "hashed", "written", "claimed")

  def isWord(r, content) = and {
    REVIEWS.contains(r), s.word.get(r) == "approve",
    s.reviews.get(r).at == "ended", s.reviews.get(r).shown == content,
  }

  val reason = and {
    REVIEWS.forall(r => {
      val review = s.reviews.get(r)
      and {
        review.at != "ended" and not(HAS_PAGE.contains(review.at)) implies review.shown == NO_CONTENT,
        review.shown == NO_CONTENT implies s.word.get(r) == "",
        HAS_PAGE.contains(review.at) implies review.shown == review.snapshot,
        Set("new", "started", "snapshot", "built", "ended").contains(review.at) implies review.decision == "",
        review.at == "built" implies s.word.get(r) == "",
        review.decision == "waiting" implies s.word.get(r) == "",
        review.decision == "approve" implies s.word.get(r) == "approve",
        review.at == "answered" and review.answer == { says: "approve", review: r } implies s.word.get(r) == "approve",
        Set("read", "decided").contains(review.at) and review.answer.says == "approve" implies s.word.get(r) == "approve",
      }
    }),
    s.ledger.entry.state == "approved" implies isWord(s.ledger.entry.review, s.ledger.entry.content),
    COMMANDS.forall(c => {
      val command = s.commands.get(c)
      and {
        USES_APPROVAL.contains(command.at) implies isWord(command.review, command.snapshot),
        Set("written", "claimed").contains(command.at) implies command.tree == { files: command.snapshot.files, extra: false },
      }
    }),
    onlyApproved,
  }
}
