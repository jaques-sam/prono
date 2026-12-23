//! Carries out a [`Commands`] against the repository. The command line and
//! the interactive menu both end up here, so they cannot disagree.

use std::iter::once;

use prono::{ListedName, Repo};
use prono_api::{Answer, Question, Results, Survey, check_name_parts, check_user_name, same_name};

use crate::commands::{Commands, NameAction, SurveyAction, UserAction};
use crate::mail::{Mail, Mailer, SURVEY_URL};

/// Runs `command` and returns what to tell the administrator. Only
/// [`NameAction::Invite`] uses `mailer`.
///
/// # Errors
///
/// A message for the administrator when the command cannot be carried out.
pub async fn run(repo: &dyn Repo, mailer: &dyn Mailer, command: Commands) -> Result<String, String> {
    match command {
        Commands::Surveys { action } => surveys(repo, mailer, action).await,
        Commands::Users { action } => users(repo, action).await,
    }
}

async fn surveys(repo: &dyn Repo, mailer: &dyn Mailer, action: SurveyAction) -> Result<String, String> {
    match action {
        SurveyAction::List => {
            let surveys = prono::surveys(repo).await.map_err(|e| e.to_string())?;
            if surveys.is_empty() {
                return Ok("No surveys yet. Upload one with `surveys upload <file>`.".into());
            }
            let closed = closed_surveys(repo, &surveys).await?;
            Ok(lines(surveys.iter().map(|survey| {
                let note = if closed.contains(&survey.id) { CLOSED } else { "" };
                format!("{}{note}", describe(survey))
            })))
        }
        SurveyAction::Upload { file } => {
            let json = std::fs::read_to_string(&file).map_err(|e| format!("cannot read {}: {e}", file.display()))?;
            let survey = Survey::from_json(&json).map_err(|e| format!("invalid survey in {}: {e}", file.display()))?;
            let replaced = repo
                .survey_definition(survey.id)
                .await
                .map_err(|e| e.to_string())?
                .is_some();
            prono::upload_survey(repo, &json).await.map_err(|e| e.to_string())?;
            let verb = if replaced { "replaced" } else { "uploaded" };
            let message = format!("Survey {verb}: {}", describe(&survey));
            if closed_surveys(repo, std::slice::from_ref(&survey)).await?.is_empty() {
                return Ok(message);
            }
            Ok(format!(
                "{message}\nNobody can open it until it has a pass phrase: `surveys pass-phrase {} <pass phrase>`.",
                survey.id
            ))
        }
        SurveyAction::PassPhrase { survey_id, pass_phrase } => set_pass_phrase(repo, survey_id, &pass_phrase).await,
        SurveyAction::Names { action } => names(repo, mailer, action).await,
        SurveyAction::Scores { survey_id } => {
            let scores = prono::scores(repo, survey_id).await.map_err(|e| e.to_string())?;
            if scores.is_empty() {
                return Ok(format!("Nobody answered survey {survey_id} yet."));
            }
            Ok(lines(
                scores.iter().map(|score| format!("{}: {}", score.user, score.points)),
            ))
        }
        SurveyAction::Answers { survey_id, user } => {
            let survey = prono::survey(repo, survey_id).await.map_err(|e| e.to_string())?;
            let results = prono::results(repo, survey_id).await.map_err(|e| e.to_string())?;
            answers(&survey, &results, user.as_deref())
        }
        SurveyAction::ClearAnswers { survey_id, name } => {
            let name = name.trim();
            let deleted = prono::clear_answers(repo, survey_id, name)
                .await
                .map_err(|e| e.to_string())?;
            if deleted == 0 {
                return Err(format!("'{name}' did not answer survey {survey_id}"));
            }
            Ok(format!(
                "Deleted the {deleted} answers of '{name}' to survey {survey_id}: they can fill it in again."
            ))
        }
    }
}

/// Appended to a survey that nobody can open yet.
const CLOSED: &str = " [closed: no pass phrase]";

/// The ids of those of `surveys` that have no pass phrase. A survey with
/// personal pass phrases needs none: the names on its list open it.
async fn closed_surveys(repo: &dyn Repo, surveys: &[Survey]) -> Result<Vec<u64>, String> {
    let pass_phrases = repo.pass_phrases().await.map_err(|e| e.to_string())?;
    Ok(surveys
        .iter()
        .filter(|survey| !survey.personal_pass_phrases)
        .map(|survey| survey.id)
        .filter(|id| !pass_phrases.iter().any(|(with, _)| with == id))
        .collect())
}

/// Sets the pass phrase of survey `survey_id` and tells which surveys it
/// opens now: those that share it are shown together.
async fn set_pass_phrase(repo: &dyn Repo, survey_id: u64, pass_phrase: &str) -> Result<String, String> {
    prono::survey(repo, survey_id).await.map_err(|e| e.to_string())?;
    let pass_phrase = pass_phrase.trim();
    if pass_phrase.is_empty() {
        return Err("the pass phrase must not be blank".into());
    }
    repo.set_pass_phrase(survey_id, pass_phrase)
        .await
        .map_err(|e| e.to_string())?;
    let mut opened: Vec<_> = repo
        .pass_phrases()
        .await
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|(_, stored)| stored == pass_phrase)
        .map(|(id, _)| id)
        .collect();
    opened.sort_unstable();
    let opened = opened.iter().map(u64::to_string).collect::<Vec<_>>().join(", ");
    Ok(format!(
        "Pass phrase of survey {survey_id} set. It opens survey(s) {opened}."
    ))
}

