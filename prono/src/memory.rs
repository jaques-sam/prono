use std::sync::{Mutex, MutexGuard};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use prono_api::{Answer, Question, UserAnswer};
use uuid::Uuid;

use crate::{Error, ListedName, Repo, Result};

/// An in-memory [`Repo`], for tests.
#[derive(Default)]
pub struct MemoryRepo {
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// `(user, device id)`, no device after a reset
    users: Vec<(String, Option<String>)>,
    /// `(user, question id, answer)`
    answers: Vec<(String, Uuid, Answer)>,
    /// `(survey id, listed name)`
    allowed: Vec<(u64, ListedName)>,
    /// `(survey id, pass phrase)`
    pass_phrases: Vec<(u64, String)>,
    /// `(survey id, definition)`
    surveys: Vec<(u64, String)>,
}

impl MemoryRepo {
    /// A repository that already holds the surveys with the given
    /// definitions, for tests.
    ///
    /// # Panics
    ///
    /// If a definition is not a valid survey.
    #[must_use]
    pub fn with_surveys<'a>(definitions: impl IntoIterator<Item = &'a str>) -> Self {
        let surveys = definitions
            .into_iter()
            .map(|definition| {
                let survey = prono_api::Survey::from_stored_json(definition).expect("a valid survey definition");
                (survey.id, definition.to_string())
            })
            .collect();
        Self {
            state: Mutex::new(State {
                surveys,
                ..State::default()
            }),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

#[async_trait]
impl Repo for MemoryRepo {
    async fn device_of(&self, user: &str) -> Result<Option<String>> {
        Ok(self
            .state()
            .users
            .iter()
            .find(|(u, _)| prono_api::same_name(u, user))
            .and_then(|(_, d)| d.clone()))
    }

    async fn user_of(&self, device_id: &str) -> Result<Option<String>> {
        Ok(self
            .state()
            .users
            .iter()
            .find(|(_, d)| d.as_deref() == Some(device_id))
            .map(|(u, _)| u.clone()))
    }

    async fn save_answers(&self, user: &str, device_id: &str, answers: &[(Uuid, Answer)]) -> Result<()> {
        let mut state = self.state();
        // Like the database: a name matches regardless of case, and its
        // answers are stored under the name as it was first registered.
        let registered = state
            .users
            .iter()
            .find(|(u, _)| prono_api::same_name(u, user))
            .map(|(u, _)| u.clone());
        let user = registered.clone().unwrap_or_else(|| user.to_string());
        let answered = |question_id: &Uuid| state.answers.iter().any(|(u, q, _)| *u == user && q == question_id);
        if answers.iter().any(|(question_id, _)| answered(question_id)) {
            return Err(Error::AnswerExists);
        }
        if registered.is_none() {
            state.users.push((user.clone(), Some(device_id.to_string())));
        } else if let Some((_, device)) = state.users.iter_mut().find(|(u, d)| *u == user && d.is_none()) {
            *device = Some(device_id.to_string());
        }
        for (question_id, answer) in answers {
            state.answers.push((user.clone(), *question_id, answer.clone()));
        }
        Ok(())
    }

    async fn answers(&self, question: &Question) -> Result<Vec<UserAnswer>> {
        Ok(self
            .state()
            .answers
            .iter()
            .filter(|(_, q, _)| *q == question.id)
            .map(|(user, _, answer)| UserAnswer {
                user: user.clone(),
                answer: answer.clone(),
            })
            .collect())
    }

    async fn listed_surveys(&self, user: &str) -> Result<Vec<u64>> {
        // Like the database, names are compared ignoring case.
        Ok(self
            .state()
            .allowed
            .iter()
            .filter(|(_, listed)| prono_api::same_name(&listed.full_name(), user))
            .map(|(survey_id, _)| *survey_id)
            .collect())
    }

    async fn allow_user(&self, survey_id: u64, first_name: &str, last_name: &str, pass_phrase: &str) -> Result<()> {
        let mut state = self.state();
        match listed_mut(&mut state, survey_id, first_name, last_name) {
            Some(listed) => {
                listed.pass_phrase.get_or_insert_with(|| pass_phrase.to_string());
            }
            None => state.allowed.push((
                survey_id,
                ListedName {
                    first_name: first_name.to_string(),
                    last_name: last_name.to_string(),
                    pass_phrase: Some(pass_phrase.to_string()),
                    email: None,
                    invited_at: None,
                },
            )),
        }
        Ok(())
    }

    async fn set_email(&self, survey_id: u64, first_name: &str, last_name: &str, email: Option<&str>) -> Result<bool> {
        let mut state = self.state();
        let Some(listed) = listed_mut(&mut state, survey_id, first_name, last_name) else {
            return Ok(false);
        };
        listed.email = email.map(str::to_string);
        Ok(true)
    }

    async fn mark_invited(&self, survey_id: u64, first_name: &str, last_name: &str, at: DateTime<Utc>) -> Result<()> {
        if let Some(listed) = listed_mut(&mut self.state(), survey_id, first_name, last_name) {
            listed.invited_at = Some(at);
        }
        Ok(())
    }

    async fn disallow_user(&self, survey_id: u64, first_name: &str, last_name: &str) -> Result<()> {
        self.state()
            .allowed
            .retain(|(id, listed)| !(*id == survey_id && is(listed, first_name, last_name)));
        Ok(())
    }

    async fn allowed_users(&self, survey_id: u64) -> Result<Vec<ListedName>> {
        let mut names: Vec<_> = self
            .state()
            .allowed
            .iter()
            .filter(|(id, _)| *id == survey_id)
            .map(|(_, listed)| listed.clone())
            .collect();
        names.sort_by(|a, b| (&a.last_name, &a.first_name).cmp(&(&b.last_name, &b.first_name)));
        Ok(names)
    }

    async fn listed_by_pass_phrase(&self, pass_phrase: &str) -> Result<Vec<u64>> {
        let mut ids: Vec<_> = self
            .state()
            .allowed
            .iter()
            .filter(|(_, listed)| {
                listed
                    .pass_phrase
                    .as_deref()
                    .is_some_and(|own| crate::service::same_personal_pass_phrase(own, pass_phrase))
            })
            .map(|(id, _)| *id)
            .collect();
        ids.dedup();
        Ok(ids)
    }

    async fn pass_phrases(&self) -> Result<Vec<(u64, String)>> {
        Ok(self.state().pass_phrases.clone())
    }

    async fn set_pass_phrase(&self, survey_id: u64, pass_phrase: &str) -> Result<()> {
        let mut state = self.state();
        state.pass_phrases.retain(|(id, _)| *id != survey_id);
        state.pass_phrases.push((survey_id, pass_phrase.to_string()));
        Ok(())
    }

    async fn survey_definition(&self, survey_id: u64) -> Result<Option<String>> {
        Ok(self
            .state()
            .surveys
            .iter()
            .find(|(id, _)| *id == survey_id)
            .map(|(_, definition)| definition.clone()))
    }

    async fn survey_definitions(&self) -> Result<Vec<String>> {
        Ok(self
            .state()
            .surveys
            .iter()
            .map(|(_, definition)| definition.clone())
            .collect())
    }

    async fn save_survey_definition(&self, survey_id: u64, definition: &str) -> Result<()> {
        let mut state = self.state();
        state.surveys.retain(|(id, _)| *id != survey_id);
        state.surveys.push((survey_id, definition.to_string()));
        Ok(())
    }

    async fn reset_device(&self, user: &str) -> Result<bool> {
        let mut state = self.state();
        let Some((_, device)) = state.users.iter_mut().find(|(u, _)| prono_api::same_name(u, user)) else {
            return Ok(false);
        };
        *device = None;
        Ok(true)
    }

    async fn rename_user(&self, user: &str, new_name: &str) -> Result<bool> {
        let mut state = self.state();
        let State { users, answers, .. } = &mut *state;
        let Some((name, _)) = users.iter_mut().find(|(u, _)| prono_api::same_name(u, user)) else {
            return Ok(false);
        };
        let old = std::mem::replace(name, new_name.to_string());
        for (u, _, _) in answers.iter_mut().filter(|(u, _, _)| *u == old) {
            *u = new_name.to_string();
        }
        Ok(true)
    }

    async fn users(&self) -> Result<Vec<String>> {
        Ok(self.state().users.iter().map(|(u, _)| u.clone()).collect())
    }

    async fn delete_answers(&self, user: &str, question_ids: &[Uuid]) -> Result<u64> {
        let mut state = self.state();
        let before = state.answers.len();
        state
            .answers
            .retain(|(u, q, _)| !(prono_api::same_name(u, user) && question_ids.contains(q)));
        Ok((before - state.answers.len()) as u64)
    }

    async fn delete_user(&self, user: &str) -> Result<()> {
        let mut state = self.state();
        state.users.retain(|(u, _)| u != user);
        state.answers.retain(|(u, _, _)| u != user);
        Ok(())
    }
}

/// Whether `listed` is the name `first_name` `last_name`: like in the
/// database, regardless of case.
fn is(listed: &ListedName, first_name: &str, last_name: &str) -> bool {
    prono_api::same_name(&listed.first_name, first_name) && prono_api::same_name(&listed.last_name, last_name)
}

fn listed_mut<'a>(
    state: &'a mut State,
    survey_id: u64,
    first_name: &str,
    last_name: &str,
) -> Option<&'a mut ListedName> {
    state
        .allowed
        .iter_mut()
        .find(|(id, listed)| *id == survey_id && is(listed, first_name, last_name))
        .map(|(_, listed)| listed)
}

