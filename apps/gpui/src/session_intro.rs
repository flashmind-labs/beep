//! The question over the start screen's field, a new one each time it opens.

use std::cell::RefCell;

use gpui_kit::SharedString;

const SENTENCES: &[&str] = &[
    "What are we building today?",
    "What should we make next?",
    "Got an idea worth trying?",
    "Where should we start today?",
    "What have you been thinking about?",
    "What would you like to create?",
    "What needs a fresh pair of eyes?",
    "Which idea should we try first?",
    "What can we bring to life?",
    "What would make today a good day?",
    "What is the next small step?",
    "What should we figure out together?",
    "What is waiting to be built?",
    "What would you love to finish?",
    "What is on your mind today?",
    "Which loose end should we pick up?",
    "What is worth a closer look?",
    "What should we take apart first?",
    "What could work a little better?",
    "What is the bug of the day?",
    "What is keeping that test red?",
    "What should this button do?",
    "What is the smallest useful version?",
    "What would you change about this?",
    "What should we sketch out first?",
    "Which rough edge needs some care?",
    "What could we make simpler?",
    "What is ready for another pass?",
    "What would you like to understand?",
    "What is hiding in that error?",
    "What should we try a different way?",
    "What is the interesting part?",
    "What would happen if we tried?",
    "What is missing from the picture?",
    "What is your next experiment?",
    "Which question should we chase?",
    "What have you been meaning to fix?",
    "What is almost working?",
    "What deserves a little polish?",
    "What should feel better to use?",
    "What would make this click?",
    "What is the first thing to test?",
    "What is the idea behind the idea?",
    "What is worth starting over?",
    "What could we learn by making it?",
    "What should we put on the screen?",
    "What would you like to automate?",
    "What is taking too many steps?",
    "What can we get working today?",
    "What is ready to leave the notebook?",
    "What should we turn into a prototype?",
    "What is the next piece of the puzzle?",
    "What would make this more useful?",
    "What are you curious about today?",
    "What should we follow through on?",
    "Which idea keeps coming back?",
    "What could use a second look?",
    "What is one thing we can improve?",
    "What should we explore together?",
    "What shall we build from here?",
];

#[derive(Default)]
struct Deck {
    left: Vec<&'static str>,
    last: &'static str,
}

impl Deck {
    /// Deals every sentence once before any comes again, and none twice in a row.
    fn next(&mut self) -> &'static str {
        if self.left.is_empty() {
            self.left = SENTENCES.to_vec();
            fastrand::shuffle(&mut self.left);
            if self.left.last() == Some(&self.last) {
                let end = self.left.len() - 1;
                self.left.swap(0, end);
            }
        }

        self.last = self.left.pop().unwrap_or(SENTENCES[0]);
        self.last
    }
}

thread_local! {
    static DECK: RefCell<Deck> = RefCell::default();
}

pub fn next_intro() -> SharedString {
    DECK.with_borrow_mut(|deck| deck.next()).into()
}

#[cfg(test)]
mod tests {
    use super::{Deck, SENTENCES};
    use std::collections::HashSet;

    #[test]
    fn deals_every_sentence_before_any_comes_again() {
        let mut deck = Deck::default();
        let mut before = "";
        for _ in 0..3 {
            let mut seen = HashSet::new();
            for _ in SENTENCES {
                let next = deck.next();
                assert_ne!(next, before);
                before = next;
                seen.insert(next);
            }
            assert_eq!(seen.len(), SENTENCES.len());
        }
    }
}
