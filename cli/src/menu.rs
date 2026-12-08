//! The interactive mode: menus to navigate instead of commands to remember.
//! Every menu builds a [`Commands`] and hands it to [`admin::run`], so it does
//! exactly what the command line does. The questions go through a [`Prompt`],
//! which the terminal implements and the tests script.

use std::iter::once;
use std::path::PathBuf;

use prono::Repo;
use prono_api::Survey;

use crate::admin::{self, describe};
use crate::commands::{Commands, NameAction, SurveyAction, UserAction};
use crate::mail::Mailer;

/// How the menus talk to the administrator. Going back (Esc) is `None`.
pub trait Prompt {
    /// Asks to pick one of `options`; returns its index.
    fn select(&mut self, message: &str, options: &[String]) -> Option<usize>;
    /// Asks for a line of text.
    fn text(&mut self, message: &str) -> Option<String>;
    /// Asks to confirm; `false` unless the administrator agrees.
    fn confirm(&mut self, message: &str) -> bool;
    /// Tells something.
    fn show(&mut self, text: &str);
}

/// Shows the main menu until the administrator quits (Esc).
pub async fn run(repo: &dyn Repo, mailer: &dyn Mailer, prompt: &mut impl Prompt) {
    while let Some(choice) = pick(prompt, "Prono admin (Esc quits)", &["Surveys", "Users"]) {
        match choice {
            0 => surveys_menu(repo, mailer, prompt).await,
            _ => users_menu(repo, mailer, prompt).await,
        }
    }
}

fn pick(prompt: &mut impl Prompt, message: &str, options: &[&str]) -> Option<usize> {
    let options: Vec<String> = options.iter().map(|option| (*option).to_string()).collect();
    prompt.select(message, &options)
}

/// Carries out `command` and shows what came of it.
async fn execute(repo: &dyn Repo, mailer: &dyn Mailer, prompt: &mut impl Prompt, command: Commands) {
    match admin::run(repo, mailer, command).await {
        Ok(message) => prompt.show(&message),
        Err(error) => prompt.show(&format!("error: {error}")),
    }
}

async fn surveys_menu(repo: &dyn Repo, mailer: &dyn Mailer, prompt: &mut impl Prompt) {
    let options = [
        "List the surveys",
        "Upload a survey file",
        "Set the pass phrase of a survey",
        "Manage the name list of a survey",
        "Show the scores of a survey",
        "Show the answers of a survey",
        "Clear the answers of a participant, to fill in again",
    ];
    while let Some(choice) = pick(prompt, "Surveys (Esc goes back)", &options) {
        let action = match choice {
            0 => SurveyAction::List,
            1 => {
                let Some(file) = prompt.text("Path of the survey JSON file:") else {
                    continue;
                };
                SurveyAction::Upload {
                    file: PathBuf::from(file.trim()),
                }
            }
            2 => {
                let Some(survey) = pick_survey(repo, prompt, "Pass phrase of which survey?", |_| true).await else {
                    continue;
                };
                let Some(pass_phrase) = prompt.text("The new pass phrase:") else {
                    continue;
                };
                SurveyAction::PassPhrase {
                    survey_id: survey.id,
                    pass_phrase,
                }
            }
            3 => {
                let Some(action) = name_list_action(repo, prompt).await else {
                    continue;
                };
                SurveyAction::Names { action }
            }
            4 => {
                let Some(survey) = pick_survey(repo, prompt, "Scores of which survey?", |survey| survey.scored).await
                else {
                    continue;
                };
                SurveyAction::Scores { survey_id: survey.id }
            }
            5 => {
                let Some(survey) = pick_survey(repo, prompt, "Answers of which survey?", |_| true).await else {
                    continue;
                };
                let Some(user) = pick_participant(repo, prompt, survey.id).await else {
                    continue;
                };
                SurveyAction::Answers {
                    survey_id: survey.id,
                    user,
                }
            }
            _ => {
                let Some(action) = clear_answers_action(repo, prompt).await else {
                    continue;
                };
                action
            }
        };
        execute(repo, mailer, prompt, Commands::Surveys { action }).await;
    }
}

