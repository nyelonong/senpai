//! The approval rule, without any I/O. The client before it records an
//! approval, `verify`, `commit`, the gate and the check inside Git's own commit
//! all ask `decide`, so there is one place that can allow something.

#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
pub enum Word {
    Missing,
    OtherProducer,
    Ended,
    OtherDecision,
    Approved,
    UsedByThisCommand,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Commit<'a, Id> {
    pub tree: &'a Id,
    pub parents: &'a [Id],
}

pub struct Commits<'a, Id> {
    pub planned: Commit<'a, Id>,
    pub real: Commit<'a, Id>,
}

pub struct Question<'a, Id> {
    pub word: Word,
    pub shown: Option<&'a Id>,
    pub approved: &'a Id,
    pub now: &'a Id,
    pub commit: Option<Commits<'a, Id>>,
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
        Some(Commits { planned, real }) if planned.tree != real.tree => Err(Refusal::OtherTree),
        Some(Commits { planned, real }) if planned.parents != real.parents => Err(Refusal::OtherParents),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORDS: [Word; 6] =
        [Word::Missing, Word::OtherProducer, Word::Ended, Word::OtherDecision, Word::Approved, Word::UsedByThisCommand];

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
                    commit: Some(Commits {
                        planned: Commit { tree: &planned_tree, parents: &planned_parents[..1] },
                        real: Commit { tree: &real_tree, parents: &real_parents[..1 + usize::from(bit(5))] },
                    }),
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

#[cfg(kani)]
mod proofs {
    use super::*;

    const MOST_PARENTS: usize = 3;

    /// Not a plain number: slices of numbers are compared as bytes, which is slower to prove.
    #[derive(Clone, Copy, PartialEq, kani::Arbitrary)]
    struct Id(u32);

    #[derive(kani::Arbitrary)]
    struct Parents {
        ids: [Id; MOST_PARENTS],
        count: usize,
    }

    impl Parents {
        fn as_slice(&self) -> &[Id] {
            kani::assume(self.count <= MOST_PARENTS);
            &self.ids[..self.count]
        }
    }

    #[derive(kani::Arbitrary)]
    struct Facts {
        word: Word,
        shown: Option<Id>,
        approved: Id,
        now: Id,
        is_commit: bool,
        trees: [Id; 2],
        planned: Parents,
        real: Parents,
    }

    impl Facts {
        fn answer(&self) -> Result<(), Refusal> {
            decide(&Question {
                word: self.word,
                shown: self.shown.as_ref(),
                approved: &self.approved,
                now: &self.now,
                commit: self.is_commit.then(|| Commits {
                    planned: Commit { tree: &self.trees[0], parents: self.planned.as_slice() },
                    real: Commit { tree: &self.trees[1], parents: self.real.as_slice() },
                }),
            })
        }

        fn has_approval(&self) -> bool {
            self.word == Word::Approved || self.word == Word::UsedByThisCommand
        }

        fn page_showed_it(&self) -> bool {
            self.shown.is_none() || self.shown == Some(self.approved)
        }

        fn has_same_parents(&self) -> bool {
            let mut same = self.planned.count == self.real.count;
            for place in 0..MOST_PARENTS {
                same &= place >= self.planned.count || self.planned.ids[place] == self.real.ids[place];
            }
            same
        }
    }

    #[kani::proof]
    #[kani::unwind(5)]
    fn allows_only_when_each_condition_holds() {
        let facts: Facts = kani::any();
        kani::assume(facts.answer().is_ok());
        assert!(facts.has_approval());
        assert!(facts.page_showed_it());
        assert!(facts.now == facts.approved);
        assert!(!facts.is_commit || facts.trees[0] == facts.trees[1]);
        assert!(!facts.is_commit || facts.has_same_parents());
        kani::cover!(!facts.is_commit && facts.shown.is_none(), "allowed without a page and without a commit");
        kani::cover!(facts.is_commit && facts.planned.count == MOST_PARENTS, "a merge is allowed");
    }

    #[kani::proof]
    #[kani::unwind(6)]
    fn one_missing_condition_refuses_and_is_named() {
        let facts: Facts = kani::any();
        let answer = facts.answer();
        let missing = [
            (!facts.has_approval(), Refusal::Word(facts.word)),
            (!facts.page_showed_it(), Refusal::ShownOther),
            (facts.now != facts.approved, Refusal::ChangedSince),
            (facts.is_commit && facts.trees[0] != facts.trees[1], Refusal::OtherTree),
            (facts.is_commit && !facts.has_same_parents(), Refusal::OtherParents),
        ];
        let count = missing.iter().filter(|(is_missing, _)| *is_missing).count();
        kani::assume(count <= 1);
        for (is_missing, refusal) in missing {
            assert!(!is_missing || answer == Err(refusal));
        }
        assert!(count == 1 || answer.is_ok());
        kani::cover!(matches!(answer, Err(Refusal::Word(_))), "only the approval is missing");
        kani::cover!(answer == Err(Refusal::ShownOther), "only the page differs");
        kani::cover!(answer == Err(Refusal::ChangedSince), "only the content changed");
        kani::cover!(answer == Err(Refusal::OtherTree), "only the tree differs");
        kani::cover!(answer == Err(Refusal::OtherParents), "only the parents differ");
    }
}
