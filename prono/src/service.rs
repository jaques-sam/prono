use log::{error, info};
use prono_api::{
    CorrectAnswers, Entry, Invalid, Results, Score, Submission, Survey, check_name_parts, check_user_name, same_name,
};
use uuid::Uuid;

use crate::{Error, Repo, Result};

/// Longest accepted device id (the database column is `VARCHAR(255)`).
const MAX_DEVICE_ID_LEN: usize = 255;

/// Stores `user`'s answers to survey `survey_id`, submitted from `device_id`.
///
/// A name stays bound to the device that first used it, and a device can
/// only be used by one participant.
///
/// # Errors
///
/// [`Error::Invalid`] for a bad submission, [`Error::InvalidDeviceId`],
/// [`Error::WrongPassPhrase`] when the submission does not carry the survey's
/// pass phrase, [`Error::NotListed`] when the survey has a name list that
/// lacks the participant, [`Error::DeviceMismatch`], [`Error::DeviceInUse`],
/// [`Error::AnswerExists`] when answered before, or a repository error.
pub async fn submit(repo: &dyn Repo, survey_id: u64, device_id: &str, submission: &Submission) -> Result<()> {
    let survey = survey(repo, survey_id).await?;
    submission.validate(&survey)?;
    check_device_id(device_id)?;
    check_entry(repo, &survey, &submission.user, submission.pass_phrase.as_deref()).await?;

    let user = submission.user.as_str();
    if is_bound_elsewhere(repo, device_id, user).await? {
        return Err(Error::DeviceMismatch);
    }
    if repo.user_of(device_id).await?.is_some_and(|owner| owner != user) {
        return Err(Error::DeviceInUse);
    }

    repo.save_answers(user, device_id, &submission.answers).await?;
    info!(
        "Stored {} answers of '{user}' to survey {survey_id}",
        submission.answers.len()
    );
    Ok(())
}

/// Whether a participant may enter survey `survey_id`, so the app can refuse
/// them before showing the questions. A name bound to another device only
/// enters the surveys it filled in, to see its answers: it cannot submit
/// from this device.
///
/// # Errors
///
/// [`Error::Invalid`] for an unknown survey or a bad name,
/// [`Error::InvalidDeviceId`], [`Error::WrongPassPhrase`],
/// [`Error::NotListed`] when the survey has a name list that lacks the
/// participant, [`Error::DeviceMismatch`] for a survey the name did not fill
/// in from its own device, or a repository error.
pub async fn enter(repo: &dyn Repo, survey_id: u64, device_id: &str, entry: &Entry) -> Result<()> {
    let survey = survey(repo, survey_id).await?;
    check_user_name(&entry.user)?;
    check_device_id(device_id)?;
    check_entry(repo, &survey, &entry.user, entry.pass_phrase.as_deref()).await?;
    // Filled in as the app sees it, so it shows the answers instead of
    // questions this device could never submit.
    if is_bound_elsewhere(repo, device_id, &entry.user).await?
        && survey
            .answers_of(&answers_of(repo, &survey, &entry.user).await?, &entry.user)
            .is_none()
    {
        return Err(Error::DeviceMismatch);
    }
    Ok(())
}

/// The pass phrase has to open `survey`, and `user` has to be on its name
/// list if it has one. With personal pass phrases, only `user`'s own opens
/// it. A wrong pass phrase does not tell whether the name is listed.
async fn check_entry(repo: &dyn Repo, survey: &Survey, user: &str, pass_phrase: Option<&str>) -> Result<()> {
    if survey.personal_pass_phrases {
        let own = repo
            .allowed_users(survey.id)
            .await?
            .into_iter()
            .find(|listed| same_name(&listed.full_name(), user))
            .and_then(|listed| listed.pass_phrase);
        return match (own, pass_phrase) {
            (Some(own), Some(typed)) if same_personal_pass_phrase(&own, typed) => Ok(()),
            _ => Err(Error::WrongPassPhrase),
        };
    }
    if !opened_by(repo, pass_phrase).await?.contains(&survey.id) {
        return Err(Error::WrongPassPhrase);
    }
    if survey.name_list && !repo.listed_surveys(user).await?.contains(&survey.id) {
        return Err(Error::NotListed);
    }
    Ok(())
}

/// The surveys that `pass_phrase` (see [`prono_api::clean_pass_phrase`])
/// opens, by id: the only way a participant gets to see a survey. A survey
/// without a pass phrase, set by nobody yet, stays closed; one with
/// [`personal_pass_phrases`](Survey::personal_pass_phrases) is only opened
/// by the pass phrase of a name on its list. A survey whose stored
/// definition cannot be read is logged and left out, so it does not take the
/// others down with it.
///
/// # Errors
///
/// [`Error::WrongPassPhrase`] if it opens none, or a repository error.
pub async fn open_surveys(repo: &dyn Repo, pass_phrase: Option<&str>) -> Result<Vec<Survey>> {
    let shared = opened_by(repo, pass_phrase).await?;
    let personal = match pass_phrase {
        Some(pass_phrase) => repo.listed_by_pass_phrase(pass_phrase).await?,
        None => Vec::new(),
    };
    let mut ids: Vec<_> = shared.iter().chain(&personal).copied().collect();
    ids.sort_unstable();
    ids.dedup();
    let mut open = Vec::new();
    for id in ids {
        let Some(definition) = repo.survey_definition(id).await? else {
            continue;
        };
        match stored(&definition) {
            Ok(survey) if survey.personal_pass_phrases => {
                if personal.contains(&id) {
                    open.push(survey);
                }
            }
            Ok(survey) => {
                if shared.contains(&id) {
                    open.push(survey);
                }
            }
            Err(err) => error!("survey {id} is left out, {err}"),
        }
    }
    if open.is_empty() {
        Err(Error::WrongPassPhrase)
    } else {
        Ok(open)
    }
}

/// Puts `first_name` `last_name` on the name list of survey `survey_id`, and
/// returns the pass phrase of their own: a new one, or the one they already
/// had. Only a survey with
/// [`personal_pass_phrases`](Survey::personal_pass_phrases) asks for it, but
/// every name gets one, ready for when it does.
///
/// # Errors
///
/// [`Error::Invalid`] for a bad name, or a repository error.
pub async fn allow_user(repo: &dyn Repo, survey_id: u64, first_name: &str, last_name: &str) -> Result<String> {
    let name = check_name_parts(first_name, last_name)?;
    repo.allow_user(survey_id, first_name.trim(), last_name.trim(), &new_pass_phrase())
        .await?;
    repo.allowed_users(survey_id)
        .await?
        .into_iter()
        .find(|listed| same_name(&listed.full_name(), &name))
        .and_then(|listed| listed.pass_phrase)
        .ok_or_else(|| Error::Repository(format!("'{name}' is not on the list of survey {survey_id} after all")))
}

/// Sets the e-mail address of `first_name` `last_name` on the name list of
/// survey `survey_id`, where an invitation can be sent; a blank or missing
/// one removes it.
///
/// # Errors
///
/// [`Error::Invalid`] for a bad name, [`Error::InvalidEmail`],
/// [`Error::NotListed`] when the name is not on the list, or a repository
/// error.
pub async fn set_email(
    repo: &dyn Repo,
    survey_id: u64,
    first_name: &str,
    last_name: &str,
    email: Option<&str>,
) -> Result<()> {
    check_name_parts(first_name, last_name)?;
    let email = email.map(str::trim).filter(|email| !email.is_empty());
    if let Some(email) = email {
        check_email(email)?;
    }
    if repo
        .set_email(survey_id, first_name.trim(), last_name.trim(), email)
        .await?
    {
        Ok(())
    } else {
        Err(Error::NotListed)
    }
}

/// Longest e-mail address that can be delivered (RFC 5321).
const MAX_EMAIL_LEN: usize = 254;