#[cfg(test)]
mod tests {
    use prono_api::AnswerKind;

    use super::*;

    const Q1: Uuid = Uuid::from_u128(1);
    const Q2: Uuid = Uuid::from_u128(2);

    fn question(id: Uuid) -> Question {
        Question {
            id,
            text: String::new(),
            kind: AnswerKind::Text,
            possible_answers: Vec::new(),
            answer_optional: false,
            multiline: false,
            other_label: None,
            correct_answer: None,
        }
    }

    fn text(s: &str) -> Answer {
        Answer::Text(s.into())
    }

    #[tokio::test]
    async fn saves_user_and_answers() {
        let repo = MemoryRepo::default();
        repo.save_answers("alice", "dev-1", &[(Q1, text("a"))]).await.unwrap();

        assert_eq!(repo.device_of("alice").await.unwrap().as_deref(), Some("dev-1"));
        assert_eq!(repo.user_of("dev-1").await.unwrap().as_deref(), Some("alice"));
        assert_eq!(repo.users().await.unwrap(), ["alice"]);
        let answers = repo.answers(&question(Q1)).await.unwrap();
        assert_eq!(
            answers,
            [UserAnswer {
                user: "alice".into(),
                answer: text("a")
            }]
        );
    }

    #[tokio::test]
    async fn a_renamed_user_keeps_device_and_answers() {
        let repo = MemoryRepo::default();
        assert!(!repo.rename_user("alice", "bob").await.unwrap());
        repo.save_answers("alice", "dev-1", &[(Q1, text("a"))]).await.unwrap();

        assert!(repo.rename_user("ALICE", "bob").await.unwrap());
        assert_eq!(repo.users().await.unwrap(), ["bob"]);
        assert_eq!(repo.device_of("bob").await.unwrap().as_deref(), Some("dev-1"));
        assert_eq!(repo.answers(&question(Q1)).await.unwrap()[0].user, "bob");
    }