/// Asks whose answers to which survey to delete, and to confirm.
async fn clear_answers_action(repo: &dyn Repo, prompt: &mut impl Prompt) -> Option<SurveyAction> {
    let survey = pick_survey(repo, prompt, "Clear the answers to which survey?", |_| true).await?;
    let users = match admin::participants(repo, survey.id).await {
        Ok(users) => users,
        Err(error) => {
            prompt.show(&format!("error: {error}"));
            return None;
        }
    };
    let name = pick_one(prompt, "Whose answers?", users, "Nobody answered this survey yet.")?;
    let question = format!(
        "Delete the answers of '{name}' to survey {}? They can fill it in again.",
        survey.id
    );
    prompt.confirm(&question).then_some(SurveyAction::ClearAnswers {
        survey_id: survey.id,
        name,
    })
}

/// Asks which survey with a name list, and what to do with its list.
async fn name_list_action(repo: &dyn Repo, prompt: &mut impl Prompt) -> Option<NameAction> {
    let survey = pick_survey(repo, prompt, "Name list of which survey?", |survey| survey.name_list).await?;
    let survey_id = survey.id;
    match pick(
        prompt,
        "The name list (Esc goes back)",
        &[
            "Show the names",
            "Add a name",
            "Set the e-mail address of a name",
            "Send invitations by e-mail",
            "Copy the names of another survey",
            "Remove a name",
        ],
    )? {
        0 => Some(NameAction::Show { survey_id }),
        1 => {
            let first_name = prompt.text("First name:")?;
            let last_name = prompt.text("Last name:")?;
            let email = prompt.text("E-mail address (optional):");
            Some(NameAction::Allow {
                survey_id,
                first_name,
                last_name,
                email,
            })
        }
        2 => {
            let listed = pick_listed(repo, prompt, survey_id, "E-mail address of which name?").await?;
            let email = prompt.text("E-mail address (empty removes it):");
            Some(NameAction::Email {
                survey_id,
                first_name: listed.first_name,
                last_name: listed.last_name,
                email,
            })
        }
        3 => invite_action(repo, prompt, survey_id).await,
        4 => copy_action(repo, prompt, survey_id).await,
        _ => {
            let listed = pick_listed(repo, prompt, survey_id, "Remove which name?").await?;
            Some(NameAction::Disallow {
                survey_id,
                first_name: listed.first_name,
                last_name: listed.last_name,
            })
        }
    }
}

/// Asks whose name list to copy onto that of survey `survey_id`, and to confirm.
async fn copy_action(repo: &dyn Repo, prompt: &mut impl Prompt, survey_id: u64) -> Option<NameAction> {
    let from = pick_survey(repo, prompt, "Copy the names of which survey?", |survey| {
        survey.name_list && survey.id != survey_id
    })
    .await?;
    let question = format!(
        "Put everybody on the list of survey {} on the list of survey {survey_id}?",
        from.id
    );
    prompt.confirm(&question).then_some(NameAction::Copy {
        from_survey_id: from.id,
        survey_id,
    })
}

/// Asks whom to invite to survey `survey_id`, and to confirm: e-mail cannot
/// be taken back.
async fn invite_action(repo: &dyn Repo, prompt: &mut impl Prompt, survey_id: u64) -> Option<NameAction> {
    let whom = pick(
        prompt,
        "Invite whom? (Esc goes back)",
        &[
            "Everybody with an e-mail address not invited yet",
            "One name, again if invited before",
        ],
    )?;
    let (name, question) = if whom == 0 {
        (
            None,
            format!("Send an invitation to everybody on the list of survey {survey_id} who has none yet?"),
        )
    } else {
        let listed = pick_listed(repo, prompt, survey_id, "Invite which name?").await?;
        let question = format!("Send an invitation to {}?", listed.full_name());
        (Some((listed.first_name, listed.last_name)), question)
    };
    if !prompt.confirm(&question) {
        return None;
    }
    let (first_name, last_name) = name.unzip();
    Some(NameAction::Invite {
        survey_id,
        first_name,
        last_name,
    })
}

