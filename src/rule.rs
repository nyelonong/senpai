//! The approval rule, without any I/O. The client before it records an
//! approval, `verify`, `commit`, the gate and the check inside Git's own commit
//! all ask `decide`, so there is one place that can allow something.

/// What the newest ledger entry about a repository says. A review that has just
/// been decided, and has no entry yet, says `Approved` when the person approved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Word {
    Missing,
    OtherProducer,
    /// Rejected, cancelled, taken back, failed, or used by another commit.
    Ended,
    OtherDecision,
    Approved,
    /// Used by the running command, which has not committed this repository yet.
    UsedByThisCommand,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Commit<'a, Id> {
    pub tree: &'a Id,
    pub parents: &'a [Id],
}

pub struct Question<'a, Id> {
    pub word: Word,
    /// None when a reviewer does not say what it showed.
    pub shown: Option<&'a Id>,
    pub approved: &'a Id,
    pub now: &'a Id,
    /// The commit that belongs to `now`, and the one that Git is about to make.
    pub commit: Option<(Commit<'a, Id>, Commit<'a, Id>)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Refusal {
    Word(Word),
    ShownOther,
    ChangedSince,
    OtherTree,
    OtherParents,
}

pub fn decide<Id: PartialEq>(question: &Question<Id>) -> Result<(), Refusal> {
    match question.word {
        Word::Approved | Word::UsedByThisCommand => {}
        word => return Err(Refusal::Word(word)),
    }
    if question.shown.is_some_and(|shown| shown != question.approved) {
        return Err(Refusal::ShownOther);
    }
    if question.now != question.approved {
        return Err(Refusal::ChangedSince);
    }
    match &question.commit {
        Some((planned, real)) if planned.tree != real.tree => Err(Refusal::OtherTree),
        Some((planned, real)) if planned.parents != real.parents => Err(Refusal::OtherParents),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORDS: [Word; 6] =
        [Word::Missing, Word::OtherProducer, Word::Ended, Word::OtherDecision, Word::Approved, Word::UsedByThisCommand];

    /// Every combination of two values in each place.
    #[test]
    fn only_the_same_content_with_an_approval_is_allowed() {
        let mut allowed = 0;
        for word in WORDS {
            for bits in 0u32..1 << 9 {
                let bit = |place: u32| (bits >> place & 1) as u8;
                let (shown, approved, now) = (bit(0), bit(1), bit(2));
                let (planned_parents, real_parents) = ([bit(3), 0], [bit(4), bit(5)]);
                let (planned_tree, real_tree) = (bit(6), bit(7));
                let question = Question {
                    word,
                    shown: (bit(8) == 1).then_some(&shown),
                    approved: &approved,
                    now: &now,
                    commit: Some((
                        Commit { tree: &planned_tree, parents: &planned_parents[..1] },
                        Commit { tree: &real_tree, parents: &real_parents[..1 + usize::from(bit(5))] },
                    )),
                };
                let is_right = matches!(word, Word::Approved | Word::UsedByThisCommand)
                    && (bit(8) == 0 || shown == approved)
                    && now == approved
                    && planned_tree == real_tree
                    && bit(5) == 0
                    && planned_parents[0] == real_parents[0];
                assert_eq!(decide(&question).is_ok(), is_right, "{word:?} {bits:b}");
                allowed += usize::from(is_right);
            }
        }
        assert!(allowed > 0);
    }
}
