//! The Prono model shared by the app, the backend and the CLI: surveys and
//! how they are defined, answers, the rules a submission must follow, and the
//! REST contract.

mod definition;
#[cfg(any(test, feature = "samples"))]
pub mod samples;
mod survey;

pub use survey::*;

/// Baked-in API key for backend authentication.
///
/// It ships inside the public web app, so it only keeps out casual scripts:
/// it is not a secret.
pub const API_KEY: &str = "ZGC3Nag7VYVNeExWyoTTZJXa0PkbxO9v+0ScITZFEJI=";

/// Header carrying the submitting device's id.
pub const DEVICE_ID_HEADER: &str = "X-Device-Id";

/// REST path of a survey's answers: `POST` submits a [`Submission`], `GET`
/// returns the [`Results`].
#[must_use]
pub fn answers_path(survey_id: u64) -> String {
    format!("/api/surveys/{survey_id}/answers")
}

/// REST path of the surveys a pass phrase opens: `POST` a JSON
/// `Option<String>`, made with [`clean_pass_phrase`], and get the JSON list of
/// the [`Survey`]s with that pass phrase, by id. It answers `403` with the
/// error message when none has it. It sends the same API key and device id
/// headers as a submission. A survey is only ever sent to someone who knows
/// its pass phrase.
#[must_use]
pub fn surveys_path() -> &'static str {
    "/api/surveys"
}

/// REST path asking whether a participant may enter a survey: `POST` an
/// [`Entry`] and get `200`, or `403` with the error message when the pass
/// phrase is wrong, the survey has a name list without the participant, or
/// the name is bound to another device and did not fill in this survey (it
/// may only see the surveys it filled in). It sends the same API key and
/// device id headers as a submission.
#[must_use]
pub fn entry_path(survey_id: u64) -> String {
    format!("/api/surveys/{survey_id}/entry")
}

/// REST path of a participant's own answers to a survey, from any device:
/// `POST` an [`Entry`] and get the [`Results`] with only their answers (every
/// question, answered or not), or `403` like [`entry_path`] for a wrong pass
/// phrase or a name that is not on the list. It sends the same API key and
/// device id headers as a submission.
#[must_use]
pub fn own_answers_path(survey_id: u64) -> String {
    format!("/api/surveys/{survey_id}/own-answers")
}

/// REST path of a scored survey's scores: `GET` returns a JSON list of
/// [`Score`]s, best first. For a survey with private results that is only the
/// score of the participant registered on the calling device, identified by the
/// headers of a submission; [`own_scores_path`] works on any device.
#[must_use]
pub fn scores_path(survey_id: u64) -> String {
    format!("/api/surveys/{survey_id}/scores")
}

/// REST path of a participant's own score in a scored survey, from any device:
/// `POST` an [`Entry`] and get the JSON list of [`Score`]s with only theirs
/// (empty when they did not answer), or an error like [`own_answers_path`]. It
/// sends the same API key and device id headers as a submission.
#[must_use]
pub fn own_scores_path(survey_id: u64) -> String {
    format!("/api/surveys/{survey_id}/own-scores")
}

/// REST path of the correct answers of a scored survey, for a participant who
/// answered it: `POST` an [`Entry`] and get the [`CorrectAnswers`], or `403`
/// like [`entry_path`] for a wrong pass phrase or a name that is not on the
/// list, and `400` when the name did not answer the survey yet (the correct
/// answers stay secret until then). It sends the same API key and device id
/// headers as a submission.
#[must_use]
pub fn correct_answers_path(survey_id: u64) -> String {
    format!("/api/surveys/{survey_id}/correct-answers")
}

/// REST path asking whether `user` filled in a survey from another device than
/// the caller's (a name stays bound to that device): `GET` returns a JSON
/// `bool`. It sends the same API key and device id headers as a submission,
/// and reveals nothing else about the user.
#[must_use]
pub fn user_path(user: &str) -> String {
    format!(
        "/api/users/{}",
        percent_encoding::utf8_percent_encode(user, percent_encoding::NON_ALPHANUMERIC)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_path_escapes_the_name() {
        assert_eq!(user_path("Sam"), "/api/users/Sam");
        assert_eq!(user_path("a/b c?é"), "/api/users/a%2Fb%20c%3F%C3%A9");
    }
}