/// A plausible address: `local@domain.tld`, without spaces. Whether it
/// exists only shows when an invitation is sent.
fn check_email(email: &str) -> Result<()> {
    let plausible = email.len() <= MAX_EMAIL_LEN
        && !email.chars().any(|c| c.is_whitespace() || c.is_control())
        && email.split_once('@').is_some_and(|(local, domain)| {
            !local.is_empty()
                && !domain.contains('@')
                && domain.contains('.')
                && !domain.starts_with('.')
                && !domain.ends_with('.')
        });
    if plausible {
        Ok(())
    } else {
        Err(Error::InvalidEmail(email.to_string()))
    }
}

/// The letters and digits of a personal pass phrase: lowercase, without `l`,
/// `o`, `0` and `1`, which are easily mistaken for others. 32 of them, 5 bits
/// each.
const PASS_PHRASE_ALPHABET: &[u8; 32] = b"abcdefghijkmnpqrstuvwxyz23456789";

/// A random personal pass phrase like `k7mq-x4pt-9vhe`: 12 characters, 60
/// random bits, easy to read out and to type on a phone.
fn new_pass_phrase() -> String {
    // A v4 UUID is random except in bytes 6 and 8: skip both (and 7).
    let bytes = *Uuid::new_v4().as_bytes();
    let mut random = [0; 16];
    random[..6].copy_from_slice(&bytes[..6]);
    random[6..13].copy_from_slice(&bytes[9..16]);
    let mut bits = u128::from_le_bytes(random);
    let mut phrase = String::new();
    for index in 0..12 {
        if index > 0 && index % 4 == 0 {
            phrase.push('-');
        }
        // Masked to 5 bits, so the cast cannot truncate.
        #[allow(clippy::cast_possible_truncation)]
        phrase.push(char::from(PASS_PHRASE_ALPHABET[(bits & 31) as usize]));
        bits >>= 5;
    }
    phrase
}

