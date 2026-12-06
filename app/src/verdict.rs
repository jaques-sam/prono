//! What a scored survey says about the participant's own answer once the
//! correct answers are known: a check mark or a cross, and for a wrong
//! answer, the right one. The judging lives in `Answer::is_correct`; this
//! module words it and draws it, like [`crate::poll`].

use egui::{Color32, RichText};
use prono_api::{Answer, UserAnswer, same_name};

/// The color of a right answer, and of the correct answer shown after a wrong one.
pub const RIGHT: Color32 = Color32::from_rgb(46, 160, 67);
/// The color of a wrong answer.
pub const WRONG: Color32 = Color32::from_rgb(220, 53, 69);

const CHECK: &str = "✔";
const CROSS: &str = "❌";

/// How the participant's answer to one question compares with the correct one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verdict {
    /// Whether the answer is right.
    pub right: bool,
    /// The line about the participant's answer, with its mark.
    pub given: String,
    /// The correct answer, said only after a wrong answer.
    pub correct: Option<String>,
}

impl Verdict {
    /// `mine`, the answer `user` gave (none if they skipped the question),
    /// judged against `correct`.
    pub fn of(mine: Option<&Answer>, correct: &Answer) -> Self {
        let right = mine.is_some_and(|mine| mine.is_correct(correct));
        let mark = if right { CHECK } else { CROSS };
        let given = match mine {
            Some(mine) => format!("{mark} Your answer: {mine}"),
            None => format!("{mark} No answer"),
        };
        Self {
            right,
            given,
            correct: (!right).then(|| format!("Correct answer: {correct}")),
        }
    }
}

/// The answer `user` gave among the `answers` to a question, if any.
pub fn answer_of<'a>(answers: &'a [UserAnswer], user: &str) -> Option<&'a Answer> {
    answers
        .iter()
        .find(|found| same_name(&found.user, user))
        .map(|found| &found.answer)
}

/// Draws `verdict`: green when right, red when wrong with the correct answer
/// in green below it.
pub fn draw(ui: &mut egui::Ui, verdict: &Verdict) {
    let color = if verdict.right { RIGHT } else { WRONG };
    ui.label(RichText::new(&verdict.given).color(color).strong());
    if let Some(correct) = &verdict.correct {
        ui.label(RichText::new(correct).color(RIGHT).strong());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn poll(choice: &str) -> Answer {
        Answer::Poll(choice.into())
    }

    #[test]
    fn a_right_answer_gets_a_check_and_no_correction() {
        let verdict = Verdict::of(Some(&poll("Paris")), &poll("Paris"));
        assert!(verdict.right);
        assert_eq!(verdict.given, "✔ Your answer: Paris");
        assert_eq!(verdict.correct, None);
    }

    #[test]
    fn a_wrong_answer_gets_a_cross_and_the_correct_answer() {
        let verdict = Verdict::of(Some(&poll("Brussels")), &poll("Paris"));
        assert!(!verdict.right);
        assert_eq!(verdict.given, "❌ Your answer: Brussels");
        assert_eq!(verdict.correct.as_deref(), Some("Correct answer: Paris"));
    }

    #[test]
    fn a_skipped_question_is_wrong() {
        let verdict = Verdict::of(None, &poll("Paris"));
        assert!(!verdict.right);
        assert_eq!(verdict.given, "❌ No answer");
        assert_eq!(verdict.correct.as_deref(), Some("Correct answer: Paris"));
    }

    #[test]
    fn the_answer_of_a_user_is_found_by_name_ignoring_case() {
        let answers = [
            UserAnswer {
                user: "Ann Adams".into(),
                answer: poll("A"),
            },
            UserAnswer {
                user: "Sam Smith".into(),
                answer: poll("B"),
            },
        ];
        assert_eq!(answer_of(&answers, "sam smith"), Some(&poll("B")));
        assert_eq!(answer_of(&answers, "Bob Brown"), None);
    }
}
