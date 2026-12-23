use std::cell::Cell;

use cucumber::{given, then, when};
use prono_api::Answer;
use prono_app::verdict::{RIGHT, WRONG};

use crate::fake_backend::{PASS_PHRASE, PRIVATE_QUIZ_ID, PRIVATE_QUIZ_TITLE, QUIZ_ID, QUIZ_TITLE};
use crate::world::World;

#[given(expr = "I answer the quiz as {string}")]
#[when(expr = "I answer the quiz as {string}")]
fn answer_quiz(world: &mut World, name: String) {
    world.answer_survey_as(&name, QUIZ_TITLE, PASS_PHRASE);
}

#[given(expr = "I answer the private quiz as {string}")]
fn answer_private_quiz(world: &mut World, name: String) {
    world.answer_survey_as(&name, PRIVATE_QUIZ_TITLE, PASS_PHRASE);
}

#[when("I start the private quiz")]
fn start_private_quiz(world: &mut World) {
    world.start_survey(PRIVATE_QUIZ_TITLE, PASS_PHRASE);
}

#[given(expr = "{string} already got {int} answers of the quiz right from another device")]
fn quiz_taken(world: &mut World, name: String, right: usize) {
    take_quiz(world, QUIZ_ID, &name, right);
}

#[given(expr = "{string} already got {int} answers of the private quiz right from another device")]
fn private_quiz_taken(world: &mut World, name: String, right: usize) {
    take_quiz(world, PRIVATE_QUIZ_ID, &name, right);
}

/// `name` answered survey `survey_id`, with the first `right` answers right.
fn take_quiz(world: &mut World, survey_id: u64, name: &str, right: usize) {
    let right = Cell::new(right);
    let device = format!("device-of-{name}");
    world
        .session()
        .backend
        .seed_answers(survey_id, name, &device, |question| {
            let correct = question
                .correct_answer
                .clone()
                .expect("a quiz question has a correct answer");
            if right.get() > 0 {
                right.set(right.get() - 1);
                return correct;
            }
            let wrong = question
                .possible_answers
                .iter()
                .map(|option| Answer::Poll(option.clone()))
                .find(|option| !option.is_correct(&correct));
            wrong.expect("a wrong option")
        });
}

#[then(expr = "I see the score {string}")]
fn sees_score(world: &mut World, line: String) {
    assert!(world.shows(&line), "no score \"{line}\"");
}

#[then(expr = "I see the score {string} below {string}")]
fn sees_score_below(world: &mut World, lower: String, higher: String) {
    assert!(
        world.shows_before(&higher, &lower),
        "\"{lower}\" does not follow \"{higher}\""
    );
}

#[then("I see no scores")]
fn sees_no_scores(world: &mut World) {
    assert!(!world.shows("Scores"), "scores are shown");
}

#[then(expr = "I see {string} in green")]
fn sees_in_green(world: &mut World, text: String) {
    assert_eq!(world.colors_of(&text), [RIGHT], "\"{text}\" is not shown in green");
}

#[then(expr = "I see {string} in red")]
fn sees_in_red(world: &mut World, text: String) {
    assert_eq!(world.colors_of(&text), [WRONG], "\"{text}\" is not shown in red");
}

#[then(expr = "I see the option {string} in green")]
fn sees_option_in_green(world: &mut World, option: String) {
    // Both questions list the option, only one of them has it as the correct answer.
    assert!(
        world.colors_of(&option).contains(&RIGHT),
        "option \"{option}\" is not shown in green"
    );
}

#[then(expr = "I see no {string} line")]
fn sees_no_line(world: &mut World, line: String) {
    assert!(!world.shows(&line), "\"{line}\" is shown");
}

#[then("I see no correct answers")]
fn sees_no_correct_answers(world: &mut World) {
    assert!(!world.shows("Correct answer"), "a correct answer is shown");
}
