use async_trait::async_trait;
use chrono::{DateTime, Utc};
use prono_api::{Answer, Question, UserAnswer};
use uuid::Uuid;

use crate::Result;

/// A name on the list of a survey (see [`prono_api::Survey::name_list`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedName {
    pub first_name: String,
    pub last_name: String,
    /// The pass phrase of its own, for a survey with
    /// [`personal_pass_phrases`](prono_api::Survey::personal_pass_phrases);
    /// `None` for a name listed before there were any.
    pub pass_phrase: Option<String>,
    /// Where to send an invitation, if known.
    pub email: Option<String>,
    /// When the last invitation was sent, if ever.
    pub invited_at: Option<DateTime<Utc>>,
}

impl ListedName {
    /// The participant's [`prono_api::full_name`].
    #[must_use]
    pub fn full_name(&self) -> String {
        prono_api::full_name(&self.first_name, &self.last_name)
    }
}

/// Where surveys, participants and their answers are stored.
///
/// A participant is identified by name and bound to the device that first
/// submitted for that name, until the binding is reset (see
/// [`Repo::reset_device`]): the next device that submits for it is bound.
// `async_trait` marks its boxed futures `#[must_use]` twice.
#[allow(clippy::double_must_use)]
#[async_trait]
pub trait Repo: Send + Sync {
    /// The device registered for `user`: `None` when the user does not exist,
    /// or has no device (after [`Repo::reset_device`]).
    async fn device_of(&self, user: &str) -> Result<Option<String>>;

    /// The user registered on `device_id`, if any.
    async fn user_of(&self, device_id: &str) -> Result<Option<String>>;

    /// Registers `user` on `device_id` (if new, or without a device) and stores
    /// `answers`, all or nothing.
    ///
    /// # Errors
    ///
    /// [`crate::Error::AnswerExists`] if `user` already answered one of the
    /// questions.
    async fn save_answers(&self, user: &str, device_id: &str, answers: &[(Uuid, Answer)]) -> Result<()>;

    /// Every participant's answer to `question`. Answers are stored as text,
    /// so the question's kind tells how to decode them.
    async fn answers(&self, question: &Question) -> Result<Vec<UserAnswer>>;

    /// The ids of the surveys whose name list holds `user`, given as the
    /// participant's [`prono_api::full_name`] (compared like user names).
    async fn listed_surveys(&self, user: &str) -> Result<Vec<u64>>;

    /// Puts a participant on the name list of survey `survey_id`, with
    /// `pass_phrase` as their own. A name already there keeps its pass
    /// phrase, or gets this one if it had none.
    async fn allow_user(&self, survey_id: u64, first_name: &str, last_name: &str, pass_phrase: &str) -> Result<()>;

    /// Sets, or with `None` removes, the e-mail address of a name on the list
    /// of survey `survey_id`. Returns whether the name is on that list.
    async fn set_email(&self, survey_id: u64, first_name: &str, last_name: &str, email: Option<&str>) -> Result<bool>;

    /// Records that an invitation was sent `at` to a name on the list of
    /// survey `survey_id`.
    async fn mark_invited(&self, survey_id: u64, first_name: &str, last_name: &str, at: DateTime<Utc>) -> Result<()>;

    /// Takes a participant off the name list of survey `survey_id`.
    async fn disallow_user(&self, survey_id: u64, first_name: &str, last_name: &str) -> Result<()>;

    /// The names on the list of survey `survey_id`, by last and first name.
    async fn allowed_users(&self, survey_id: u64) -> Result<Vec<ListedName>>;

    /// The ids of the surveys whose name list gives some name the personal
    /// `pass_phrase`, compared regardless of case (it is typed on phones).
    async fn listed_by_pass_phrase(&self, pass_phrase: &str) -> Result<Vec<u64>>;

    /// The pass phrase of every survey that has one, as `(survey id, pass
    /// phrase)` pairs. Compare them exactly: the database's collation would
    /// ignore case.
    async fn pass_phrases(&self) -> Result<Vec<(u64, String)>>;

    /// Sets, or replaces, the pass phrase of survey `survey_id`.
    async fn set_pass_phrase(&self, survey_id: u64, pass_phrase: &str) -> Result<()>;

    /// The stored definition (the JSON text, see `prono_api::Survey::from_json`)
    /// of survey `survey_id`, if it was uploaded.
    async fn survey_definition(&self, survey_id: u64) -> Result<Option<String>>;

    /// The stored definitions of all surveys.
    async fn survey_definitions(&self) -> Result<Vec<String>>;

    /// Stores the definition of survey `survey_id`, replacing an earlier one.
    async fn save_survey_definition(&self, survey_id: u64, definition: &str) -> Result<()>;

    /// Takes `user` off their device, so they can fill in a survey from
    /// whatever device next; that device becomes theirs. Their answers stay.
    /// Returns whether the user exists.
    async fn reset_device(&self, user: &str) -> Result<bool>;

    /// Renames `user` to `new_name`; their device and answers stay. Does not
    /// check `new_name`, nor whether another user has it. Returns whether
    /// `user` exists.
    async fn rename_user(&self, user: &str, new_name: &str) -> Result<bool>;

    /// The names of all participants.
    async fn users(&self) -> Result<Vec<String>>;

    /// Deletes the answers `user` gave to the questions `question_ids`, and
    /// returns how many there were. The user and their device stay, so they
    /// can answer those questions again.
    async fn delete_answers(&self, user: &str, question_ids: &[Uuid]) -> Result<u64>;

    /// Deletes `user` and all their answers.
    async fn delete_user(&self, user: &str) -> Result<()>;
}
