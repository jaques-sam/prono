use cucumber::{given, then, when};
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable as _;

use crate::fake_backend::{
    CODE_OPTION, CODE_QUESTION, LONG_OPTION, LONG_QUESTION, LONG_TITLE, PASS_PHRASE, SHORT_QUESTION,
};
use crate::world::World;

#[given(expr = "I answer the long-question survey as {string}")]
#[when(expr = "I answer the long-question survey as {string}")]
fn answer_long(world: &mut World, name: String) {
    world.answer_survey_as(&name, LONG_TITLE, PASS_PHRASE);
}

/// The vertical position of the question and of the radio button `option`.
fn question_and_option(world: &World, question: &str, option: &str) -> (egui::Rect, egui::Rect) {
    let question = world
        .harness
        .query_by_label_contains(question)
        .unwrap_or_else(|| panic!("no question \"{question}\""))
        .rect();
    let option = world.harness.get_by_role_and_label(Role::RadioButton, option).rect();
    (question, option)
}

#[then("a long question is shown above its options")]
fn long_question_above(world: &mut World) {
    let (question, option) = question_and_option(world, LONG_QUESTION, LONG_OPTION);
    assert!(
        question.bottom() <= option.top(),
        "question {question:?}, option {option:?}"
    );
}

#[then("a short question is shown next to its options")]
fn short_question_next_to(world: &mut World) {
    let (question, option) = question_and_option(world, SHORT_QUESTION, "Yes");
    assert!(
        question.right() <= option.left(),
        "question {question:?}, option {option:?}"
    );
    assert!(
        question.top() < option.bottom() + option.height() * 3.0,
        "question {question:?}, option {option:?}"
    );
}

#[then("every option is fully visible")]
fn nothing_cut_off(world: &mut World) {
    let window = world.harness.ctx.content_rect();
    for node in world.harness.query_all_by_role(Role::RadioButton) {
        assert!(
            node.rect().right() <= window.right(),
            "{:?} outside {window:?}",
            node.rect()
        );
    }
}

#[then("the code in a question is shown without its backticks")]
fn code_without_backticks(world: &mut World) {
    let shown = CODE_QUESTION.replace('`', "");
    assert!(world.shows(&shown), "no question \"{shown}\"");
    assert!(
        !world.shows(CODE_QUESTION),
        "the backticks of \"{CODE_QUESTION}\" are shown"
    );
}

#[then("the code in an option is shown without its backticks")]
fn option_code_without_backticks(world: &mut World) {
    let shown = CODE_OPTION.replace('`', "");
    assert!(
        world
            .harness
            .query_by_role_and_label(Role::RadioButton, &shown)
            .is_some(),
        "no option \"{shown}\""
    );
}
