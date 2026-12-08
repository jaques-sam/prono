use cucumber::{given, then, when};
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable as _;

use crate::fake_backend::{
    CODE_OPTION, CODE_QUESTION, LONG_OPTION, LONG_QUESTION, LONG_TITLE, PASS_PHRASE, SHORT_QUESTION,
};
use crate::steps::common::ensure;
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
        .ok_or(question)
        .expect("no such question")
        .rect();
    let option = world.harness.get_by_role_and_label(Role::RadioButton, option).rect();
    (question, option)
}

#[then("a long question is shown above its options")]
fn long_question_above(world: &mut World) {
    let (question, option) = question_and_option(world, LONG_QUESTION, LONG_OPTION);
    ensure(question.bottom() <= option.top(), (question, option));
}

#[then("a short question is shown next to its options")]
fn short_question_next_to(world: &mut World) {
    let (question, option) = question_and_option(world, SHORT_QUESTION, "Yes");
    ensure(question.right() <= option.left(), (question, option));
    ensure(
        question.top() < option.bottom() + option.height() * 3.0,
        (question, option),
    );
}

#[then("every option is fully visible")]
fn nothing_cut_off(world: &mut World) {
    let window = world.harness.ctx.content_rect();
    for node in world.harness.query_all_by_role(Role::RadioButton) {
        ensure(node.rect().right() <= window.right(), (node.rect(), "outside", window));
    }
}

#[then("the code in a question is shown without its backticks")]
fn code_without_backticks(world: &mut World) {
    let shown = CODE_QUESTION.replace('`', "");
    ensure(world.shows(&shown), ("no question", &shown));
    ensure(
        !world.shows(CODE_QUESTION),
        ("the backticks are shown in", CODE_QUESTION),
    );
}

#[then("the code in an option is shown without its backticks")]
fn option_code_without_backticks(world: &mut World) {
    let shown = CODE_OPTION.replace('`', "");
    let option = world.harness.query_by_role_and_label(Role::RadioButton, &shown);
    ensure(option.is_some(), ("no option", &shown));
}