/// Personal pass phrases match regardless of case: phones capitalize the
/// first letter typed.
pub(crate) fn same_personal_pass_phrase(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// The ids of the surveys whose pass phrase is exactly `pass_phrase`.
async fn opened_by(repo: &dyn Repo, pass_phrase: Option<&str>) -> Result<Vec<u64>> {
    let Some(pass_phrase) = pass_phrase else {
        return Ok(Vec::new());
    };
    Ok(repo
        .pass_phrases()
        .await?
        .into_iter()
        .filter(|(_, stored)| stored == pass_phrase)
        .map(|(survey_id, _)| survey_id)
        .collect())
}

/// Whether `user` filled in a survey from another device than `device_id`:
/// a name stays bound to that device, so the app can keep the participant
/// out of the surveys while the name is typed, instead of the submission
/// being refused. Nothing else about the participants leaves the server.
///
/// # Errors
///
/// [`Error::Invalid`] for a bad name, [`Error::InvalidDeviceId`], or a
/// repository error.
pub async fn bound_elsewhere(repo: &dyn Repo, device_id: &str, user: &str) -> Result<bool> {
    check_user_name(user)?;
    check_device_id(device_id)?;
    is_bound_elsewhere(repo, device_id, user).await
}

/// The rule behind [`Error::DeviceMismatch`], for a checked name and device.
async fn is_bound_elsewhere(repo: &dyn Repo, device_id: &str, user: &str) -> Result<bool> {
    Ok(repo.device_of(user).await?.is_some_and(|device| device != device_id))
}

/// Every participant's answers to survey `survey_id`, for the administrator:
/// the participants get [`visible_results`] or [`own_results`].
///
/// # Errors
///
/// [`Error::Invalid`] for an unknown survey, or a repository error.
pub async fn results(repo: &dyn Repo, survey_id: u64) -> Result<Results> {
    collect_results(repo, &survey(repo, survey_id).await?).await
}

/// The results survey `survey_id` shows to the participant on `device_id`:
/// everybody's answers, or for a survey with
/// [`private_results`](Survey::private_results) only those of the participant
/// registered on that device. A requester that is unknown, or not identified
/// by a device, gets no answers from such a survey.
///
/// # Errors
///
/// [`Error::Invalid`] for an unknown survey, or a repository error.
pub async fn visible_results(repo: &dyn Repo, survey_id: u64, device_id: Option<&str>) -> Result<Results> {
    let survey = survey(repo, survey_id).await?;
    let mut results = collect_results(repo, &survey).await?;
    if survey.private_results {
        let own = match device_id {
            Some(device_id) => repo.user_of(device_id).await?,
            None => None,
        };
        keep_answers_of(&mut results, own.as_deref());
    }
    Ok(results)
}

/// The answers `entry`'s participant gave to survey `survey_id`, from
/// whatever device: what a survey with
/// [`private_results`](Survey::private_results) shows them. Their name and
/// the survey's pass phrase (and name list) identify them, not the device.
///
/// # Errors
///
/// [`Error::Invalid`] for an unknown survey or a bad name,
/// [`Error::WrongPassPhrase`], [`Error::NotListed`] when the survey has a
/// name list that lacks the participant, or a repository error.
pub async fn own_results(repo: &dyn Repo, survey_id: u64, entry: &Entry) -> Result<Results> {
    let survey = survey(repo, survey_id).await?;
    check_user_name(&entry.user)?;
    check_entry(repo, &survey, &entry.user, entry.pass_phrase.as_deref()).await?;
    answers_of(repo, &survey, &entry.user).await
}

/// The answers `user` gave to `survey`, with every question.
async fn answers_of(repo: &dyn Repo, survey: &Survey, user: &str) -> Result<Results> {
    let mut results = collect_results(repo, survey).await?;
    keep_answers_of(&mut results, Some(user));
    Ok(results)
}

/// Leaves only the answers of `user` in `results`, none without a user. Every
/// question stays, answered or not.
fn keep_answers_of(results: &mut Results, user: Option<&str>) {
    for answers in results.values_mut() {
        answers.retain(|answer| user.is_some_and(|user| same_name(&answer.user, user)));
    }
}

/// Deletes the answers `user` gave to survey `survey_id`, so they can fill it
/// in again, and returns how many there were. They keep their device, and
/// their answers to other surveys. An administrator's use case: the apps have
/// no way to ask for it.
///
/// # Errors
///
/// [`Error::Invalid`] for an unknown survey or a bad name, or a repository
/// error.
pub async fn clear_answers(repo: &dyn Repo, survey_id: u64, user: &str) -> Result<u64> {
    let survey = survey(repo, survey_id).await?;
    check_user_name(user)?;
    let questions: Vec<_> = survey.questions.iter().map(|question| question.id).collect();
    let deleted = repo.delete_answers(user, &questions).await?;
    info!("Cleared {deleted} answers of '{user}' to survey {survey_id}");
    Ok(deleted)
}

/// What each participant got right in survey `survey_id`, best first, for the
/// administrator: the participants get [`visible_scores`] or [`own_scores`].
///
/// # Errors
///
/// [`Error::Invalid`] for an unknown survey or one that is not scored, or a
/// repository error.
pub async fn scores(repo: &dyn Repo, survey_id: u64) -> Result<Vec<Score>> {
    let survey = scored_survey(repo, survey_id).await?;
    Ok(survey.scores(&collect_results(repo, &survey).await?))
}

/// The scores survey `survey_id` shows to the participant on `device_id`:
/// the ranking of everybody, or for a survey with
/// [`private_results`](Survey::private_results) only their own score, by the
/// same rules as [`visible_results`].
///
/// # Errors
///
/// [`Error::Invalid`] for an unknown survey or one that is not scored, or a
/// repository error.
pub async fn visible_scores(repo: &dyn Repo, survey_id: u64, device_id: Option<&str>) -> Result<Vec<Score>> {
    let survey = scored_survey(repo, survey_id).await?;
    Ok(survey.scores(&visible_results(repo, survey_id, device_id).await?))
}

/// The score of `entry`'s participant in survey `survey_id`, from whatever
/// device: what a survey with [`private_results`](Survey::private_results)
/// shows them. Empty when they did not answer it. They are identified like
/// for [`own_results`].
///
/// # Errors
///
/// Those of [`own_results`], or [`Error::Invalid`] for a survey that is not
/// scored.
pub async fn own_scores(repo: &dyn Repo, survey_id: u64, entry: &Entry) -> Result<Vec<Score>> {
    let own = own_results(repo, survey_id, entry).await?;
    Ok(scored_survey(repo, survey_id).await?.scores(&own))
}

/// Survey `survey_id`, which must have correct answers.
async fn scored_survey(repo: &dyn Repo, survey_id: u64) -> Result<Survey> {
    let survey = survey(repo, survey_id).await?;
    if !survey.scored {
        return Err(Invalid::NotScored(survey_id).into());
    }
    Ok(survey)
}

/// The correct answers of survey `survey_id`, for `entry`'s participant once
/// they answered it: before that they stay secret, so nobody can look them up
/// first. Their name and the survey's pass phrase (and name list) identify
/// them, from whatever device.
///
/// # Errors
///
/// [`Error::Invalid`] for an unknown survey, a bad name, a survey that is not
/// scored, or a participant that did not answer it, [`Error::WrongPassPhrase`],
/// [`Error::NotListed`] when the survey has a name list that lacks the
/// participant, or a repository error.
pub async fn correct_answers(repo: &dyn Repo, survey_id: u64, entry: &Entry) -> Result<CorrectAnswers> {
    let survey = survey(repo, survey_id).await?;
    check_user_name(&entry.user)?;
    check_entry(repo, &survey, &entry.user, entry.pass_phrase.as_deref()).await?;
    if !survey.scored {
        return Err(Invalid::NotScored(survey_id).into());
    }
    let answered = answers_of(repo, &survey, &entry.user).await?;
    if answered.values().all(Vec::is_empty) {
        return Err(Invalid::NotAnswered(survey_id).into());
    }
    Ok(survey.correct_answers())
}

/// Checks the survey definition `json` and stores it, replacing the survey
/// with the same id. Answers already given stay: they follow the questions
/// by id, and an id only changes with the text or the kind of a question.
///
/// # Errors
///
/// [`Error::InvalidSurvey`] if the definition is not valid, or a repository
/// error.
pub async fn upload_survey(repo: &dyn Repo, json: &str) -> Result<Survey> {
    let survey = Survey::from_json(json).map_err(|err| Error::InvalidSurvey(err.to_string()))?;
    repo.save_survey_definition(survey.id, json).await?;
    info!("Uploaded survey {}", survey.id);
    Ok(survey)
}

/// Survey `survey_id`, with its correct answers if it has any.
///
/// # Errors
///
/// [`Error::Invalid`] for an unknown survey, or a repository error.
pub async fn survey(repo: &dyn Repo, survey_id: u64) -> Result<Survey> {
    let definition = repo
        .survey_definition(survey_id)
        .await?
        .ok_or(Error::Invalid(Invalid::UnknownSurvey(survey_id)))?;
    stored(&definition)
}

/// All surveys, with their correct answers if they have any, by id.
///
/// # Errors
///
/// A repository error.
pub async fn surveys(repo: &dyn Repo) -> Result<Vec<Survey>> {
    let mut surveys = repo
        .survey_definitions()
        .await?
        .iter()
        .map(|definition| stored(definition))
        .collect::<Result<Vec<_>>>()?;
    surveys.sort_by_key(|survey| survey.id);
    Ok(surveys)
}

/// A stored definition was checked when it was uploaded, so it failing to
/// parse means the database was changed by hand.
fn stored(definition: &str) -> Result<Survey> {
    Survey::from_stored_json(definition).map_err(|err| Error::Repository(format!("invalid stored survey: {err}")))
}

async fn collect_results(repo: &dyn Repo, survey: &Survey) -> Result<Results> {
    let mut results = Results::new();
    for question in &survey.questions {
        results.insert(question.id, repo.answers(question).await?);
    }
    Ok(results)
}

fn check_device_id(device_id: &str) -> Result<()> {
    if device_id.trim().is_empty() || device_id.len() > MAX_DEVICE_ID_LEN {
        return Err(Error::InvalidDeviceId);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use prono_api::{Answer, AnswerKind, clean_pass_phrase, samples};

    use super::*;
    use crate::MemoryRepo;

    const SURVEY_ID: u64 = 1;
    const COURSE_ID: u64 = 2;
    const PASS_PHRASE: &str = "open sesame";
    const COURSE_PASS_PHRASE: &str = "rust rocks";

    /// A repository with both sample surveys, each with a pass phrase of its own.
    async fn repo() -> MemoryRepo {
        let repo = MemoryRepo::with_surveys([samples::STARSHIP_JSON, samples::COURSE_JSON]);
        repo.set_pass_phrase(SURVEY_ID, PASS_PHRASE).await.unwrap();
        repo.set_pass_phrase(COURSE_ID, COURSE_PASS_PHRASE).await.unwrap();
        repo
    }

    /// `user`'s blank submission to the first survey, with the right pass phrase.
    fn submission(user: &str) -> Submission {
        let survey = samples::starship();
        Submission::new(user, &survey, &survey.empty_answers()).with_pass_phrase(PASS_PHRASE)
    }

    fn course_submission(user: &str) -> Submission {
        let survey = samples::course();
        Submission::new(user, &survey, &samples::course_answers()).with_pass_phrase(COURSE_PASS_PHRASE)
    }

    fn entry(user: &str, pass_phrase: &str) -> Entry {
        Entry {
            user: user.into(),
            pass_phrase: clean_pass_phrase(pass_phrase),
        }
    }

    fn ids(surveys: &[Survey]) -> Vec<u64> {
        surveys.iter().map(|survey| survey.id).collect()
    }

    /// The course survey (private results, name list) answered by Ada from
    /// `dev-ada` and Bob from `dev-bob`.
    async fn answered_course() -> MemoryRepo {
        let repo = repo().await;
        for (first, last, device) in [("Ada", "Lovelace", "dev-ada"), ("Bob", "Ray", "dev-bob")] {
            allow_user(&repo, COURSE_ID, first, last).await.unwrap();
            let user = format!("{first} {last}");
            submit(&repo, COURSE_ID, device, &course_submission(&user))
                .await
                .unwrap();
        }
        repo
    }

    fn users(results: &Results) -> Vec<&str> {
        let mut users: Vec<_> = results.values().flatten().map(|answer| answer.user.as_str()).collect();
        users.sort_unstable();
        users.dedup();
        users
    }

    #[tokio::test]
    async fn a_private_survey_shows_a_device_only_its_own_answers() {
        let repo = answered_course().await;
        let questions = samples::course().questions.len();

        let own = visible_results(&repo, COURSE_ID, Some("dev-ada")).await.unwrap();
        assert_eq!(users(&own), ["Ada Lovelace"]);
        assert_eq!(own.len(), questions, "every question is there, answered or not");
        assert_eq!(
            users(&visible_results(&repo, COURSE_ID, Some("dev-bob")).await.unwrap()),
            ["Bob Ray"]
        );
    }

    #[tokio::test]
    async fn a_private_survey_shows_nothing_to_an_unknown_or_unidentified_requester() {
        let repo = answered_course().await;
        for device in [Some("dev-new"), None] {
            let results = visible_results(&repo, COURSE_ID, device).await.unwrap();
            assert!(users(&results).is_empty(), "{device:?}");
        }
    }

    #[tokio::test]
    async fn a_survey_without_private_results_shows_everybody() {
        let repo = repo().await;
        for (user, device) in [("alice", "dev-1"), ("bob", "dev-2")] {
            submit(&repo, SURVEY_ID, device, &submission(user)).await.unwrap();
        }
        for device in [Some("dev-1"), Some("dev-new"), None] {
            let results = visible_results(&repo, SURVEY_ID, device).await.unwrap();
            assert_eq!(users(&results), ["alice", "bob"], "{device:?}");
        }
    }

    #[tokio::test]
    async fn the_administrator_still_gets_every_answer_of_a_private_survey() {
        let repo = answered_course().await;
        assert_eq!(
            users(&results(&repo, COURSE_ID).await.unwrap()),
            ["Ada Lovelace", "Bob Ray"]
        );
    }

    #[tokio::test]
    async fn visible_results_of_an_unknown_survey_are_invalid() {
        let repo = repo().await;
        assert!(matches!(
            visible_results(&repo, 999, None).await,
            Err(Error::Invalid(Invalid::UnknownSurvey(999)))
        ));
    }

    #[tokio::test]
    async fn a_participant_sees_their_own_answers_from_any_device() {
        let repo = answered_course().await;
        let questions = samples::course().questions.len();
        let own = own_results(&repo, COURSE_ID, &entry("ada lovelace", COURSE_PASS_PHRASE))
            .await
            .unwrap();
        assert_eq!(users(&own), ["Ada Lovelace"]);
        assert_eq!(own.len(), questions, "every question is there");

        // A listed name that did not answer gets every question, unanswered.
        allow_user(&repo, COURSE_ID, "Cy", "Young").await.unwrap();
        let none = own_results(&repo, COURSE_ID, &entry("Cy Young", COURSE_PASS_PHRASE))
            .await
            .unwrap();
        assert_eq!(users(&none), Vec::<&str>::new());
        assert_eq!(none.len(), questions);
    }

    #[tokio::test]
    async fn own_results_need_the_pass_phrase_and_the_name_list() {
        let repo = answered_course().await;
        for (entry, expected) in [
            (entry("Ada Lovelace", PASS_PHRASE), Error::WrongPassPhrase),
            (entry("Ada Lovelace", " "), Error::WrongPassPhrase),
            (entry("Eve Spy", COURSE_PASS_PHRASE), Error::NotListed),
            (entry(" Ada", COURSE_PASS_PHRASE), Error::Invalid(Invalid::UserName)),
        ] {
            assert_eq!(own_results(&repo, COURSE_ID, &entry).await.unwrap_err(), expected);
        }
        assert!(matches!(
            own_results(&repo, 999, &entry("Ada Lovelace", COURSE_PASS_PHRASE)).await,
            Err(Error::Invalid(Invalid::UnknownSurvey(999)))
        ));
    }

    #[tokio::test]
    async fn another_device_only_enters_the_surveys_the_name_filled_in() {
        let repo = repo().await;
        submit(&repo, SURVEY_ID, "dev-1", &submission("Alice Adams"))
            .await
            .unwrap();

        // To see the answers, from any device.
        for device in ["dev-1", "dev-2"] {
            enter(&repo, SURVEY_ID, device, &entry("alice adams", PASS_PHRASE))
                .await
                .unwrap();
        }
        // Not to fill in another survey: only the name's own device can.
        allow_user(&repo, COURSE_ID, "Alice", "Adams").await.unwrap();
        let alice = entry("Alice Adams", COURSE_PASS_PHRASE);
        enter(&repo, COURSE_ID, "dev-1", &alice).await.unwrap();
        assert_eq!(
            enter(&repo, COURSE_ID, "dev-2", &alice).await.unwrap_err(),
            Error::DeviceMismatch
        );
    }

    #[tokio::test]
    async fn another_device_does_not_enter_a_survey_filled_in_only_partly() {
        // E.g. a required question was added afterwards: the app would show
        // questions that this device can never submit.
        let repo = repo().await;
        allow_user(&repo, COURSE_ID, "Ada", "Lovelace").await.unwrap();
        let first = samples::course().questions[0].id;
        let answer = samples::course_answers()[0].clone();
        repo.save_answers("Ada Lovelace", "dev-1", &[(first, answer)])
            .await
            .unwrap();
        let ada = entry("Ada Lovelace", COURSE_PASS_PHRASE);
        assert_eq!(
            enter(&repo, COURSE_ID, "dev-2", &ada).await.unwrap_err(),
            Error::DeviceMismatch
        );
    }

    const PERSONAL_ID: u64 = 6;

    /// The survey with personal pass phrases, listing Ada and Bob, whose pass
    /// phrases come back in that order. It also got a shared pass phrase,
    /// which does not count.
    async fn personal_repo() -> (MemoryRepo, String, String) {
        let repo = MemoryRepo::with_surveys([samples::PERSONAL_JSON]);
        repo.set_pass_phrase(PERSONAL_ID, PASS_PHRASE).await.unwrap();
        let ada = allow_user(&repo, PERSONAL_ID, "Ada", "Lovelace").await.unwrap();
        let bob = allow_user(&repo, PERSONAL_ID, "Bob", "Ray").await.unwrap();
        (repo, ada, bob)
    }

    #[test]
    fn personal_pass_phrases_are_random_and_easy_to_type() {
        let phrases: Vec<_> = (0..200).map(|_| new_pass_phrase()).collect();
        for phrase in &phrases {
            let groups: Vec<_> = phrase.split('-').collect();
            assert_eq!(groups.len(), 3, "{phrase}");
            for group in groups {
                assert_eq!(group.len(), 4, "{phrase}");
                assert!(group.bytes().all(|c| PASS_PHRASE_ALPHABET.contains(&c)), "{phrase}");
            }
        }
        let mut unique = phrases.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), phrases.len());
    }

    #[tokio::test]
    async fn a_listed_name_keeps_its_personal_pass_phrase() {
        let (repo, ada, bob) = personal_repo().await;
        assert_ne!(ada, bob);
        // Listing the name again, written another way, changes nothing.
        assert_eq!(allow_user(&repo, PERSONAL_ID, " ada", "LOVELACE ").await.unwrap(), ada);
        assert_eq!(repo.allowed_users(PERSONAL_ID).await.unwrap().len(), 2);
        assert_eq!(
            allow_user(&repo, PERSONAL_ID, "Ada", " ").await.unwrap_err(),
            Error::Invalid(Invalid::UserName)
        );
    }

    #[tokio::test]
    async fn a_listed_name_gets_an_email_address() {
        async fn email_of(repo: &MemoryRepo) -> Option<String> {
            let listed = repo.allowed_users(PERSONAL_ID).await.unwrap();
            listed.into_iter().find(|l| l.first_name == "Ada").unwrap().email
        }
        let (repo, ..) = personal_repo().await;
        set_email(&repo, PERSONAL_ID, "ada", "lovelace", Some(" ada@example.org "))
            .await
            .unwrap();
        assert_eq!(email_of(&repo).await.as_deref(), Some("ada@example.org"));
        for removed in [None, Some(" ")] {
            set_email(&repo, PERSONAL_ID, "Ada", "Lovelace", removed).await.unwrap();
            assert_eq!(email_of(&repo).await, None);
        }

        for bad in [
            "ada",
            "@example.org",
            "ada@",
            "ada@example",
            "a da@example.org",
            "a@b@c.org",
            "ada@.org",
        ] {
            assert_eq!(
                set_email(&repo, PERSONAL_ID, "Ada", "Lovelace", Some(bad))
                    .await
                    .unwrap_err(),
                Error::InvalidEmail(bad.into())
            );
        }
        let long = format!("{}@example.org", "a".repeat(MAX_EMAIL_LEN));
        assert!(
            set_email(&repo, PERSONAL_ID, "Ada", "Lovelace", Some(&long))
                .await
                .is_err()
        );
        assert_eq!(
            set_email(&repo, PERSONAL_ID, "Eve", "Spy", Some("eve@example.org"))
                .await
                .unwrap_err(),
            Error::NotListed
        );
    }

    #[tokio::test]
    async fn only_a_personal_pass_phrase_opens_a_survey_with_personal_pass_phrases() {
        let (repo, ada, _) = personal_repo().await;
        for typed in [ada.clone(), ada.to_uppercase()] {
            assert_eq!(ids(&open_surveys(&repo, Some(&typed)).await.unwrap()), [PERSONAL_ID]);
        }
        for typed in [Some(PASS_PHRASE), Some("abcd-efgh-jkmn"), None] {
            assert_eq!(open_surveys(&repo, typed).await.unwrap_err(), Error::WrongPassPhrase);
        }
    }

    #[tokio::test]
    async fn a_personal_pass_phrase_only_lets_in_its_own_name() {
        let (repo, ada, bob) = personal_repo().await;
        let survey = samples::personal();
        let answers = [Answer::Poll("Yes".into())];
        enter(&repo, PERSONAL_ID, "dev-1", &entry("ada lovelace", &ada.to_uppercase()))
            .await
            .unwrap();
        for wrong in [
            entry("Ada Lovelace", &bob),
            entry("Ada Lovelace", PASS_PHRASE),
            entry("Eve Spy", &ada),
        ] {
            assert_eq!(
                enter(&repo, PERSONAL_ID, "dev-1", &wrong).await.unwrap_err(),
                Error::WrongPassPhrase,
                "{wrong:?}"
            );
            let posing = Submission::new(&wrong.user, &survey, &answers)
                .with_pass_phrase(wrong.pass_phrase.as_deref().unwrap_or_default());
            assert_eq!(
                submit(&repo, PERSONAL_ID, "dev-1", &posing).await.unwrap_err(),
                Error::WrongPassPhrase
            );
            assert_eq!(
                own_results(&repo, PERSONAL_ID, &wrong).await.unwrap_err(),
                Error::WrongPassPhrase
            );
        }

        let own = Submission::new("Ada Lovelace", &survey, &answers).with_pass_phrase(&ada);
        submit(&repo, PERSONAL_ID, "dev-1", &own).await.unwrap();
        let results = own_results(&repo, PERSONAL_ID, &entry("Ada Lovelace", &ada))
            .await
            .unwrap();
        assert_eq!(users(&results), ["Ada Lovelace"]);
    }

    #[tokio::test]
    async fn submitted_answers_show_up_in_results() {
        let repo = repo().await;
        submit(&repo, SURVEY_ID, "dev-1", &submission("alice")).await.unwrap();

        let results = results(&repo, SURVEY_ID).await.unwrap();
        let survey = samples::starship();
        assert_eq!(results.len(), survey.questions.len());
        for question in &survey.questions {
            assert_eq!(results[&question.id].len(), 1);
            assert_eq!(results[&question.id][0].user, "alice");
        }
    }

    #[tokio::test]
    async fn poll_answers_including_other_come_back_in_results() {
        let survey = samples::course();
        let poll = survey.questions.first().unwrap();
        assert_eq!(poll.kind, AnswerKind::Poll);
        let option = poll.possible_answers[0].clone();

        let repo = repo().await;
        for (first, last, device, vote) in [
            ("Alice", "Smith", "dev-1", option.as_str()),
            ("Bob", "Jones", "dev-2", "Haskell"),
        ] {
            allow_user(&repo, COURSE_ID, first, last).await.unwrap();
            let user = format!("{first} {last}");
            let mut answers = samples::course_answers();
            answers[0] = Answer::Poll(vote.into());
            let submission = Submission::new(&user, &survey, &answers).with_pass_phrase(COURSE_PASS_PHRASE);
            submit(&repo, COURSE_ID, device, &submission).await.unwrap();
        }

        let results = results(&repo, COURSE_ID).await.unwrap();
        let votes = &results[&poll.id];
        assert_eq!(votes.len(), 2);
        assert!(votes.iter().all(|vote| vote.answer.kind() == AnswerKind::Poll));
        let tally = poll.poll_tally(votes);
        assert_eq!(tally[0], (option, 1));
        assert_eq!(tally.last().unwrap(), &("Haskell".to_string(), 1));

        let blank =
            Submission::new("Carol White", &survey, &survey.empty_answers()).with_pass_phrase(COURSE_PASS_PHRASE);
        let err = submit(&repo, COURSE_ID, "dev-3", &blank).await.unwrap_err();
        assert!(matches!(err, Error::Invalid(Invalid::Answer(_))));
    }

    #[tokio::test]
    async fn answering_twice_fails() {
        let repo = repo().await;
        submit(&repo, SURVEY_ID, "dev-1", &submission("alice")).await.unwrap();
        let err = submit(&repo, SURVEY_ID, "dev-1", &submission("alice"))
            .await
            .unwrap_err();
        assert_eq!(err, Error::AnswerExists);
    }

    #[tokio::test]
    async fn name_is_bound_to_its_device() {
        let repo = repo().await;
        submit(&repo, SURVEY_ID, "dev-1", &submission("alice")).await.unwrap();
        let err = submit(&repo, SURVEY_ID, "dev-2", &submission("alice"))
            .await
            .unwrap_err();
        assert_eq!(err, Error::DeviceMismatch);
    }

    #[tokio::test]
    async fn a_reset_name_is_bound_to_the_next_device_it_submits_from() {
        let repo = repo().await;
        allow_user(&repo, COURSE_ID, "Alice", "Adams").await.unwrap();
        submit(&repo, SURVEY_ID, "dev-1", &submission("Alice Adams"))
            .await
            .unwrap();
        assert!(repo.reset_device("Alice Adams").await.unwrap());

        // Nobody is bound anymore: any device may enter and submit.
        let alice = entry("Alice Adams", COURSE_PASS_PHRASE);
        for device in ["dev-1", "dev-2"] {
            assert!(!bound_elsewhere(&repo, device, "Alice Adams").await.unwrap());
        }
        enter(&repo, COURSE_ID, "dev-2", &alice).await.unwrap();
        submit(&repo, COURSE_ID, "dev-2", &course_submission("Alice Adams"))
            .await
            .unwrap();

        // From then on it is bound to that one, and the old device is free.
        assert!(bound_elsewhere(&repo, "dev-1", "Alice Adams").await.unwrap());
        allow_user(&repo, COURSE_ID, "Bob", "Ray").await.unwrap();
        submit(&repo, COURSE_ID, "dev-1", &course_submission("Bob Ray"))
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn a_reset_name_does_not_take_the_device_of_another_participant() {
        let repo = repo().await;
        allow_user(&repo, COURSE_ID, "Alice", "Adams").await.unwrap();
        submit(&repo, SURVEY_ID, "dev-1", &submission("Alice Adams"))
            .await
            .unwrap();
        submit(&repo, SURVEY_ID, "dev-2", &submission("Bob Ray")).await.unwrap();
        repo.reset_device("Alice Adams").await.unwrap();

        let err = submit(&repo, COURSE_ID, "dev-2", &course_submission("Alice Adams"))
            .await
            .unwrap_err();
        assert_eq!(err, Error::DeviceInUse);
        assert_eq!(repo.device_of("Alice Adams").await.unwrap(), None);
    }

    #[tokio::test]
    async fn device_is_bound_to_one_participant() {
        let repo = repo().await;
        submit(&repo, SURVEY_ID, "dev-1", &submission("alice")).await.unwrap();
        let err = submit(&repo, SURVEY_ID, "dev-1", &submission("bob")).await.unwrap_err();
        assert_eq!(err, Error::DeviceInUse);
    }

    #[tokio::test]
    async fn invalid_submissions_are_rejected_before_storing() {
        let repo = repo().await;

        let err = submit(&repo, 999, "dev-1", &submission("alice")).await.unwrap_err();
        assert_eq!(err, Error::Invalid(Invalid::UnknownSurvey(999)));

        let err = submit(&repo, SURVEY_ID, "dev-1", &submission("")).await.unwrap_err();
        assert_eq!(err, Error::Invalid(Invalid::UserName));

        let err = submit(&repo, SURVEY_ID, " ", &submission("alice")).await.unwrap_err();
        assert_eq!(err, Error::InvalidDeviceId);

        let mut wrong_kind = submission("alice");
        wrong_kind.answers[0].1 = Answer::Text("soon".into());
        let err = submit(&repo, SURVEY_ID, "dev-1", &wrong_kind).await.unwrap_err();
        assert!(matches!(err, Error::Invalid(Invalid::Answer(_))));

        assert_eq!(repo.users().await.unwrap(), Vec::<String>::new());
    }

    #[tokio::test]
    async fn a_name_is_bound_elsewhere_only_on_the_other_devices() {
        let repo = repo().await;
        assert!(!bound_elsewhere(&repo, "dev-1", "alice").await.unwrap());

        submit(&repo, SURVEY_ID, "dev-1", &submission("alice")).await.unwrap();
        assert!(!bound_elsewhere(&repo, "dev-1", "alice").await.unwrap());
        assert!(bound_elsewhere(&repo, "dev-2", "alice").await.unwrap());
        assert!(!bound_elsewhere(&repo, "dev-2", "bob").await.unwrap());
    }

    #[tokio::test]
    async fn bound_elsewhere_rejects_bad_input() {
        let repo = repo().await;
        let err = bound_elsewhere(&repo, "dev-1", " alice").await.unwrap_err();
        assert_eq!(err, Error::Invalid(Invalid::UserName));
        let err = bound_elsewhere(&repo, "", "alice").await.unwrap_err();
        assert_eq!(err, Error::InvalidDeviceId);
    }

    #[tokio::test]
    async fn results_of_unknown_survey_fail() {
        let err = results(&repo().await, 999).await.unwrap_err();
        assert_eq!(err, Error::Invalid(Invalid::UnknownSurvey(999)));
    }

    #[tokio::test]
    async fn a_name_list_survey_needs_the_name_on_its_list_besides_the_pass_phrase() {
        let repo = repo().await;
        let attempt = |user: &str| course_submission(user);
        let err = submit(&repo, COURSE_ID, "dev-1", &attempt("Ada Lovelace"))
            .await
            .unwrap_err();
        assert_eq!(err, Error::NotListed);

        // The list is the survey's own: being on another one does not count.
        allow_user(&repo, SURVEY_ID, "Ada", "Lovelace").await.unwrap();
        let err = submit(&repo, COURSE_ID, "dev-1", &attempt("Ada Lovelace"))
            .await
            .unwrap_err();
        assert_eq!(err, Error::NotListed);

        // Being listed is not enough: the pass phrase is always needed, and a
        // wrong one does not tell whether the name is listed.
        allow_user(&repo, COURSE_ID, "Ada", "Lovelace").await.unwrap();
        for phrase in [PASS_PHRASE, ""] {
            let wrong = attempt("Ada Lovelace").with_pass_phrase(phrase);
            let err = submit(&repo, COURSE_ID, "dev-1", &wrong).await.unwrap_err();
            assert_eq!(err, Error::WrongPassPhrase);
        }
        let err = submit(
            &repo,
            COURSE_ID,
            "dev-1",
            &attempt("Bob Ray").with_pass_phrase(PASS_PHRASE),
        )
        .await
        .unwrap_err();
        assert_eq!(err, Error::WrongPassPhrase);
        // Nothing was stored for the refused attempts.
        assert_eq!(repo.users().await.unwrap(), Vec::<String>::new());

        submit(&repo, COURSE_ID, "dev-1", &attempt("ada LOVELACE"))
            .await
            .unwrap();
        assert_eq!(repo.users().await.unwrap(), ["ada LOVELACE"]);
    }

    #[tokio::test]
    async fn only_a_listed_name_enters_a_name_list_survey() {
        let repo = repo().await;
        allow_user(&repo, COURSE_ID, "Ada", "Lovelace").await.unwrap();
        enter(&repo, COURSE_ID, "dev-1", &entry("ada LOVELACE", COURSE_PASS_PHRASE))
            .await
            .unwrap();
        let err = enter(&repo, COURSE_ID, "dev-1", &entry("Bob Ray", COURSE_PASS_PHRASE))
            .await
            .unwrap_err();
        assert_eq!(err, Error::NotListed);
        // A wrong pass phrase does not tell whether the name is listed.
        for user in ["Ada Lovelace", "Bob Ray"] {
            let err = enter(&repo, COURSE_ID, "dev-1", &entry(user, PASS_PHRASE))
                .await
                .unwrap_err();
            assert_eq!(err, Error::WrongPassPhrase);
        }
        let err = enter(&repo, COURSE_ID, "dev-1", &entry(" Ada", COURSE_PASS_PHRASE))
            .await
            .unwrap_err();
        assert_eq!(err, Error::Invalid(Invalid::UserName));
        let err = enter(&repo, 999, "dev-1", &entry("Ada Lovelace", COURSE_PASS_PHRASE))
            .await
            .unwrap_err();
        assert_eq!(err, Error::Invalid(Invalid::UnknownSurvey(999)));
    }

    #[tokio::test]
    async fn a_survey_without_a_name_list_takes_any_name() {
        let repo = repo().await;
        allow_user(&repo, COURSE_ID, "Ada", "Lovelace").await.unwrap();
        submit(&repo, SURVEY_ID, "dev-1", &submission("Bob Ray")).await.unwrap();
    }

    #[tokio::test]
    async fn names_can_be_taken_off_a_list() {
        let repo = repo().await;
        allow_user(&repo, COURSE_ID, "Ada", "Lovelace").await.unwrap();
        repo.disallow_user(COURSE_ID, "Ada", "Lovelace").await.unwrap();
        let err = submit(&repo, COURSE_ID, "dev-1", &course_submission("Ada Lovelace"))
            .await
            .unwrap_err();
        assert_eq!(err, Error::NotListed);
    }

    #[tokio::test]
    async fn every_survey_takes_only_its_own_pass_phrase() {
        let repo = repo().await;
        allow_user(&repo, COURSE_ID, "Ada", "Lovelace").await.unwrap();
        let course = Submission::new("Ada Lovelace", &samples::course(), &samples::course_answers());
        // The phrase of another survey does not open this one.
        let err = submit(&repo, COURSE_ID, "dev-1", &course.clone().with_pass_phrase(PASS_PHRASE))
            .await
            .unwrap_err();
        assert_eq!(err, Error::WrongPassPhrase);
        let err = submit(&repo, COURSE_ID, "dev-1", &course).await.unwrap_err();
        assert_eq!(err, Error::WrongPassPhrase);
        assert_eq!(repo.users().await.unwrap(), Vec::<String>::new());

        submit(&repo, COURSE_ID, "dev-1", &course_submission("Ada Lovelace"))
            .await
            .unwrap();
        assert_eq!(repo.users().await.unwrap(), ["Ada Lovelace"]);
    }

    #[tokio::test]
    async fn pass_phrase_survey_needs_the_phrase_and_stays_closed_without_one() {
        let plain = submission("Ada Lovelace");
        let mut without = plain.clone();
        without.pass_phrase = None;
        let wrong = plain.clone().with_pass_phrase("nope");

        // Closed until a pass phrase is set, even for a submission without one.
        let repo = MemoryRepo::with_surveys([samples::STARSHIP_JSON]);
        for attempt in [&without, &plain] {
            let err = submit(&repo, SURVEY_ID, "dev-1", attempt).await.unwrap_err();
            assert_eq!(err, Error::WrongPassPhrase);
        }

        repo.set_pass_phrase(SURVEY_ID, PASS_PHRASE).await.unwrap();
        for attempt in [&without, &wrong] {
            let err = submit(&repo, SURVEY_ID, "dev-1", attempt).await.unwrap_err();
            assert_eq!(err, Error::WrongPassPhrase);
        }
        assert_eq!(repo.users().await.unwrap(), Vec::<String>::new());
        let right = plain.clone().with_pass_phrase(&format!(" {PASS_PHRASE} "));
        submit(&repo, SURVEY_ID, "dev-1", &right).await.unwrap();

        // Setting it again replaces it.
        repo.set_pass_phrase(SURVEY_ID, "new one").await.unwrap();
        let err = submit(&repo, SURVEY_ID, "dev-2", &plain).await.unwrap_err();
        assert_eq!(err, Error::WrongPassPhrase);
    }

    #[tokio::test]
    async fn a_pass_phrase_opens_exactly_the_surveys_that_have_it() {
        let repo = MemoryRepo::with_surveys([samples::STARSHIP_JSON, samples::COURSE_JSON, QUIZ]);

        // Nobody set one yet: nothing is right, not even none.
        for attempt in [None, Some(PASS_PHRASE)] {
            let err = open_surveys(&repo, attempt).await.unwrap_err();
            assert_eq!(err, Error::WrongPassPhrase);
        }

        repo.set_pass_phrase(SURVEY_ID, PASS_PHRASE).await.unwrap();
        repo.set_pass_phrase(COURSE_ID, COURSE_PASS_PHRASE).await.unwrap();
        for attempt in [None, Some(""), Some("nope"), Some("Open Sesame"), Some(" open sesame")] {
            let err = open_surveys(&repo, attempt).await.unwrap_err();
            assert_eq!(err, Error::WrongPassPhrase, "{attempt:?}");
        }
        assert_eq!(ids(&open_surveys(&repo, Some(PASS_PHRASE)).await.unwrap()), [SURVEY_ID]);
        assert_eq!(
            ids(&open_surveys(&repo, Some(COURSE_PASS_PHRASE)).await.unwrap()),
            [COURSE_ID]
        );

        // Surveys may share a pass phrase, they all open with it, by id.
        repo.set_pass_phrase(QUIZ_ID, PASS_PHRASE).await.unwrap();
        let open = open_surveys(&repo, Some(PASS_PHRASE)).await.unwrap();
        assert_eq!(ids(&open), [SURVEY_ID, QUIZ_ID]);
        assert_eq!(open[0], samples::starship());

        // A new pass phrase replaces the old one.
        repo.set_pass_phrase(SURVEY_ID, "new one").await.unwrap();
        assert_eq!(ids(&open_surveys(&repo, Some(PASS_PHRASE)).await.unwrap()), [QUIZ_ID]);
        assert_eq!(ids(&open_surveys(&repo, Some("new one")).await.unwrap()), [SURVEY_ID]);
    }

    #[tokio::test]
    async fn uploaded_surveys_are_listed_by_id_and_replaced() {
        let repo = MemoryRepo::default();
        assert_eq!(surveys(&repo).await.unwrap(), Vec::<Survey>::new());
        let err = survey(&repo, SURVEY_ID).await.unwrap_err();
        assert_eq!(err, Error::Invalid(Invalid::UnknownSurvey(SURVEY_ID)));

        // Uploaded out of order.
        let course = upload_survey(&repo, samples::COURSE_JSON).await.unwrap();
        let starship = upload_survey(&repo, samples::STARSHIP_JSON).await.unwrap();
        assert_eq!(course, samples::course());
        assert_eq!(surveys(&repo).await.unwrap(), [starship.clone(), course]);
        assert_eq!(survey(&repo, SURVEY_ID).await.unwrap(), starship);

        let renamed = samples::STARSHIP_JSON.replace("Starship achievements survey", "Renamed");
        upload_survey(&repo, &renamed).await.unwrap();
        assert_eq!(survey(&repo, SURVEY_ID).await.unwrap().description, "Renamed");
        assert_eq!(surveys(&repo).await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn an_invalid_survey_is_not_uploaded() {
        let repo = MemoryRepo::default();
        let with_access = samples::STARSHIP_JSON.replace(r#""link""#, r#""access": "pass_phrase", "link""#);
        for json in ["nonsense", with_access.as_str()] {
            let err = upload_survey(&repo, json).await.unwrap_err();
            assert!(matches!(err, Error::InvalidSurvey(_)), "{json}");
        }
        assert_eq!(surveys(&repo).await.unwrap(), Vec::<Survey>::new());
    }

    #[tokio::test]
    async fn a_corrupt_survey_does_not_hide_the_other_open_surveys() {
        let repo = repo().await;
        repo.set_pass_phrase(COURSE_ID, PASS_PHRASE).await.unwrap();
        repo.save_survey_definition(SURVEY_ID, r#"{"survey_id": 1, "unknown_field": true}"#)
            .await
            .unwrap();
        assert_eq!(ids(&open_surveys(&repo, Some(PASS_PHRASE)).await.unwrap()), [COURSE_ID]);
    }

    #[tokio::test]
    async fn a_corrupt_stored_definition_is_a_repository_error() {
        let repo = MemoryRepo::default();
        repo.save_survey_definition(SURVEY_ID, "{}").await.unwrap();
        assert!(matches!(survey(&repo, SURVEY_ID).await, Err(Error::Repository(_))));
        assert!(matches!(surveys(&repo).await, Err(Error::Repository(_))));
    }

    const QUIZ_ID: u64 = 3;
    const QUIZ: &str = r#"{
        "survey_id": 3,
        "title": "Quiz",
        "description": "A quiz",
        "questions": [
            {"question": "Capital of Belgium", "answer_type": "text", "correct_answer": "Brussels"},
            {"question": "Best language", "answer_type": "poll", "possible_answers": ["C", "Rust"],
             "correct_answer": "Rust"}
        ]
    }"#;

    #[tokio::test]
    async fn scores_rank_the_participants_of_a_scored_survey() {
        let repo = MemoryRepo::default();
        let quiz = upload_survey(&repo, QUIZ).await.unwrap();
        repo.set_pass_phrase(quiz.id, PASS_PHRASE).await.unwrap();
        for (user, device, capital, language) in [
            ("Ann", "dev-1", "brussels", "Rust"),
            ("Bob", "dev-2", "Paris", "Rust"),
            ("Cat", "dev-3", "Paris", "C"),
        ] {
            let answers = [Answer::Text(capital.into()), Answer::Poll(language.into())];
            let submission = Submission::new(user, &quiz, &answers).with_pass_phrase(PASS_PHRASE);
            submit(&repo, quiz.id, device, &submission).await.unwrap();
        }

        let points = |user: &str, points| Score {
            user: user.into(),
            points,
        };
        assert_eq!(
            scores(&repo, quiz.id).await.unwrap(),
            [points("Ann", 2), points("Bob", 1), points("Cat", 0)]
        );
    }

    #[tokio::test]
    async fn a_private_scored_survey_shows_each_participant_only_their_own_score() {
        let repo = MemoryRepo::default();
        let private_quiz = QUIZ.replace(
            r#""description": "A quiz","#,
            r#""description": "A quiz", "private_results": true,"#,
        );
        let quiz = upload_survey(&repo, &private_quiz).await.unwrap();
        assert!(quiz.scored && quiz.private_results);
        repo.set_pass_phrase(quiz.id, PASS_PHRASE).await.unwrap();
        for (user, device, capital) in [("Ann", "dev-1", "Brussels"), ("Bob", "dev-2", "Paris")] {
            let answers = [Answer::Text(capital.into()), Answer::Poll("Rust".into())];
            let submission = Submission::new(user, &quiz, &answers).with_pass_phrase(PASS_PHRASE);
            submit(&repo, quiz.id, device, &submission).await.unwrap();
        }

        assert_eq!(
            users(&visible_results(&repo, quiz.id, Some("dev-2")).await.unwrap()),
            ["Bob"]
        );
        let own = own_results(&repo, quiz.id, &entry("Ann", PASS_PHRASE)).await.unwrap();
        assert_eq!(users(&own), ["Ann"]);
        let points = |user: &str, points| Score {
            user: user.into(),
            points,
        };
        assert_eq!(
            visible_scores(&repo, quiz.id, Some("dev-2")).await.unwrap(),
            [points("Bob", 1)]
        );
        for device in [Some("dev-new"), None] {
            assert_eq!(visible_scores(&repo, quiz.id, device).await.unwrap(), [], "{device:?}");
        }
        // By name and pass phrase, a participant finds their score from any device.
        assert_eq!(
            own_scores(&repo, quiz.id, &entry("ann", PASS_PHRASE)).await.unwrap(),
            [points("Ann", 2)]
        );
        assert_eq!(
            own_scores(&repo, quiz.id, &entry("Ann", "nope")).await.unwrap_err(),
            Error::WrongPassPhrase
        );
        // The administrator still gets the whole ranking.
        assert_eq!(
            scores(&repo, quiz.id).await.unwrap(),
            [points("Ann", 2), points("Bob", 1)]
        );
    }

    #[tokio::test]
    async fn scores_need_a_scored_survey() {
        let repo = repo().await;
        let err = scores(&repo, SURVEY_ID).await.unwrap_err();
        assert_eq!(err, Error::Invalid(Invalid::NotScored(SURVEY_ID)));
        let err = visible_scores(&repo, SURVEY_ID, None).await.unwrap_err();
        assert_eq!(err, Error::Invalid(Invalid::NotScored(SURVEY_ID)));
        let err = own_scores(&repo, SURVEY_ID, &entry("Ann", PASS_PHRASE))
            .await
            .unwrap_err();
        assert_eq!(err, Error::Invalid(Invalid::NotScored(SURVEY_ID)));
        let err = scores(&repo, 999).await.unwrap_err();
        assert_eq!(err, Error::Invalid(Invalid::UnknownSurvey(999)));
    }

    #[tokio::test]
    async fn cleared_answers_can_be_filled_in_again() {
        let repo = repo().await;
        allow_user(&repo, COURSE_ID, "Ada", "Lovelace").await.unwrap();
        submit(&repo, COURSE_ID, "dev-1", &course_submission("Ada Lovelace"))
            .await
            .unwrap();
        submit(&repo, SURVEY_ID, "dev-1", &submission("Ada Lovelace"))
            .await
            .unwrap();

        let course = samples::course();
        assert_eq!(clear_answers(&repo, COURSE_ID, "ada lovelace").await.unwrap(), 4);
        assert_eq!(clear_answers(&repo, COURSE_ID, "Ada Lovelace").await.unwrap(), 0);
        let own = answers_of(&repo, &course, "Ada Lovelace").await.unwrap();
        assert!(own.values().all(Vec::is_empty));
        // The other survey is untouched, and the course can be answered again from the same device.
        let starship = samples::starship();
        let kept = answers_of(&repo, &starship, "Ada Lovelace").await.unwrap();
        assert!(kept.values().all(|answers| answers.len() == 1));
        submit(&repo, COURSE_ID, "dev-1", &course_submission("Ada Lovelace"))
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn clearing_answers_needs_a_known_survey_and_a_valid_name() {
        let repo = repo().await;
        assert_eq!(
            clear_answers(&repo, 999, "Ada Lovelace").await.unwrap_err(),
            Error::Invalid(Invalid::UnknownSurvey(999))
        );
        assert_eq!(
            clear_answers(&repo, SURVEY_ID, " ").await.unwrap_err(),
            Error::Invalid(Invalid::UserName)
        );
    }

    #[tokio::test]
    async fn the_correct_answers_go_to_a_participant_who_answered() {
        let repo = MemoryRepo::default();
        let quiz = upload_survey(&repo, QUIZ).await.unwrap();
        repo.set_pass_phrase(quiz.id, PASS_PHRASE).await.unwrap();
        let answers = [Answer::Text("Paris".into()), Answer::Poll("C".into())];
        let submission = Submission::new("Ann", &quiz, &answers).with_pass_phrase(PASS_PHRASE);
        submit(&repo, quiz.id, "dev-1", &submission).await.unwrap();

        let correct = correct_answers(&repo, quiz.id, &entry("ann", PASS_PHRASE))
            .await
            .unwrap();
        assert_eq!(correct[&quiz.questions[0].id], Answer::Text("Brussels".into()));
        assert_eq!(correct[&quiz.questions[1].id], Answer::Poll("Rust".into()));
    }

    #[tokio::test]
    async fn the_correct_answers_stay_secret_until_answered() {
        let repo = MemoryRepo::default();
        let quiz = upload_survey(&repo, QUIZ).await.unwrap();
        repo.set_pass_phrase(quiz.id, PASS_PHRASE).await.unwrap();
        let answers = [Answer::Text("Paris".into()), Answer::Poll("C".into())];
        let submission = Submission::new("Ann", &quiz, &answers).with_pass_phrase(PASS_PHRASE);
        submit(&repo, quiz.id, "dev-1", &submission).await.unwrap();

        for (entry, expected) in [
            (entry("Bob", PASS_PHRASE), Error::Invalid(Invalid::NotAnswered(QUIZ_ID))),
            (entry("Ann", "wrong"), Error::WrongPassPhrase),
            (entry("Ann", " "), Error::WrongPassPhrase),
            (entry(" Ann", PASS_PHRASE), Error::Invalid(Invalid::UserName)),
        ] {
            assert_eq!(correct_answers(&repo, QUIZ_ID, &entry).await.unwrap_err(), expected);
        }
    }

    #[tokio::test]
    async fn only_a_scored_survey_has_correct_answers() {
        let repo = repo().await;
        submit(&repo, SURVEY_ID, "dev-1", &submission("Ann")).await.unwrap();
        let err = correct_answers(&repo, SURVEY_ID, &entry("Ann", PASS_PHRASE))
            .await
            .unwrap_err();
        assert_eq!(err, Error::Invalid(Invalid::NotScored(SURVEY_ID)));
        let err = correct_answers(&repo, 999, &entry("Ann", PASS_PHRASE))
            .await
            .unwrap_err();
        assert_eq!(err, Error::Invalid(Invalid::UnknownSurvey(999)));
    }

    #[tokio::test]
    async fn adding_the_correct_answers_later_keeps_the_given_answers() {
        let repo = MemoryRepo::default();
        let plain = QUIZ.replace(r#", "correct_answer": "Brussels""#, "").replace(
            r#",
             "correct_answer": "Rust""#,
            "",
        );
        let open = upload_survey(&repo, &plain).await.unwrap();
        assert!(!open.scored);
        repo.set_pass_phrase(open.id, PASS_PHRASE).await.unwrap();
        let answers = [Answer::Text("Brussels".into()), Answer::Poll("Rust".into())];
        let submission = Submission::new("Ann", &open, &answers).with_pass_phrase(PASS_PHRASE);
        submit(&repo, open.id, "dev-1", &submission).await.unwrap();

        let quiz = upload_survey(&repo, QUIZ).await.unwrap();
        assert!(quiz.scored);
        let ann = Score {
            user: "Ann".into(),
            points: 2,
        };
        assert_eq!(scores(&repo, quiz.id).await.unwrap(), [ann]);
    }
}
