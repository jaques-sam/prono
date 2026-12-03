use cucumber::{given, then, when};
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable as _;

use prono_api::samples;

use crate::fake_backend::{PASS_PHRASE, QUIZ_TITLE};
use crate::steps::common::{SURVEY, SURVEY_ID, course};
use crate::world::World;

/// The title of the survey a step names: `Starship`, `course`, `quiz` or
/// `personal` (the survey with personal pass phrases).
fn title(survey: &str) -> String {
    match survey {
        "Starship" => SURVEY.to_string(),
        "course" => course().title,
        "quiz" => QUIZ_TITLE.to_string(),
        "personal" => samples::personal().title,
        other => panic!("unknown survey \"{other}\""),
    }
}

/// The number of pass phrase fields on screen.
fn pass_phrase_fields(world: &World) -> usize {
    world
        .harness
        .query_all_by_role_and_label(Role::PasswordInput, "Pass phrase:")
        .count()
}

#[given("the pass phrase of the Starship survey was changed on the server")]
fn pass_phrase_changed(world: &mut World) {
    world
        .session()
        .backend
        .change_pass_phrase(SURVEY_ID, &format!("not {PASS_PHRASE} any more"));
}

#[given(expr = "{string} and {string} are on the list of the personal survey")]
fn listed_on_personal(world: &mut World, first: String, second: String) {
    let backend = &world.session().backend;
    for user in [first, second] {
        backend.allow(samples::personal().id, &user);
    }
}

#[when(expr = "I enter the personal pass phrase of {string}")]
fn enter_personal_pass_phrase(world: &mut World, user: String) {
    let pass_phrase = world
        .session()
        .backend
        .personal_pass_phrase(samples::personal().id, &user);
    world.enter_pass_phrase(&pass_phrase);
}

#[when(expr = "I click the {word} survey")]
fn click_survey(world: &mut World, survey: String) {
    world.click_button(&title(&survey));
}

#[then("I am asked for my pass phrase")]
fn asked_for_pass_phrase(world: &mut World) {
    assert_eq!(pass_phrase_fields(world), 1, "there is no pass phrase field");
    assert!(world.shows("Enter your pass phrase and press Submit to see your surveys."));
}

#[then("I am not asked for my pass phrase")]
fn not_asked_for_pass_phrase(world: &mut World) {
    assert!(!world.shows("Enter your pass phrase"), "the hint is shown");
}

#[then("there is exactly one pass phrase field")]
fn one_pass_phrase_field(world: &mut World) {
    assert_eq!(pass_phrase_fields(world), 1);
}

#[then("there is no pass phrase field")]
fn no_pass_phrase_field(world: &mut World) {
    assert_eq!(pass_phrase_fields(world), 0, "there is a pass phrase field");
}

#[then(expr = "I am offered the {word} survey")]
fn offered(world: &mut World, survey: String) {
    assert!(world.has_button(&title(&survey)), "the {survey} survey is not offered");
}

#[then(expr = "I am not offered the {word} survey")]
fn not_offered(world: &mut World, survey: String) {
    assert!(!world.has_button(&title(&survey)), "the {survey} survey is offered");
}

#[then("I am offered no surveys")]
fn offered_nothing(world: &mut World) {
    for title in [SURVEY.to_string(), course().title, QUIZ_TITLE.to_string()] {
        assert!(!world.has_button(&title), "\"{title}\" is offered");
    }
}

#[then("the server was not asked for any surveys")]
fn asked_for_no_surveys(world: &mut World) {
    assert_eq!(
        *world.session().backend.survey_requests.borrow(),
        Vec::<Option<String>>::new()
    );
}

#[then(expr = "the server was asked for surveys {int} time(s)")]
fn asked_for_surveys(world: &mut World, times: usize) {
    assert_eq!(world.session().backend.survey_requests.borrow().len(), times);
}