/// Changes or shows the name list of a survey that has one, or invites the
/// names on it.
async fn names(repo: &dyn Repo, mailer: &dyn Mailer, action: NameAction) -> Result<String, String> {
    match action {
        NameAction::Allow {
            survey_id,
            first_name,
            last_name,
            email,
        } => {
            let survey = require_name_list(repo, survey_id).await?;
            let name = check_name_parts(&first_name, &last_name).map_err(|e| e.to_string())?;
            let pass_phrase = prono::allow_user(repo, survey_id, &first_name, &last_name)
                .await
                .map_err(|e| e.to_string())?;
            if email.is_some() {
                prono::set_email(repo, survey_id, &first_name, &last_name, email.as_deref())
                    .await
                    .map_err(|e| e.to_string())?;
            }
            let allowed = format!("'{name}' may answer survey {survey_id}.");
            if survey.personal_pass_phrases {
                Ok(format!("{allowed} Their personal pass phrase: {pass_phrase}"))
            } else {
                Ok(allowed)
            }
        }
        NameAction::Email {
            survey_id,
            first_name,
            last_name,
            email,
        } => {
            require_name_list(repo, survey_id).await?;
            let name = check_name_parts(&first_name, &last_name).map_err(|e| e.to_string())?;
            prono::set_email(repo, survey_id, &first_name, &last_name, email.as_deref())
                .await
                .map_err(|e| format!("{e} ('{name}', survey {survey_id})"))?;
            match email.as_deref().map(str::trim).filter(|email| !email.is_empty()) {
                Some(email) => Ok(format!("The e-mail address of '{name}' is {email}.")),
                None => Ok(format!("'{name}' has no e-mail address any more.")),
            }
        }
        NameAction::Invite {
            survey_id,
            first_name,
            last_name,
        } => invite(repo, mailer, survey_id, first_name.zip(last_name)).await,
        NameAction::Copy {
            from_survey_id,
            survey_id,
        } => copy_names(repo, from_survey_id, survey_id).await,
        NameAction::Disallow {
            survey_id,
            first_name,
            last_name,
        } => {
            require_name_list(repo, survey_id).await?;
            let name = check_name_parts(&first_name, &last_name).map_err(|e| e.to_string())?;
            repo.disallow_user(survey_id, first_name.trim(), last_name.trim())
                .await
                .map_err(|e| e.to_string())?;
            Ok(format!("'{name}' may no longer answer survey {survey_id}."))
        }
        NameAction::Show { survey_id } => {
            let survey = require_name_list(repo, survey_id).await?;
            let names = repo.allowed_users(survey_id).await.map_err(|e| e.to_string())?;
            if names.is_empty() {
                return Ok(format!("Nobody is on the list of survey {survey_id}."));
            }
            Ok(lines(names.iter().map(|listed| describe_listed(&survey, listed))))
        }
    }
}

/// Puts every name on the list of survey `from_survey_id` on that of survey
/// `survey_id`, with its e-mail address. A name already there is left alone;
/// the others get a pass phrase of their own, and no invitation yet.
async fn copy_names(repo: &dyn Repo, from_survey_id: u64, survey_id: u64) -> Result<String, String> {
    if from_survey_id == survey_id {
        return Err("a list cannot be copied onto itself".into());
    }
    require_name_list(repo, from_survey_id).await?;
    let survey = require_name_list(repo, survey_id).await?;
    let source = repo.allowed_users(from_survey_id).await.map_err(|e| e.to_string())?;
    if source.is_empty() {
        return Err(format!("Nobody is on the list of survey {from_survey_id}."));
    }
    let present = repo.allowed_users(survey_id).await.map_err(|e| e.to_string())?;
    let (already, new): (Vec<_>, Vec<_>) = source.into_iter().partition(|listed| {
        present
            .iter()
            .any(|there| same_name(&there.full_name(), &listed.full_name()))
    });
    let mut added = Vec::new();
    for listed in &new {
        prono::allow_user(repo, survey_id, &listed.first_name, &listed.last_name)
            .await
            .map_err(|e| format!("{e} ('{}', survey {survey_id})", listed.full_name()))?;
        if listed.email.is_some() {
            prono::set_email(
                repo,
                survey_id,
                &listed.first_name,
                &listed.last_name,
                listed.email.as_deref(),
            )
            .await
            .map_err(|e| format!("{e} ('{}', survey {survey_id})", listed.full_name()))?;
        }
        added.push(listed.full_name());
    }
    let mut report = format!(
        "{} name(s) copied from survey {from_survey_id} to survey {survey_id}, {} already on it.",
        new.len(),
        already.len()
    );
    if survey.personal_pass_phrases && !new.is_empty() {
        let copied = repo.allowed_users(survey_id).await.map_err(|e| e.to_string())?;
        let passed = copied
            .iter()
            .filter(|listed| added.iter().any(|name| same_name(name, &listed.full_name())))
            .map(|listed| describe_listed(&survey, listed));
        report = format!("{report}\n{}", lines(passed));
    }
    Ok(report)
}

/// E-mails an invitation to survey `survey_id` to `name`, or to every name
/// on its list that has an e-mail address and no invitation yet, and records
/// when it was sent.
///
/// # Errors
///
/// A line for every name that could not be invited (after trying all), or
/// why nobody could.
async fn invite(
    repo: &dyn Repo,
    mailer: &dyn Mailer,
    survey_id: u64,
    name: Option<(String, String)>,
) -> Result<String, String> {
    let survey = require_name_list(repo, survey_id).await?;
    let shared_pass_phrase = if survey.personal_pass_phrases {
        None
    } else {
        let pass_phrases = repo.pass_phrases().await.map_err(|e| e.to_string())?;
        let shared = pass_phrases.into_iter().find(|(id, _)| *id == survey_id);
        let (_, pass_phrase) = shared.ok_or_else(|| {
            format!(
                "survey {survey_id} has no pass phrase to invite with: `surveys pass-phrase {survey_id} <pass phrase>`"
            )
        })?;
        Some(pass_phrase)
    };
    let listed = repo.allowed_users(survey_id).await.map_err(|e| e.to_string())?;
    let invitees: Vec<&ListedName> = match &name {
        Some((first_name, last_name)) => {
            let name = check_name_parts(first_name, last_name).map_err(|e| e.to_string())?;
            let one = listed
                .iter()
                .find(|listed| prono_api::same_name(&listed.full_name(), &name))
                .ok_or_else(|| format!("'{name}' is not on the list of survey {survey_id}"))?;
            if one.email.is_none() {
                return Err(format!(
                    "'{name}' has no e-mail address: `surveys names email {survey_id} <first name> <last name> <address>`"
                ));
            }
            vec![one]
        }
        None => listed
            .iter()
            .filter(|listed| listed.email.is_some() && listed.invited_at.is_none())
            .collect(),
    };
    if invitees.is_empty() {
        return Ok(format!(
            "Nobody on the list of survey {survey_id} is waiting for an invitation (only names with an \
             e-mail address get one). `surveys names invite {survey_id} <first name> <last name>` sends one again."
        ));
    }

    let mut report = Vec::new();
    let mut failed = false;
    for listed in invitees {
        let name = listed.full_name();
        let Some(pass_phrase) = shared_pass_phrase.as_deref().or(listed.pass_phrase.as_deref()) else {
            failed = true;
            report.push(format!("'{name}' has no pass phrase yet: add the name again."));
            continue;
        };
        let mail = invitation(&survey, listed, pass_phrase);
        match mailer.send(&mail) {
            Ok(()) => {
                repo.mark_invited(
                    survey_id,
                    &listed.first_name,
                    &listed.last_name,
                    time::OffsetDateTime::now_utc(),
                )
                .await
                .map_err(|e| format!("sent to '{name}', but not recorded: {e}"))?;
                report.push(format!("Invitation sent to {name} <{}>.", mail.to));
            }
            Err(err) => {
                failed = true;
                report.push(format!("Could not invite {name} <{}>: {err}", mail.to));
            }
        }
    }
    let report = lines(report);
    if failed { Err(report) } else { Ok(report) }
}