/// Asks which name on the list of survey `survey_id`.
async fn pick_listed(
    repo: &dyn Repo,
    prompt: &mut impl Prompt,
    survey_id: u64,
    message: &str,
) -> Option<prono::ListedName> {
    let names = match repo.allowed_users(survey_id).await {
        Ok(names) => names,
        Err(error) => {
            prompt.show(&format!("error: {error}"));
            return None;
        }
    };
    let labels: Vec<String> = names.iter().map(prono::ListedName::full_name).collect();
    let index = pick_index(
        prompt,
        message,
        &labels,
        &format!("Nobody is on the list of survey {survey_id}."),
    )?;
    names.into_iter().nth(index)
}

async fn users_menu(repo: &dyn Repo, mailer: &dyn Mailer, prompt: &mut impl Prompt) {
    let choices = [
        "Show all users",
        "Reset the device of a user",
        "Rename a user",
        "Delete a user",
    ];
    while let Some(choice) = pick(prompt, "Users (Esc goes back)", &choices) {
        let action = if choice == 0 {
            UserAction::Show
        } else {
            let users = match repo.users().await {
                Ok(users) => users,
                Err(error) => {
                    prompt.show(&format!("error: {error}"));
                    continue;
                }
            };
            let question = match choice {
                1 => "Reset the device of which user?",
                2 => "Rename which user?",
                _ => "Delete which user?",
            };
            let Some(name) = pick_one(prompt, question, users, "No users found.") else {
                continue;
            };
            let (sure, action) = match choice {
                1 => (
                    format!("Let '{name}' fill in surveys from whatever device next?"),
                    UserAction::ResetDevice { name },
                ),
                2 => {
                    let Some(new_name) = prompt.text("The new name (First Last):") else {
                        continue;
                    };
                    (
                        format!("Rename '{name}' to '{new_name}'?"),
                        UserAction::Rename { name, new_name },
                    )
                }
                _ => (
                    format!("Delete '{name}' and all their answers?"),
                    UserAction::Delete { name },
                ),
            };
            if !prompt.confirm(&sure) {
                continue;
            }
            action
        };
        execute(repo, mailer, prompt, Commands::Users { action }).await;
    }
}

/// Asks whose answers to show: `Some(None)` is everybody's, `None` is going
/// back (or nobody answered).
async fn pick_participant(repo: &dyn Repo, prompt: &mut impl Prompt, survey_id: u64) -> Option<Option<String>> {
    let users = match admin::participants(repo, survey_id).await {
        Ok(users) => users,
        Err(error) => {
            prompt.show(&format!("error: {error}"));
            return None;
        }
    };
    if users.is_empty() {
        prompt.show("Nobody answered this survey yet.");
        return None;
    }
    let labels: Vec<_> = once("Everybody (a table)".to_string())
        .chain(users.iter().cloned())
        .collect();
    let index = prompt.select("Whose answers?", &labels)?;
    Some(index.checked_sub(1).map(|user| users[user].clone()))
}

/// Asks to pick one of the surveys that pass `filter`.
async fn pick_survey(
    repo: &dyn Repo,
    prompt: &mut impl Prompt,
    message: &str,
    filter: impl Fn(&Survey) -> bool,
) -> Option<Survey> {
    let surveys = match prono::surveys(repo).await {
        Ok(surveys) => surveys.into_iter().filter(|survey| filter(survey)).collect::<Vec<_>>(),
        Err(error) => {
            prompt.show(&format!("error: {error}"));
            return None;
        }
    };
    let labels: Vec<_> = surveys.iter().map(describe).collect();
    let index = pick_index(prompt, message, &labels, "No surveys to choose from.")?;
    surveys.into_iter().nth(index)
}

/// Asks to pick one of `items` (and tells if there are none).
fn pick_one(prompt: &mut impl Prompt, message: &str, items: Vec<String>, none: &str) -> Option<String> {
    let index = pick_index(prompt, message, &items, none)?;
    items.into_iter().nth(index)
}