    #[tokio::test]
    async fn a_reset_user_has_no_device_until_the_next_save() {
        let repo = MemoryRepo::default();
        assert!(!repo.reset_device("alice").await.unwrap());

        repo.save_answers("Alice Adams", "dev-1", &[(Q1, text("a"))])
            .await
            .unwrap();
        assert!(repo.reset_device("alice adams").await.unwrap());
        assert_eq!(repo.device_of("Alice Adams").await.unwrap(), None);
        assert_eq!(repo.user_of("dev-1").await.unwrap(), None);
        // Still a user, with the answers.
        assert_eq!(repo.users().await.unwrap(), ["Alice Adams"]);
        assert_eq!(repo.answers(&question(Q1)).await.unwrap().len(), 1);

        repo.save_answers("Alice Adams", "dev-2", &[(Q2, text("b"))])
            .await
            .unwrap();
        assert_eq!(repo.device_of("Alice Adams").await.unwrap().as_deref(), Some("dev-2"));
    }

    #[tokio::test]
    async fn names_match_regardless_of_case_like_in_the_database() {
        let repo = MemoryRepo::default();
        repo.save_answers("Alice Adams", "dev-1", &[(Q1, text("a"))])
            .await
            .unwrap();
        assert_eq!(repo.device_of("alice ADAMS").await.unwrap().as_deref(), Some("dev-1"));

        // The same participant: stored under the name as first registered.
        repo.save_answers("alice adams", "dev-1", &[(Q2, text("b"))])
            .await
            .unwrap();
        assert_eq!(repo.users().await.unwrap(), ["Alice Adams"]);
        assert_eq!(repo.answers(&question(Q2)).await.unwrap()[0].user, "Alice Adams");
        let err = repo
            .save_answers("ALICE ADAMS", "dev-1", &[(Q1, text("c"))])
            .await
            .unwrap_err();
        assert_eq!(err, Error::AnswerExists);
    }

