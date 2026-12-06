//! The surveys shipped in `surveys/`, as fixtures for tests. They are
//! uploaded to a backend with `prono-cli`, never compiled into a binary.

use crate::{Answer, AnswerKind, Question, Survey};

/// The definition of [`starship`].
pub const STARSHIP_JSON: &str = include_str!("../../surveys/spacex_starship.json");
/// The definition of [`course`].
pub const COURSE_JSON: &str = include_str!("../../surveys/rust_course.json");

/// The definition of [`personal`], only a fixture: not shipped.
pub const PERSONAL_JSON: &str = r#"{
    "survey_id": 6,
    "title": "Team day",
    "description": "Are you coming to the team day?",
    "name_list": true,
    "personal_pass_phrases": true,
    "private_results": true,
    "questions": [
        {"question": "Are you coming?", "answer_type": "poll", "possible_answers": ["Yes", "No"]}
    ]
}"#;

/// A survey whose listed names each open it with a pass phrase of their own.
///
/// # Panics
///
/// Never: the test `the_shipped_surveys_parse` guarantees the definition is valid.
#[must_use]
pub fn personal() -> Survey {
    Survey::from_json(PERSONAL_JSON).expect("the personal survey is valid")
}

/// The Starship predictions survey.
///
/// # Panics
///
/// Never: the test `the_shipped_surveys_parse` guarantees the file is valid.
#[must_use]
pub fn starship() -> Survey {
    Survey::from_json(STARSHIP_JSON).expect("the Starship survey is valid")
}

/// The Rust course survey.
///
/// # Panics
///
/// Never: the test `the_shipped_surveys_parse` guarantees the file is valid.
#[must_use]
pub fn course() -> Survey {
    Survey::from_json(COURSE_JSON).expect("the course survey is valid")
}

/// A valid answer to `question`: the first option of a poll, a short text
/// otherwise.
///
/// # Panics
///
/// If `question` is a poll without options.
#[must_use]
pub fn answer_to(question: &Question) -> Answer {
    match question.kind {
        AnswerKind::Poll => Answer::Poll(question.possible_answers[0].clone()),
        _ => Answer::Text("No remarks".into()),
    }
}

/// A valid answer to every question of [`course`]. Change the ones a test
/// cares about.
#[must_use]
pub fn course_answers() -> Vec<Answer> {
    course().questions.iter().map(answer_to).collect()
}