fn pick_index(prompt: &mut impl Prompt, message: &str, labels: &[String], none: &str) -> Option<usize> {
    if labels.is_empty() {
        prompt.show(none);
        return None;
    }
    prompt.select(message, labels)
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use prono::MemoryRepo;
    use prono_api::{Submission, samples};

    use super::*;
    use crate::mail::Outbox;

    /// What the administrator does next.
    enum Reply {
        /// Picks the option containing this text.
        Pick(&'static str),
        Type(&'static str),
        Yes,
        No,
        /// Esc.
        Back,
    }
    use Reply::{Back, No, Pick, Type, Yes};

    /// Answers the questions in order; once the script is out, it goes back
    /// (so a menu always ends).
    struct Script {
        replies: VecDeque<Reply>,
        shown: Vec<String>,
        /// The options of every `select`.
        menus: Vec<Vec<String>>,
    }

    impl Script {
        fn new(replies: impl IntoIterator<Item = Reply>) -> Self {
            Self {
                replies: replies.into_iter().collect(),
                shown: Vec::new(),
                menus: Vec::new(),
            }
        }
    }

    impl Prompt for Script {
        fn select(&mut self, message: &str, options: &[String]) -> Option<usize> {
            self.menus.push(options.to_vec());
            match self.replies.pop_front()? {
                Pick(text) => Some(
                    options
                        .iter()
                        .position(|option| option.contains(text))
                        .unwrap_or_else(|| panic!("no \"{text}\" in {options:?} of \"{message}\"")),
                ),
                Back => None,
                _ => panic!("\"{message}\" got a reply that is no choice"),
            }
        }

        fn text(&mut self, message: &str) -> Option<String> {
            match self.replies.pop_front()? {
                Type(text) => Some(text.into()),
                Back => None,
                _ => panic!("\"{message}\" got a reply that is no text"),
            }
        }

        fn confirm(&mut self, _message: &str) -> bool {
            match self.replies.pop_front() {
                Some(Yes) => true,
                Some(No) | None => false,
                Some(_) => panic!("a confirmation got a reply that is no answer"),
            }
        }

        fn show(&mut self, text: &str) {
            self.shown.push(text.to_string());
        }
    }

    fn repo() -> MemoryRepo {
        MemoryRepo::with_surveys([samples::STARSHIP_JSON, samples::COURSE_JSON])
    }

    async fn navigate(repo: &MemoryRepo, replies: impl IntoIterator<Item = Reply>) -> Script {
        navigate_mailing(repo, &Outbox::default(), replies).await
    }

    async fn navigate_mailing(repo: &MemoryRepo, outbox: &Outbox, replies: impl IntoIterator<Item = Reply>) -> Script {
        let mut script = Script::new(replies);
        run(repo, outbox, &mut script).await;
        script
    }

    #[tokio::test]
    async fn the_main_menu_ends_with_escape() {
        let script = navigate(&repo(), [Back]).await;
        assert_eq!(script.menus, [["Surveys", "Users"]]);
        assert_eq!(script.shown, Vec::<String>::new());
    }

    #[tokio::test]
    async fn menus_return_to_their_parent_and_stay_after_an_action() {
        let script = navigate(
            &repo(),
            [
                Pick("Surveys"),
                Pick("List"),
                // Still in the surveys menu: list again, then go back, then quit.
                Pick("List"),
                Back,
                Back,
            ],
        )
        .await;
        assert_eq!(script.shown.len(), 2);
        assert!(script.shown[0].contains("Starship"), "{:?}", script.shown);
        // Main, surveys, surveys, surveys, main.
        assert_eq!(script.menus.len(), 5);
    }

    #[tokio::test]
    async fn a_survey_file_is_uploaded_by_path() {
        let repo = MemoryRepo::default();
        let path = std::env::temp_dir().join(format!("prono-cli-menu-{}.json", std::process::id()));
        std::fs::write(&path, samples::COURSE_JSON).unwrap();
        // The path is typed as text: leak it into the script for the test.
        let typed: &'static str = Box::leak(path.to_string_lossy().into_owned().into_boxed_str());
        let script = navigate(&repo, [Pick("Surveys"), Pick("Upload"), Type(typed), Back, Back]).await;
        std::fs::remove_file(path).unwrap();

        assert!(script.shown[0].starts_with("Survey uploaded: 2:"), "{:?}", script.shown);
        assert_eq!(prono::survey(&repo, 2).await.unwrap(), samples::course());
    }

    #[tokio::test]
    async fn an_upload_without_a_path_or_with_a_bad_one_changes_nothing() {
        let repo = MemoryRepo::default();
        let script = navigate(
            &repo,
            [
                Pick("Surveys"),
                Pick("Upload"),
                Back, // no path
                Pick("Upload"),
                Type("/nonexistent.json"),
                Back,
                Back,
            ],
        )
        .await;
        assert_eq!(script.shown.len(), 1);
        assert!(script.shown[0].starts_with("error: cannot read"), "{:?}", script.shown);
        assert_eq!(prono::surveys(&repo).await.unwrap(), Vec::<Survey>::new());
    }

    #[tokio::test]
    async fn scores_are_offered_for_scored_surveys_only() {
        let script = navigate(&repo(), [Pick("Surveys"), Pick("scores"), Back, Back, Back]).await;
        assert_eq!(script.shown, ["No surveys to choose from."]);

        let quiz = r#"{"survey_id": 3, "title": "Quiz", "description": "A quiz",
            "questions": [{"question": "Q?", "answer_type": "text", "correct_answer": "a"}]}"#;
        let repo = MemoryRepo::with_surveys([samples::STARSHIP_JSON, quiz]);
        let script = navigate(&repo, [Pick("Surveys"), Pick("scores"), Pick("Quiz"), Back, Back]).await;
        assert_eq!(script.menus[2], ["3: Quiz (1 questions, scored)"]);
        assert_eq!(script.shown, ["Nobody answered survey 3 yet."]);
    }

    #[tokio::test]
    async fn answers_are_shown_for_everybody_or_one_participant() {
        let repo = repo();
        let survey = prono::survey(&repo, 2).await.unwrap();
        repo.set_pass_phrase(2, "rust rocks").await.unwrap();
        prono::allow_user(&repo, 2, "Ann", "Lee").await.unwrap();
        let submission = Submission::new("Ann Lee", &survey, &samples::course_answers()).with_pass_phrase("rust rocks");
        prono::submit(&repo, 2, "dev-1", &submission).await.unwrap();

        let script = navigate(
            &repo,
            [
                Pick("Surveys"),
                Pick("answers"),
                Pick("Rust course"),
                Pick("Everybody"),
                Pick("answers"),
                Pick("Rust course"),
                Pick("Ann Lee"),
                Back,
                Back,
            ],
        )
        .await;
        assert_eq!(script.menus[3], ["Everybody (a table)", "Ann Lee"]);
        assert!(script.shown[0].contains("Participant | Q1"), "{:?}", script.shown);
        assert_eq!(
            script.shown[1],
            "What is your background: C\nI come to the course!: Of course!\nDo you have any diatery requirements or allergies?: no\nOther requests or questions?: No remarks"
        );
    }

    /// Ann Lee answered the course survey.
    async fn course_answered_by_ann() -> MemoryRepo {
        let repo = repo();
        let survey = prono::survey(&repo, 2).await.unwrap();
        repo.set_pass_phrase(2, "rust rocks").await.unwrap();
        prono::allow_user(&repo, 2, "Ann", "Lee").await.unwrap();
        let submission = Submission::new("Ann Lee", &survey, &samples::course_answers()).with_pass_phrase("rust rocks");
        prono::submit(&repo, 2, "dev-1", &submission).await.unwrap();
        repo
    }

    #[tokio::test]
    async fn the_answers_of_a_participant_are_cleared_after_confirming() {
        let repo = course_answered_by_ann().await;
        let answered = || async { admin::participants(&repo, 2).await.unwrap() };

        // Declined: nothing happens.
        let script = navigate(
            &repo,
            [
                Pick("Surveys"),
                Pick("Clear"),
                Pick("Rust course"),
                Pick("Ann Lee"),
                No,
                Back,
                Back,
            ],
        )
        .await;
        assert!(script.shown.is_empty(), "{:?}", script.shown);
        assert_eq!(answered().await, ["Ann Lee"]);

        let script = navigate(
            &repo,
            [
                Pick("Surveys"),
                Pick("Clear"),
                Pick("Rust course"),
                Pick("Ann Lee"),
                Yes,
                Back,
                Back,
            ],
        )
        .await;
        assert!(
            script.shown[0].contains("Deleted the 4 answers of 'Ann Lee'"),
            "{:?}",
            script.shown
        );
        assert_eq!(answered().await, Vec::<String>::new());
    }

    #[tokio::test]
    async fn clearing_the_answers_of_a_survey_nobody_answered_is_not_offered() {
        let script = navigate(&repo(), [Pick("Surveys"), Pick("Clear"), Pick("Starship"), Back, Back]).await;
        assert_eq!(script.shown, ["Nobody answered this survey yet."]);
    }

    #[tokio::test]
    async fn answers_of_a_survey_nobody_answered_are_not_offered() {
        let script = navigate(
            &repo(),
            [Pick("Surveys"), Pick("answers"), Pick("Starship"), Back, Back],
        )
        .await;
        assert_eq!(script.shown, ["Nobody answered this survey yet."]);
    }

    #[tokio::test]
    async fn users_are_deleted_after_confirming() {
        let repo = repo();
        repo.save_answers("alice", "dev-1", &[]).await.unwrap();
        repo.save_answers("bob", "dev-2", &[]).await.unwrap();

        // Declined: nothing happens.
        navigate(&repo, [Pick("Users"), Pick("Delete"), Pick("alice"), No, Back, Back]).await;
        assert_eq!(repo.users().await.unwrap(), ["alice", "bob"]);

        let script = navigate(
            &repo,
            [
                Pick("Users"),
                Pick("Delete"),
                Pick("alice"),
                Yes,
                Pick("Show"),
                Back,
                Back,
            ],
        )
        .await;
        assert_eq!(script.shown, ["User 'alice' deleted.", "bob"]);
        assert_eq!(repo.users().await.unwrap(), ["bob"]);
    }

    #[tokio::test]
    async fn a_device_is_reset_after_confirming() {
        let repo = repo();
        repo.save_answers("alice", "dev-1", &[]).await.unwrap();

        // Declined: nothing happens.
        navigate(&repo, [Pick("Users"), Pick("Reset"), Pick("alice"), No, Back, Back]).await;
        assert_eq!(repo.device_of("alice").await.unwrap().as_deref(), Some("dev-1"));

        let script = navigate(&repo, [Pick("Users"), Pick("Reset"), Pick("alice"), Yes, Back, Back]).await;
        assert_eq!(
            script.shown,
            ["The device of 'alice' is reset: the next device they submit from becomes theirs."]
        );
        assert_eq!(repo.device_of("alice").await.unwrap(), None);
        assert_eq!(repo.users().await.unwrap(), ["alice"]);
    }

    #[tokio::test]
    async fn a_user_is_renamed_after_confirming() {
        let repo = repo();
        repo.save_answers("alice", "dev-1", &[]).await.unwrap();

        // Declined: nothing happens.
        navigate(
            &repo,
            [
                Pick("Users"),
                Pick("Rename"),
                Pick("alice"),
                Type("Alice Adams"),
                No,
                Back,
                Back,
            ],
        )
        .await;
        assert_eq!(repo.users().await.unwrap(), ["alice"]);

        let script = navigate(
            &repo,
            [
                Pick("Users"),
                Pick("Rename"),
                Pick("alice"),
                Type("Alice Adams"),
                Yes,
                Back,
                Back,
            ],
        )
        .await;
        assert_eq!(script.shown, ["User 'alice' renamed to 'Alice Adams'."]);
        assert_eq!(repo.users().await.unwrap(), ["Alice Adams"]);
    }

    #[tokio::test]
    async fn deleting_with_no_users_says_so() {
        let script = navigate(&repo(), [Pick("Users"), Pick("Delete"), Back, Back]).await;
        assert_eq!(script.shown, ["No users found."]);
    }

    #[tokio::test]
    async fn the_name_list_is_managed_from_the_surveys_menu() {
        let script = navigate(
            &repo(),
            [
                Pick("Surveys"),
                Pick("name list"),
                Pick("Rust course"),
                Pick("Add"),
                Type("Ada"),
                Type("Lovelace"),
                Type("ada@example.org"),
                Pick("name list"),
                Pick("Rust course"),
                Pick("Show"),
                Pick("name list"),
                Pick("Rust course"),
                Pick("e-mail"),
                Pick("Ada Lovelace"),
                Back, // no address: removes it
                Pick("name list"),
                Pick("Rust course"),
                Pick("Show"),
                Pick("name list"),
                Pick("Rust course"),
                Pick("Remove"),
                Pick("Ada Lovelace"),
                Pick("name list"),
                Pick("Rust course"),
                Pick("Show"),
                Back,
                Back,
            ],
        )
        .await;
        // Only the surveys that have a name list are offered.
        assert_eq!(script.menus[2], ["2: Rust course (4 questions)"]);
        assert_eq!(
            script.menus[3],
            [
                "Show the names",
                "Add a name",
                "Set the e-mail address of a name",
                "Send invitations by e-mail",
                "Copy the names of another survey",
                "Remove a name"
            ]
        );
        assert_eq!(
            script.shown,
            [
                "'Ada Lovelace' may answer survey 2.",
                "Ada Lovelace <ada@example.org> [not invited]",
                "'Ada Lovelace' has no e-mail address any more.",
                "Ada Lovelace",
                "'Ada Lovelace' may no longer answer survey 2.",
                "Nobody is on the list of survey 2.",
            ]
        );
    }

    #[tokio::test]
    async fn a_name_list_is_copied_from_another_survey_after_confirming() {
        let repo = MemoryRepo::with_surveys([samples::STARSHIP_JSON, samples::COURSE_JSON, samples::PERSONAL_JSON]);
        prono::allow_user(&repo, 2, "Ada", "Lovelace").await.unwrap();
        let copy = || [Pick("name list"), Pick("Team day"), Pick("Copy")];

        // Declined, or left halfway: nothing is copied.
        let declined = copy().into_iter().chain([Pick("Rust course"), No]);
        let halfway = copy().into_iter().chain([Back]);
        let script = navigate(
            &repo,
            [Pick("Surveys")]
                .into_iter()
                .chain(declined)
                .chain(halfway)
                .chain([Back, Back]),
        )
        .await;
        assert_eq!(script.shown, Vec::<String>::new());
        // Only the other surveys with a name list are offered as a source.
        assert_eq!(script.menus[4], ["2: Rust course (4 questions)"]);
        assert_eq!(repo.allowed_users(6).await.unwrap(), Vec::new());

        let script = navigate(
            &repo,
            [Pick("Surveys")]
                .into_iter()
                .chain(copy())
                .chain([Pick("Rust course"), Yes, Back, Back]),
        )
        .await;
        assert!(
            script.shown[0].starts_with("1 name(s) copied from survey 2 to survey 6"),
            "{:?}",
            script.shown
        );
        assert_eq!(repo.allowed_users(6).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn invitations_are_sent_from_the_name_list_menu_after_confirming() {
        let repo = MemoryRepo::with_surveys([samples::PERSONAL_JSON]);
        for (first, last) in [("Ada", "Lovelace"), ("Bob", "Ray")] {
            prono::allow_user(&repo, 6, first, last).await.unwrap();
            let email = format!("{}@example.org", first.to_lowercase());
            prono::set_email(&repo, 6, first, last, Some(&email)).await.unwrap();
        }
        let outbox = Outbox::default();
        let invite = || {
            [
                Pick("Surveys"),
                Pick("name list"),
                Pick("Team day"),
                Pick("invitations"),
            ]
        };

        // Declined, or left halfway: nothing is sent.
        let declined = invite()
            .into_iter()
            .chain([Pick("Everybody"), No, Pick("name list"), Pick("Team day")]);
        let halfway = [Pick("invitations"), Pick("One name"), Back, Back, Back];
        let script = navigate_mailing(&repo, &outbox, declined.chain(halfway)).await;
        assert_eq!(script.shown, Vec::<String>::new());
        assert_eq!(outbox.sent(), Vec::new());

        let one = invite()
            .into_iter()
            .chain([Pick("One name"), Pick("Bob Ray"), Yes, Back, Back]);
        let script = navigate_mailing(&repo, &outbox, one).await;
        assert_eq!(script.shown, ["Invitation sent to Bob Ray <bob@example.org>."]);

        let everybody = invite().into_iter().chain([Pick("Everybody"), Yes, Back, Back]);
        let script = navigate_mailing(&repo, &outbox, everybody).await;
        assert_eq!(script.shown, ["Invitation sent to Ada Lovelace <ada@example.org>."]);
        let sent: Vec<_> = outbox.sent().into_iter().map(|mail| mail.to).collect();
        assert_eq!(sent, ["bob@example.org", "ada@example.org"]);
    }

    #[tokio::test]
    async fn the_name_list_menu_changes_nothing_when_left_halfway() {
        let repo = repo();
        let script = navigate(
            &repo,
            [
                Pick("Surveys"),
                Pick("name list"),
                Pick("Rust course"),
                Pick("Add"),
                Type("Ada"),
                Back, // no last name
                Pick("name list"),
                Pick("Rust course"),
                Pick("Remove"), // nobody to remove
                Back,
                Back,
            ],
        )
        .await;
        assert_eq!(script.shown, ["Nobody is on the list of survey 2."]);
        assert_eq!(repo.allowed_users(2).await.unwrap(), Vec::<prono::ListedName>::new());

        // Starship has no name list, so there is nothing to choose from.
        let repo = MemoryRepo::with_surveys([samples::STARSHIP_JSON]);
        let script = navigate(&repo, [Pick("Surveys"), Pick("name list"), Back, Back]).await;
        assert_eq!(script.shown, ["No surveys to choose from."]);
    }

    #[tokio::test]
    async fn the_pass_phrase_is_set_from_the_surveys_menu() {
        let repo = repo();
        let script = navigate(
            &repo,
            [
                Pick("Surveys"),
                Pick("pass phrase"),
                Pick("Starship"),
                Type("open sesame"),
                Back, // the surveys menu
                Back, // main
            ],
        )
        .await;
        assert_eq!(script.shown, ["Pass phrase of survey 1 set. It opens survey(s) 1."]);
        assert_eq!(repo.pass_phrases().await.unwrap(), [(1, "open sesame".to_string())]);
    }

    #[tokio::test]
    async fn cancelling_or_a_blank_pass_phrase_changes_nothing() {
        let repo = repo();
        let script = navigate(
            &repo,
            [
                Pick("Surveys"),
                Pick("pass phrase"),
                Pick("Starship"),
                Back, // no pass phrase
                Pick("pass phrase"),
                Back, // no survey
                Pick("pass phrase"),
                Pick("Starship"),
                Type("  "),
                Back,
                Back,
            ],
        )
        .await;
        assert_eq!(script.shown.len(), 1);
        assert!(script.shown[0].starts_with("error:"), "{:?}", script.shown);
        assert_eq!(repo.pass_phrases().await.unwrap(), Vec::<(u64, String)>::new());
    }

    #[tokio::test]
    async fn a_pass_phrase_needs_a_survey_to_choose() {
        let script = navigate(
            &MemoryRepo::default(),
            [Pick("Surveys"), Pick("pass phrase"), Back, Back],
        )
        .await;
        assert_eq!(script.shown, ["No surveys to choose from."]);
    }
}