/// The invitation of `listed`, who has an e-mail address, to `survey`.
fn invitation(survey: &Survey, listed: &ListedName, pass_phrase: &str) -> Mail {
    let personal = if survey.personal_pass_phrases {
        "\nThis pass phrase is yours alone: please keep it to yourself.\n"
    } else {
        ""
    };
    let body = format!(
        "Hello {first_name},\n\
         \n\
         You are invited to the survey \"{title}\".\n\
         \n\
         Open {SURVEY_URL} and enter:\n\
         \n\
         \x20   First name:  {first_name}\n\
         \x20   Last name:   {last_name}\n\
         \x20   Pass phrase: {pass_phrase}\n\
         {personal}\
         \n\
         This e-mail was sent automatically: replies are not read.\n",
        first_name = listed.first_name,
        last_name = listed.last_name,
        title = survey.title,
    );
    Mail {
        to_name: listed.full_name(),
        to: listed.email.clone().unwrap_or_default(),
        subject: format!("Invitation: {}", survey.title),
        body,
    }
}

/// A line of the name list of `survey`: the name, its e-mail address and
/// whether it was invited, and its pass phrase if the survey asks for it.
fn describe_listed(survey: &Survey, listed: &ListedName) -> String {
    let email = match (&listed.email, listed.invited_at) {
        (None, _) => String::new(),
        (Some(email), None) => format!(" <{email}> [not invited]"),
        (Some(email), Some(at)) => {
            format!(
                " <{email}> [invited {} {:02}:{:02} UTC]",
                at.date(),
                at.hour(),
                at.minute()
            )
        }
    };
    let pass_phrase = match (&listed.pass_phrase, survey.personal_pass_phrases) {
        (_, false) => String::new(),
        (Some(pass_phrase), true) => format!(": {pass_phrase}"),
        // Listed before there were personal pass phrases.
        (None, true) => ": no pass phrase yet, add the name again".into(),
    };
    format!("{}{email}{pass_phrase}", listed.full_name())
}

/// Survey `survey_id`, unless it does not exist or has no name list: a list
/// of a survey that does not check it would silently do nothing.
async fn require_name_list(repo: &dyn Repo, survey_id: u64) -> Result<Survey, String> {
    let survey = prono::survey(repo, survey_id).await.map_err(|e| e.to_string())?;
    if survey.name_list {
        Ok(survey)
    } else {
        Err(format!(
            "survey {survey_id} has no name list: add `\"name_list\": true` to its definition and upload it again"
        ))
    }
}

/// The names of everybody who answered survey `survey_id`, in order.
///
/// # Errors
///
/// A message for the administrator when the answers cannot be read.
pub async fn participants(repo: &dyn Repo, survey_id: u64) -> Result<Vec<String>, String> {
    let results = prono::results(repo, survey_id).await.map_err(|e| e.to_string())?;
    Ok(participants_in(&results).into_iter().map(str::to_string).collect())
}

fn participants_in(results: &Results) -> Vec<&str> {
    let mut users: Vec<_> = results.values().flatten().map(|found| found.user.as_str()).collect();
    users.sort_unstable();
    users.dedup();
    users
}

/// The answers of `user` (matched ignoring case), or a table of everybody's.
fn answers(survey: &Survey, results: &Results, user: Option<&str>) -> Result<String, String> {
    let users = participants_in(results);
    let Some(user) = user.map(str::trim) else {
        if users.is_empty() {
            return Ok(format!("Nobody answered survey {} yet.", survey.id));
        }
        return Ok(table(survey, results, &users));
    };
    let user = users
        .into_iter()
        .find(|name| prono_api::same_name(name, user))
        .ok_or_else(|| format!("'{user}' did not answer survey {}", survey.id))?;
    Ok(lines(survey.questions.iter().map(|question| {
        format!("{}: {}", question.text, cell(answer_of(results, question, user)))
    })))
}

/// The questions numbered, then a row per participant and a column per
/// question (`-` where they did not answer).
fn table(survey: &Survey, results: &Results, users: &[&str]) -> String {
    let legend = survey
        .questions
        .iter()
        .enumerate()
        .map(|(index, question)| format!("Q{}: {}", index + 1, question.text));
    let header: Vec<String> = once("Participant".to_string())
        .chain((1..=survey.questions.len()).map(|number| format!("Q{number}")))
        .collect();
    let rows: Vec<Vec<String>> = users
        .iter()
        .map(|user| {
            once((*user).to_string())
                .chain(
                    survey
                        .questions
                        .iter()
                        .map(|question| cell(answer_of(results, question, user))),
                )
                .collect()
        })
        .collect();
    let widths: Vec<usize> = (0..header.len())
        .map(|column| {
            once(&header)
                .chain(&rows)
                .map(|row| row[column].chars().count())
                .max()
                .unwrap_or_default()
        })
        .collect();
    let format_row = |row: &[String]| {
        let padded = row.iter().zip(&widths).map(|(text, width)| format!("{text:<width$}"));
        padded.collect::<Vec<_>>().join(" | ").trim_end().to_string()
    };
    let separator = widths
        .iter()
        .map(|width| "-".repeat(*width))
        .collect::<Vec<_>>()
        .join("-+-");
    let body = once(format_row(&header))
        .chain(once(separator))
        .chain(rows.iter().map(|row| format_row(row)));
    format!("{}\n\n{}", lines(legend), lines(body))
}

fn answer_of<'a>(results: &'a Results, question: &Question, user: &str) -> Option<&'a Answer> {
    let found = results.get(&question.id)?.iter().find(|found| found.user == user)?;
    Some(&found.answer)
}

/// An answer on one line, `-` for none.
fn cell(answer: Option<&Answer>) -> String {
    answer.map_or_else(
        || "-".to_string(),
        |answer| answer.to_string().split_whitespace().collect::<Vec<_>>().join(" "),
    )
}