    #[tokio::test]
    async fn rejected_batch_stores_nothing() {
        let repo = MemoryRepo::default();
        repo.save_answers("alice", "dev-1", &[(Q2, text("a"))]).await.unwrap();

        let batch = [(Q1, text("b")), (Q2, text("c"))];
        let err = repo.save_answers("alice", "dev-1", &batch).await.unwrap_err();
        assert_eq!(err, Error::AnswerExists);
        assert_eq!(repo.answers(&question(Q1)).await.unwrap(), Vec::<UserAnswer>::new());
    }

    #[tokio::test]
    async fn delete_user_removes_answers() {
        let repo = MemoryRepo::default();
        repo.save_answers("alice", "dev-1", &[(Q1, text("a"))]).await.unwrap();
        repo.delete_user("alice").await.unwrap();

        assert_eq!(repo.users().await.unwrap(), Vec::<String>::new());
        assert_eq!(repo.answers(&question(Q1)).await.unwrap(), Vec::<UserAnswer>::new());
        assert!(repo.user_of("dev-1").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn delete_answers_only_removes_those_of_the_user_to_the_questions() {
        let repo = MemoryRepo::default();
        repo.save_answers("alice", "dev-1", &[(Q1, text("a")), (Q2, text("b"))])
            .await
            .unwrap();
        repo.save_answers("bob", "dev-2", &[(Q1, text("c"))]).await.unwrap();

        assert_eq!(repo.delete_answers("Alice", &[Q1]).await.unwrap(), 1);
        assert_eq!(repo.delete_answers("alice", &[Q1]).await.unwrap(), 0);
        let users = |answers: Vec<UserAnswer>| answers.into_iter().map(|a| a.user).collect::<Vec<_>>();
        assert_eq!(users(repo.answers(&question(Q1)).await.unwrap()), ["bob"]);
        assert_eq!(users(repo.answers(&question(Q2)).await.unwrap()), ["alice"]);
        // They stay on their device and can answer again.
        assert_eq!(repo.user_of("dev-1").await.unwrap().as_deref(), Some("alice"));
        repo.save_answers("alice", "dev-1", &[(Q1, text("again"))])
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn survey_definitions_are_replaced_by_id() {
        let repo = MemoryRepo::default();
        assert_eq!(repo.survey_definition(1).await.unwrap(), None);

        repo.save_survey_definition(1, "one").await.unwrap();
        repo.save_survey_definition(2, "two").await.unwrap();
        repo.save_survey_definition(1, "uno").await.unwrap();
        assert_eq!(repo.survey_definition(1).await.unwrap().as_deref(), Some("uno"));
        let mut all = repo.survey_definitions().await.unwrap();
        all.sort();
        assert_eq!(all, ["two", "uno"]);
    }
}