/// `1: SpaceX survey (4 questions, scored)`
#[must_use]
pub fn describe(survey: &Survey) -> String {
    let scored = if survey.scored { ", scored" } else { "" };
    format!(
        "{}: {} ({} questions{scored})",
        survey.id,
        survey.title,
        survey.questions.len()
    )
}

async fn users(repo: &dyn Repo, action: UserAction) -> Result<String, String> {
    match action {
        UserAction::Show => {
            let users = repo.users().await.map_err(|e| e.to_string())?;
            if users.is_empty() {
                return Ok("No users found.".into());
            }
            Ok(lines(users))
        }
        UserAction::ResetDevice { name } => {
            if !repo.reset_device(&name).await.map_err(|e| e.to_string())? {
                return Err(format!("Unknown user '{name}'"));
            }
            Ok(format!(
                "The device of '{name}' is reset: the next device they submit from becomes theirs."
            ))
        }
        UserAction::Rename { name, new_name } => {
            check_user_name(&new_name).map_err(|e| e.to_string())?;
            let taken = repo.users().await.map_err(|e| e.to_string())?;
            // Only the same user may keep the name, to change its case.
            if taken.iter().any(|u| same_name(u, &new_name) && !same_name(u, &name)) {
                return Err(format!("'{new_name}' is already taken by another user"));
            }
            if !repo.rename_user(&name, &new_name).await.map_err(|e| e.to_string())? {
                return Err(format!("Unknown user '{name}'"));
            }
            Ok(format!("User '{name}' renamed to '{new_name}'."))
        }
        UserAction::Delete { name } => {
            repo.delete_user(&name).await.map_err(|e| e.to_string())?;
            Ok(format!("User '{name}' deleted."))
        }
    }
}

fn lines(items: impl IntoIterator<Item = String>) -> String {
    items.into_iter().collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use prono::MemoryRepo;
    use prono_api::samples;

    use super::*;
    use crate::mail::Outbox;

    fn repo() -> MemoryRepo {
        MemoryRepo::with_surveys([samples::STARSHIP_JSON, samples::COURSE_JSON])
    }

    async fn ok(repo: &MemoryRepo, command: Commands) -> String {
        run(repo, &Outbox::default(), command).await.unwrap()
    }

    async fn err(repo: &MemoryRepo, command: Commands) -> String {
        run(repo, &Outbox::default(), command).await.unwrap_err()
    }

    fn survey_action(action: SurveyAction) -> Commands {
        Commands::Surveys { action }
    }

    fn pass_phrase(survey_id: u64, pass_phrase: &str) -> Commands {
        survey_action(SurveyAction::PassPhrase {
            survey_id,
            pass_phrase: pass_phrase.into(),
        })
    }

    /// A survey file of its own in the temp directory.
    fn survey_file(name: &str, content: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("prono-cli-{}-{name}", std::process::id()));
        std::fs::write(&path, content).unwrap();
        path
    }

    #[tokio::test]
    async fn surveys_are_listed_and_those_without_a_pass_phrase_say_so() {
        let empty = MemoryRepo::default();
        let message = ok(&empty, survey_action(SurveyAction::List)).await;
        assert!(message.contains("No surveys yet"), "{message}");

        let repo = repo();
        let listed = ok(&repo, survey_action(SurveyAction::List)).await;
        let expected = [
            "1: SpaceX Starship (4 questions) [closed: no pass phrase]",
            "2: Rust course (4 questions) [closed: no pass phrase]",
        ];
        assert_eq!(listed, expected.join("\n"));

        ok(&repo, pass_phrase(1, "open sesame")).await;
        let listed = ok(&repo, survey_action(SurveyAction::List)).await;
        let expected = [
            "1: SpaceX Starship (4 questions)",
            "2: Rust course (4 questions) [closed: no pass phrase]",
        ];
        assert_eq!(listed, expected.join("\n"));
    }

    #[tokio::test]
    async fn uploading_a_survey_file_stores_or_replaces_it() {
        let repo = MemoryRepo::default();
        let file = survey_file("upload.json", samples::STARSHIP_JSON);
        let message = ok(&repo, survey_action(SurveyAction::Upload { file: file.clone() })).await;
        assert!(message.starts_with("Survey uploaded: 1:"), "{message}");
        assert!(message.contains("`surveys pass-phrase 1 <pass phrase>`"), "{message}");
        assert_eq!(prono::survey(&repo, 1).await.unwrap(), samples::starship());

        // Replacing keeps the pass phrase, so there is nothing to remind of.
        ok(&repo, pass_phrase(1, "open sesame")).await;
        let message = ok(&repo, survey_action(SurveyAction::Upload { file: file.clone() })).await;
        assert!(message.starts_with("Survey replaced: 1:"), "{message}");
        assert!(!message.contains("pass-phrase"), "{message}");
        std::fs::remove_file(file).unwrap();
    }

    #[tokio::test]
    async fn invalid_or_missing_survey_files_are_reported() {
        let repo = MemoryRepo::default();
        let with_access = samples::STARSHIP_JSON.replace(r#""link""#, r#""access": "pass_phrase", "link""#);
        let file = survey_file("with-access.json", &with_access);
        let message = err(&repo, survey_action(SurveyAction::Upload { file: file.clone() })).await;
        assert!(
            message.contains("invalid survey") && message.contains("access"),
            "{message}"
        );
        std::fs::remove_file(file).unwrap();

        let missing = PathBuf::from("/nonexistent/survey.json");
        let message = err(&repo, survey_action(SurveyAction::Upload { file: missing })).await;
        assert!(message.contains("cannot read"), "{message}");
        assert_eq!(prono::surveys(&repo).await.unwrap(), Vec::<Survey>::new());
    }

    fn names(action: NameAction) -> Commands {
        survey_action(SurveyAction::Names { action })
    }

    fn allow(survey_id: u64, first_name: &str, last_name: &str) -> Commands {
        names(NameAction::Allow {
            survey_id,
            first_name: first_name.into(),
            last_name: last_name.into(),
            email: None,
        })
    }

    fn email(survey_id: u64, first_name: &str, last_name: &str, email: Option<&str>) -> Commands {
        names(NameAction::Email {
            survey_id,
            first_name: first_name.into(),
            last_name: last_name.into(),
            email: email.map(Into::into),
        })
    }

    #[tokio::test]
    async fn a_listed_name_gets_an_email_address_to_be_invited_at() {
        let repo = repo();
        let show = || names(NameAction::Show { survey_id: 2 });
        let ada = NameAction::Allow {
            survey_id: 2,
            first_name: "Ada".into(),
            last_name: "Lovelace".into(),
            email: Some("ada@example.org".into()),
        };
        ok(&repo, names(ada)).await;
        assert_eq!(ok(&repo, show()).await, "Ada Lovelace <ada@example.org> [not invited]");

        assert_eq!(
            ok(&repo, email(2, "ada", "lovelace", Some("ada@lovelace.org"))).await,
            "The e-mail address of 'ada lovelace' is ada@lovelace.org."
        );
        assert_eq!(ok(&repo, show()).await, "Ada Lovelace <ada@lovelace.org> [not invited]");
        assert_eq!(
            ok(&repo, email(2, "Ada", "Lovelace", None)).await,
            "'Ada Lovelace' has no e-mail address any more."
        );
        assert_eq!(ok(&repo, show()).await, "Ada Lovelace");

        let message = err(&repo, email(2, "Ada", "Lovelace", Some("not an address"))).await;
        assert!(message.contains("Invalid e-mail address"), "{message}");
        let message = err(&repo, email(2, "Bob", "Ray", Some("bob@example.org"))).await;
        assert!(message.contains("not on the list"), "{message}");
        assert!(
            err(&repo, email(1, "Ada", "Lovelace", None))
                .await
                .contains("no name list")
        );
    }

    fn copy(from_survey_id: u64, survey_id: u64) -> Commands {
        names(NameAction::Copy {
            from_survey_id,
            survey_id,
        })
    }

    #[tokio::test]
    async fn a_name_list_is_copied_to_another_survey() {
        let repo = MemoryRepo::with_surveys([samples::STARSHIP_JSON, samples::COURSE_JSON, samples::PERSONAL_JSON]);
        let with_email = NameAction::Allow {
            survey_id: 2,
            first_name: "Ada".into(),
            last_name: "Lovelace".into(),
            email: Some("ada@example.org".into()),
        };
        ok(&repo, names(with_email)).await;
        ok(&repo, allow(2, "Bob", "Ray")).await;
        ok(&repo, allow(6, "bob", "RAY")).await;
        let invited = time::OffsetDateTime::now_utc();
        repo.mark_invited(2, "Ada", "Lovelace", invited).await.unwrap();
        let bobs_phrase = pass_phrase_of(&repo, "RAY").await;

        let report = ok(&repo, copy(2, 6)).await;
        assert!(
            report.starts_with("1 name(s) copied from survey 2 to survey 6, 1 already on it.\nAda Lovelace <ada@example.org> [not invited]: "),
            "{report}"
        );
        let listed = repo.allowed_users(6).await.unwrap();
        let labels: Vec<_> = listed.iter().map(ListedName::full_name).collect();
        assert_eq!(labels, ["Ada Lovelace", "bob RAY"]);
        // The name already there is untouched; the new one has its own pass phrase, and no invitation.
        assert_eq!(pass_phrase_of(&repo, "RAY").await, bobs_phrase);
        assert_eq!(listed[0].invited_at, None);
        assert_ne!(
            listed[0].pass_phrase,
            repo.allowed_users(2).await.unwrap()[0].pass_phrase
        );

        // Again: nothing new.
        assert_eq!(
            ok(&repo, copy(2, 6)).await,
            "0 name(s) copied from survey 2 to survey 6, 2 already on it."
        );
    }

    #[tokio::test]
    async fn a_name_list_is_only_copied_between_different_surveys_with_one() {
        let repo = MemoryRepo::with_surveys([samples::STARSHIP_JSON, samples::COURSE_JSON, samples::PERSONAL_JSON]);
        assert!(err(&repo, copy(2, 2)).await.contains("onto itself"));
        assert!(err(&repo, copy(1, 2)).await.contains("survey 1 has no name list"));
        assert!(err(&repo, copy(2, 1)).await.contains("survey 1 has no name list"));
        assert!(err(&repo, copy(2, 9)).await.contains("Unknown survey"));
        assert!(
            err(&repo, copy(2, 6))
                .await
                .contains("Nobody is on the list of survey 2")
        );
    }

    fn invite(survey_id: u64, name: Option<(&str, &str)>) -> Commands {
        let (first_name, last_name) = name.map(|(first, last)| (first.into(), last.into())).unzip();
        names(NameAction::Invite {
            survey_id,
            first_name,
            last_name,
        })
    }

    /// Survey 6 (personal pass phrases) with Ada and Bob (e-mail addresses)
    /// and Cy (none) on its list.
    async fn personal_with_names() -> MemoryRepo {
        let repo = MemoryRepo::with_surveys([samples::PERSONAL_JSON]);
        for (first, last, email) in [
            ("Ada", "Lovelace", Some("ada@example.org")),
            ("Bob", "Ray", Some("bob@example.org")),
            ("Cy", "Young", None),
        ] {
            let allow = NameAction::Allow {
                survey_id: 6,
                first_name: first.into(),
                last_name: last.into(),
                email: email.map(Into::into),
            };
            ok(&repo, names(allow)).await;
        }
        repo
    }

    async fn pass_phrase_of(repo: &MemoryRepo, last_name: &str) -> String {
        let names = repo.allowed_users(6).await.unwrap();
        let listed = names.into_iter().find(|listed| listed.last_name == last_name).unwrap();
        listed.pass_phrase.unwrap()
    }

    #[tokio::test]
    async fn invitations_go_to_listed_names_with_an_address_once() {
        let repo = personal_with_names().await;
        let outbox = Outbox::default();
        let show = || names(NameAction::Show { survey_id: 6 });
        let shown = ok(&repo, show()).await;
        assert!(
            shown.contains("Ada Lovelace <ada@example.org> [not invited]: "),
            "{shown}"
        );

        let report = run(&repo, &outbox, invite(6, None)).await.unwrap();
        assert_eq!(
            report,
            "Invitation sent to Ada Lovelace <ada@example.org>.\nInvitation sent to Bob Ray <bob@example.org>."
        );
        let sent = outbox.sent();
        assert_eq!(sent.len(), 2);
        let ada = &sent[0];
        assert_eq!(
            (ada.to_name.as_str(), ada.to.as_str(), ada.subject.as_str()),
            ("Ada Lovelace", "ada@example.org", "Invitation: Team day")
        );
        let pass_phrase = pass_phrase_of(&repo, "Lovelace").await;
        for line in [
            "Hello Ada,\n",
            "\"Team day\"",
            "Open https://kr8ium.com/survey/ and enter:",
            "    First name:  Ada\n",
            "    Last name:   Lovelace\n",
            &format!("    Pass phrase: {pass_phrase}\n"),
            "yours alone",
        ] {
            assert!(ada.body.contains(line), "{line:?} in {}", ada.body);
        }
        assert!(
            sent[1].body.contains(&pass_phrase_of(&repo, "Ray").await),
            "{}",
            sent[1].body
        );

        let shown = ok(&repo, show()).await;
        assert!(shown.contains("Ada Lovelace <ada@example.org> [invited 20"), "{shown}");
        assert!(shown.contains(" UTC]: "), "{shown}");
        assert!(shown.contains("Cy Young: "), "{shown}");

        // Nobody is left: no second invitation.
        let report = run(&repo, &outbox, invite(6, None)).await.unwrap();
        assert!(
            report.starts_with("Nobody on the list of survey 6 is waiting"),
            "{report}"
        );
        assert_eq!(outbox.sent().len(), 2);
    }

    #[tokio::test]
    async fn the_time_of_an_invitation_is_shown_to_the_minute() {
        let repo = personal_with_names().await;
        // 2026-03-04 05:06:07 UTC
        let at = time::OffsetDateTime::from_unix_timestamp(1_772_600_767).unwrap();
        repo.mark_invited(6, "Ada", "Lovelace", at).await.unwrap();
        let shown = ok(&repo, names(NameAction::Show { survey_id: 6 })).await;
        assert!(shown.contains("[invited 2026-03-04 05:06 UTC]"), "{shown}");
    }

    #[tokio::test]
    async fn one_name_is_invited_again_on_request() {
        let repo = personal_with_names().await;
        let outbox = Outbox::default();
        ok(&repo, invite(6, None)).await;

        let report = run(&repo, &outbox, invite(6, Some(("ada", "LOVELACE")))).await.unwrap();
        assert_eq!(report, "Invitation sent to Ada Lovelace <ada@example.org>.");
        assert_eq!(outbox.sent().len(), 1);

        let message = err(&repo, invite(6, Some(("Cy", "Young")))).await;
        assert!(message.starts_with("'Cy Young' has no e-mail address"), "{message}");
        let message = err(&repo, invite(6, Some(("Dee", "Dee")))).await;
        assert_eq!(message, "'Dee Dee' is not on the list of survey 6");
    }

    #[tokio::test]
    async fn a_failed_invitation_is_reported_and_tried_again_next_time() {
        let repo = personal_with_names().await;
        let outbox = Outbox {
            refuse: Some("ada@example.org"),
            ..Outbox::default()
        };
        let report = run(&repo, &outbox, invite(6, None)).await.unwrap_err();
        assert_eq!(
            report,
            "Could not invite Ada Lovelace <ada@example.org>: refused\nInvitation sent to Bob Ray <bob@example.org>."
        );
        let outbox = Outbox::default();
        run(&repo, &outbox, invite(6, None)).await.unwrap();
        assert_eq!(outbox.sent()[0].to, "ada@example.org");
        assert_eq!(outbox.sent().len(), 1);
    }

    #[tokio::test]
    async fn a_survey_without_personal_pass_phrases_invites_with_its_own() {
        let repo = repo();
        let ada = NameAction::Allow {
            survey_id: 2,
            first_name: "Ada".into(),
            last_name: "Lovelace".into(),
            email: Some("ada@example.org".into()),
        };
        ok(&repo, names(ada)).await;
        let message = err(&repo, invite(2, None)).await;
        assert!(
            message.starts_with("survey 2 has no pass phrase to invite with"),
            "{message}"
        );

        repo.set_pass_phrase(2, "rust rocks").await.unwrap();
        let outbox = Outbox::default();
        run(&repo, &outbox, invite(2, None)).await.unwrap();
        let body = &outbox.sent()[0].body;
        assert!(body.contains("    Pass phrase: rust rocks\n"), "{body}");
        assert!(!body.contains("yours alone"), "{body}");
        assert!(err(&repo, invite(1, None)).await.contains("no name list"));
    }

    fn disallow(survey_id: u64, first_name: &str, last_name: &str) -> Commands {
        names(NameAction::Disallow {
            survey_id,
            first_name: first_name.into(),
            last_name: last_name.into(),
        })
    }

    #[tokio::test]
    async fn names_are_put_on_and_taken_off_the_list_of_a_name_list_survey() {
        let repo = repo();
        let show = || names(NameAction::Show { survey_id: 2 });
        assert_eq!(ok(&repo, show()).await, "Nobody is on the list of survey 2.");

        assert_eq!(
            ok(&repo, allow(2, "Ada", "Lovelace")).await,
            "'Ada Lovelace' may answer survey 2."
        );
        // Surrounding spaces are not part of a name, and doing it twice is no problem.
        ok(&repo, allow(2, " Bob ", "Ray ")).await;
        ok(&repo, allow(2, "Bob", "Ray")).await;
        assert_eq!(ok(&repo, show()).await, "Ada Lovelace\nBob Ray");

        assert_eq!(
            ok(&repo, disallow(2, "Ada", "Lovelace")).await,
            "'Ada Lovelace' may no longer answer survey 2."
        );
        assert_eq!(ok(&repo, show()).await, "Bob Ray");
    }

    #[tokio::test]
    async fn a_survey_with_personal_pass_phrases_gives_every_listed_name_its_own() {
        let repo = MemoryRepo::with_surveys([samples::PERSONAL_JSON]);
        let message = ok(&repo, allow(6, "Ada", "Lovelace")).await;
        let (allowed, pass_phrase) = message.split_once(" Their personal pass phrase: ").unwrap();
        assert_eq!(allowed, "'Ada Lovelace' may answer survey 6.");
        assert_eq!(pass_phrase.len(), "abcd-efgh-jkmn".len());

        // Listing the name again keeps the pass phrase.
        assert_eq!(ok(&repo, allow(6, "Ada", "Lovelace")).await, message);
        let show = names(NameAction::Show { survey_id: 6 });
        assert_eq!(ok(&repo, show).await, format!("Ada Lovelace: {pass_phrase}"));
        // It needs no shared pass phrase to be open.
        assert!(!ok(&repo, survey_action(SurveyAction::List)).await.contains(CLOSED));
    }

    #[tokio::test]
    async fn the_list_lets_a_name_answer_the_survey() {
        let repo = repo();
        repo.set_pass_phrase(2, "rust rocks").await.unwrap();
        let survey = samples::course();
        let submission = prono_api::Submission::new("Ada Lovelace", &survey, &samples::course_answers())
            .with_pass_phrase("rust rocks");
        assert!(prono::submit(&repo, 2, "dev-1", &submission).await.is_err());

        ok(&repo, allow(2, "Ada", "Lovelace")).await;
        prono::submit(&repo, 2, "dev-1", &submission).await.unwrap();
    }

    #[tokio::test]
    async fn a_name_list_needs_a_survey_that_has_one_and_a_proper_name() {
        let repo = repo();
        // Survey 1 does not check a name list, so a list would silently do nothing.
        for command in [
            allow(1, "Ada", "Lovelace"),
            disallow(1, "Ada", "Lovelace"),
            names(NameAction::Show { survey_id: 1 }),
        ] {
            let message = err(&repo, command).await;
            assert!(message.contains("survey 1 has no name list"), "{message}");
        }
        assert!(err(&repo, allow(9, "Ada", "Lovelace")).await.contains("Unknown survey"));

        for (first, last) in [("Ada", " "), ("", "Lovelace")] {
            let message = err(&repo, allow(2, first, last)).await;
            assert!(message.contains("name"), "{message}");
        }
        assert_eq!(repo.allowed_users(2).await.unwrap().len(), 0);
    }

    #[tokio::test]
    async fn scores_need_a_scored_survey_and_answers() {
        let quiz = r#"{"survey_id": 3, "title": "Quiz", "description": "A quiz",
            "questions": [{"question": "Q?", "answer_type": "text", "correct_answer": "a"}]}"#;
        let repo = MemoryRepo::with_surveys([samples::STARSHIP_JSON, quiz]);
        repo.set_pass_phrase(3, "open sesame").await.unwrap();
        let scores = |survey_id| survey_action(SurveyAction::Scores { survey_id });

        assert!(err(&repo, scores(1)).await.contains("no scores"));
        assert!(err(&repo, scores(9)).await.contains("Unknown survey"));
        assert_eq!(ok(&repo, scores(3)).await, "Nobody answered survey 3 yet.");

        let survey = prono::survey(&repo, 3).await.unwrap();
        let submission = prono_api::Submission::new("Ann Lee", &survey, &[prono_api::Answer::Text("A".into())])
            .with_pass_phrase("open sesame");
        prono::submit(&repo, 3, "dev-1", &submission).await.unwrap();
        assert_eq!(ok(&repo, scores(3)).await, "Ann Lee: 1");
    }

    /// `name`'s answers to the course survey: the given ones to the first two (poll)
    /// questions, the sample ones to the rest.
    async fn answered_course(repo: &MemoryRepo, name: &str, device: &str, answers_to_first_two: [&str; 2]) {
        repo.set_pass_phrase(2, "rust rocks").await.unwrap();
        let (first, last) = name.split_once(' ').unwrap();
        prono::allow_user(repo, 2, first, last).await.unwrap();
        let survey = prono::survey(repo, 2).await.unwrap();
        let mut answers = samples::course_answers();
        for (slot, answer) in answers.iter_mut().zip(answers_to_first_two) {
            *slot = Answer::Poll(answer.into());
        }
        let submission = prono_api::Submission::new(name, &survey, &answers).with_pass_phrase("rust rocks");
        prono::submit(repo, 2, device, &submission).await.unwrap();
    }

    fn answers_of(survey_id: u64, user: Option<&str>) -> Commands {
        survey_action(SurveyAction::Answers {
            survey_id,
            user: user.map(Into::into),
        })
    }

    #[tokio::test]
    async fn answers_of_all_participants_are_a_table() {
        let repo = repo();
        assert_eq!(ok(&repo, answers_of(2, None)).await, "Nobody answered survey 2 yet.");

        answered_course(&repo, "Bob Ray", "dev-2", ["C++", "I can't make it 😪"]).await;
        answered_course(&repo, "Ann Lee", "dev-1", ["C", "Of course!"]).await;
        let expected = [
            "Q1: What is your background",
            "Q2: I come to the course!",
            "Q3: Do you have any diatery requirements or allergies?",
            "Q4: Other requests or questions?",
            "",
            "Participant | Q1  | Q2                | Q3 | Q4",
            "------------+-----+-------------------+----+-----------",
            "Ann Lee     | C   | Of course!        | no | No remarks",
            "Bob Ray     | C++ | I can't make it 😪 | no | No remarks",
        ];
        assert_eq!(ok(&repo, answers_of(2, None)).await, expected.join("\n"));
    }

    fn clear_answers(survey_id: u64, name: &str) -> Commands {
        survey_action(SurveyAction::ClearAnswers {
            survey_id,
            name: name.into(),
        })
    }

    #[tokio::test]
    async fn clearing_the_answers_of_a_participant_lets_them_fill_the_survey_in_again() {
        let repo = repo();
        answered_course(&repo, "Ann Lee", "dev-1", ["C", "Of course!"]).await;
        answered_course(&repo, "Bob Ray", "dev-2", ["C++", "Of course!"]).await;

        let message = ok(&repo, clear_answers(2, " ann lee ")).await;
        assert_eq!(
            message,
            "Deleted the 4 answers of 'ann lee' to survey 2: they can fill it in again."
        );
        assert_eq!(admin_participants(&repo).await, ["Bob Ray"]);
        // Still on their device, and answering again works.
        assert_eq!(repo.device_of("Ann Lee").await.unwrap().as_deref(), Some("dev-1"));
        answered_course(&repo, "Ann Lee", "dev-1", ["C", "Of course!"]).await;
        assert_eq!(admin_participants(&repo).await, ["Ann Lee", "Bob Ray"]);
    }

    async fn admin_participants(repo: &MemoryRepo) -> Vec<String> {
        participants(repo, 2).await.unwrap()
    }

    #[tokio::test]
    async fn clearing_the_answers_of_somebody_who_did_not_answer_is_an_error() {
        let repo = repo();
        answered_course(&repo, "Ann Lee", "dev-1", ["C", "Of course!"]).await;
        assert_eq!(
            err(&repo, clear_answers(2, "Bob Ray")).await,
            "'Bob Ray' did not answer survey 2"
        );
        assert_eq!(err(&repo, clear_answers(9, "Ann Lee")).await, "Unknown survey 9");
        assert!(err(&repo, clear_answers(2, " ")).await.contains("first and last name"));
        assert_eq!(admin_participants(&repo).await, ["Ann Lee"]);
    }

    #[tokio::test]
    async fn a_missing_answer_is_a_dash_and_a_line_break_a_space() {
        let quiz = r#"{"survey_id": 3, "title": "Quiz", "description": "A quiz",
            "questions": [{"question": "A?", "answer_type": "text"}, {"question": "B?", "answer_type": "text"}]}"#;
        let repo = MemoryRepo::with_surveys([quiz]);
        let survey = prono::survey(&repo, 3).await.unwrap();
        let (a, b) = (survey.questions[0].id, survey.questions[1].id);
        repo.save_answers("ann", "dev-1", &[(a, Answer::Text("one\ntwo".into()))])
            .await
            .unwrap();
        repo.save_answers("bob", "dev-2", &[(b, Answer::Text("three".into()))])
            .await
            .unwrap();

        let expected = [
            "Q1: A?",
            "Q2: B?",
            "",
            "Participant | Q1      | Q2",
            "------------+---------+------",
            "ann         | one two | -",
            "bob         | -       | three",
        ];
        assert_eq!(ok(&repo, answers_of(3, None)).await, expected.join("\n"));
        assert_eq!(ok(&repo, answers_of(3, Some("bob"))).await, "A?: -\nB?: three");
    }

    #[tokio::test]
    async fn the_answers_of_one_participant_are_listed_by_question() {
        let repo = repo();
        answered_course(&repo, "Ann Lee", "dev-1", ["C", "Of course!"]).await;
        answered_course(&repo, "Bob Ray", "dev-2", ["C++", "Of course!"]).await;

        let expected = "What is your background: C\nI come to the course!: Of course!\nDo you have any diatery requirements or allergies?: no\nOther requests or questions?: No remarks";
        assert_eq!(ok(&repo, answers_of(2, Some("Ann Lee"))).await, expected);
        // Names match the way they do when answering: ignoring case and surrounding spaces.
        assert_eq!(ok(&repo, answers_of(2, Some(" ann lee "))).await, expected);

        assert_eq!(
            err(&repo, answers_of(2, Some("Cy Young"))).await,
            "'Cy Young' did not answer survey 2"
        );
        assert!(err(&repo, answers_of(9, None)).await.contains("Unknown survey 9"));
    }

    #[tokio::test]
    async fn users_are_shown_and_deleted() {
        let repo = repo();
        let show = || Commands::Users {
            action: UserAction::Show,
        };
        assert_eq!(ok(&repo, show()).await, "No users found.");

        repo.save_answers("alice", "dev-1", &[]).await.unwrap();
        repo.save_answers("bob", "dev-2", &[]).await.unwrap();
        assert_eq!(ok(&repo, show()).await, "alice\nbob");

        let delete = Commands::Users {
            action: UserAction::Delete { name: "alice".into() },
        };
        assert_eq!(ok(&repo, delete).await, "User 'alice' deleted.");
        assert_eq!(ok(&repo, show()).await, "bob");
    }

    #[tokio::test]
    async fn a_device_is_reset_for_a_known_user_only() {
        let repo = repo();
        repo.save_answers("Alice Adams", "dev-1", &[]).await.unwrap();
        let reset = |name: &str| Commands::Users {
            action: UserAction::ResetDevice { name: name.into() },
        };

        assert_eq!(
            ok(&repo, reset("alice adams")).await,
            "The device of 'alice adams' is reset: the next device they submit from becomes theirs."
        );
        assert_eq!(repo.device_of("Alice Adams").await.unwrap(), None);
        assert_eq!(repo.users().await.unwrap(), ["Alice Adams"]);

        assert_eq!(err(&repo, reset("Bob Ray")).await, "Unknown user 'Bob Ray'");
    }

    #[tokio::test]
    async fn a_user_is_renamed_to_a_free_valid_name_only() {
        let repo = repo();
        repo.save_answers("Alice Adams", "dev-1", &[]).await.unwrap();
        repo.save_answers("Bob Ray", "dev-2", &[]).await.unwrap();
        let rename = |name: &str, new_name: &str| Commands::Users {
            action: UserAction::Rename {
                name: name.into(),
                new_name: new_name.into(),
            },
        };

        assert_eq!(
            ok(&repo, rename("alice adams", "Alice Baker")).await,
            "User 'alice adams' renamed to 'Alice Baker'."
        );
        assert_eq!(repo.users().await.unwrap(), ["Alice Baker", "Bob Ray"]);
        // The device stays.
        assert_eq!(repo.device_of("Alice Baker").await.unwrap().as_deref(), Some("dev-1"));

        // A user may change the case of their own name.
        ok(&repo, rename("Alice Baker", "ALICE BAKER")).await;
        assert_eq!(repo.users().await.unwrap(), ["ALICE BAKER", "Bob Ray"]);

        assert_eq!(
            err(&repo, rename("Bob Ray", "alice baker")).await,
            "'alice baker' is already taken by another user"
        );
        assert!(err(&repo, rename("Bob Ray", " ")).await.contains("name"));
        assert_eq!(
            err(&repo, rename("Cy Young", "Cy Yung")).await,
            "Unknown user 'Cy Young'"
        );
        assert_eq!(repo.users().await.unwrap(), ["ALICE BAKER", "Bob Ray"]);
    }

    #[tokio::test]
    async fn the_pass_phrase_is_set_trimmed_and_never_blank() {
        let repo = repo();
        assert_eq!(
            ok(&repo, pass_phrase(1, " open sesame ")).await,
            "Pass phrase of survey 1 set. It opens survey(s) 1."
        );
        assert_eq!(repo.pass_phrases().await.unwrap(), [(1, "open sesame".to_string())]);
        assert!(err(&repo, pass_phrase(1, "  ")).await.contains("blank"));
        assert_eq!(repo.pass_phrases().await.unwrap(), [(1, "open sesame".to_string())]);

        // Setting it again replaces it.
        ok(&repo, pass_phrase(1, "new one")).await;
        assert_eq!(repo.pass_phrases().await.unwrap(), [(1, "new one".to_string())]);
    }

    #[tokio::test]
    async fn setting_a_pass_phrase_tells_which_surveys_share_it() {
        let repo = repo();
        ok(&repo, pass_phrase(1, "open sesame")).await;
        assert_eq!(
            ok(&repo, pass_phrase(2, "open sesame")).await,
            "Pass phrase of survey 2 set. It opens survey(s) 1, 2."
        );
    }

    #[tokio::test]
    async fn only_a_survey_that_exists_gets_a_pass_phrase() {
        let repo = repo();
        assert!(err(&repo, pass_phrase(999, "x")).await.contains("Unknown survey 999"));
        assert_eq!(repo.pass_phrases().await.unwrap(), Vec::<(u64, String)>::new());
    }
}
