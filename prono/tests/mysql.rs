//! `MysqlRepo` against a real MariaDB/MySQL with `backend/install/schema.sql`
//! applied. Ignored by default; point it at a **dev** database:
//!
//! ```sh
//! PRONO_DB_HOST=127.0.0.1 PRONO_DB_PORT=13306 PRONO_DB_USER=prono-app PRONO_DB_PASS=devpass \
//!     cargo test -p prono --test mysql -- --ignored
//! ```

use prono::{DbConfig, Error, ListedName, MysqlRepo, Repo};
use prono_api::{Answer, AnswerKind, Question, UserAnswer};
use uuid::Uuid;

fn config() -> DbConfig {
    let var = |key: &str| std::env::var(key).unwrap_or_else(|_| panic!("set {key} to a dev database"));
    DbConfig {
        host: var("PRONO_DB_HOST"),
        port: var("PRONO_DB_PORT").parse().expect("a port number"),
        user: var("PRONO_DB_USER"),
        pass: var("PRONO_DB_PASS"),
    }
}

/// A fresh id per run, so runs never collide in a shared dev database.
fn unique(what: &str) -> Uuid {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    Uuid::new_v5(&Uuid::NAMESPACE_DNS, format!("{what}{nanos}").as_bytes())
}

/// A text question with a fresh id.
fn text_question(what: &str) -> Question {
    Question {
        id: unique(what),
        text: what.into(),
        kind: AnswerKind::Text,
        possible_answers: Vec::new(),
        answer_optional: false,
        multiline: false,
        other_label: None,
        correct_answer: None,
    }
}

#[tokio::test]
#[ignore = "needs a dev database, see the module docs"]
async fn answers_round_trip_by_uuid_and_duplicates_are_refused() {
    let repo = MysqlRepo::connect(&config()).await.unwrap();
    let user = format!("it-{}", unique("user"));
    let device = format!("dev-{}", unique("device"));
    let (question1, question2) = (text_question("q1"), text_question("q2"));
    let (q1, q2) = (question1.id, question2.id);
    let text = |s: &str| Answer::Text(s.into());

    repo.save_answers(&user, &device, &[(q1, text("a"))]).await.unwrap();
    assert_eq!(repo.device_of(&user).await.unwrap().as_deref(), Some(device.as_str()));
    assert_eq!(
        repo.answers(&question1).await.unwrap(),
        [UserAnswer {
            user: user.clone(),
            answer: text("a")
        }]
    );
    assert_eq!(repo.answers(&question2).await.unwrap(), Vec::<UserAnswer>::new());

    // The same question again, in a batch with a new one: all or nothing.
    let err = repo
        .save_answers(&user, &device, &[(q2, text("b")), (q1, text("c"))])
        .await
        .unwrap_err();
    assert_eq!(err, Error::AnswerExists);
    assert_eq!(repo.answers(&question2).await.unwrap(), Vec::<UserAnswer>::new());

    // Reset: no device, the answers stay, and the next device submitting is the new one.
    assert!(repo.reset_device(&user).await.unwrap());
    assert_eq!(repo.device_of(&user).await.unwrap(), None);
    assert_eq!(repo.user_of(&device).await.unwrap(), None);
    assert_eq!(repo.answers(&question1).await.unwrap().len(), 1);
    let new_device = format!("dev-{}", unique("device"));
    repo.save_answers(&user, &new_device, &[(q2, text("d"))]).await.unwrap();
    assert_eq!(
        repo.device_of(&user).await.unwrap().as_deref(),
        Some(new_device.as_str())
    );
    assert!(!repo.reset_device("it-nobody-has-this-name").await.unwrap());

    // Renamed: the device and the answers follow the new name.
    let renamed = format!("{user}-renamed");
    assert!(repo.rename_user(&user, &renamed).await.unwrap());
    assert!(!repo.rename_user(&user, "it-nobody-has-this-name").await.unwrap());
    assert_eq!(
        repo.device_of(&renamed).await.unwrap().as_deref(),
        Some(new_device.as_str())
    );
    assert_eq!(repo.answers(&question1).await.unwrap()[0].user, renamed);
    let user = renamed;

    repo.delete_user(&user).await.unwrap();
    assert_eq!(repo.answers(&question1).await.unwrap(), Vec::<UserAnswer>::new());
}

#[tokio::test]
#[ignore = "needs a dev database, see the module docs"]
async fn name_lists_are_stored_and_matched_by_full_name() {
    let repo = MysqlRepo::connect(&config()).await.unwrap();
    // A survey id no real survey uses, so runs never touch real lists.
    let survey_id = u64::MAX - 2;

    repo.allow_user(survey_id, "Ada", "Lovelace", "pass-one").await.unwrap();
    // No error, no duplicate, and the name keeps its pass phrase.
    repo.allow_user(survey_id, "Ada", "Lovelace", "pass-two").await.unwrap();
    let ada = ListedName {
        first_name: "Ada".into(),
        last_name: "Lovelace".into(),
        pass_phrase: Some("pass-one".into()),
        email: None,
        invited_at: None,
    };
    assert_eq!(repo.allowed_users(survey_id).await.unwrap(), std::slice::from_ref(&ada));

    assert!(
        repo.set_email(survey_id, "ada", "LOVELACE", Some("ada@example.org"))
            .await
            .unwrap()
    );
    assert!(
        repo.set_email(survey_id, "Ada", "Lovelace", Some("ada@example.org"))
            .await
            .unwrap(),
        "unchanged"
    );
    let with_email = ListedName {
        email: Some("ada@example.org".into()),
        ..ada.clone()
    };
    assert_eq!(
        repo.allowed_users(survey_id).await.unwrap(),
        std::slice::from_ref(&with_email)
    );

    // Stored in whole seconds, as UTC.
    let at = time::OffsetDateTime::from_unix_timestamp(1_796_000_000).unwrap();
    repo.mark_invited(survey_id, "ADA", "lovelace", at).await.unwrap();
    let invited = ListedName {
        invited_at: Some(at),
        ..with_email
    };
    assert_eq!(repo.allowed_users(survey_id).await.unwrap(), [invited]);

    assert!(repo.set_email(survey_id, "Ada", "Lovelace", None).await.unwrap());
    assert_eq!(repo.allowed_users(survey_id).await.unwrap()[0].email, None);
    assert!(
        !repo
            .set_email(survey_id, "Ada", "Byron", Some("x@example.org"))
            .await
            .unwrap()
    );
    assert!(
        repo.listed_by_pass_phrase("PASS-ONE")
            .await
            .unwrap()
            .contains(&survey_id)
    );
    assert!(
        !repo
            .listed_by_pass_phrase("pass-two")
            .await
            .unwrap()
            .contains(&survey_id)
    );
    assert_eq!(repo.listed_surveys("Ada Lovelace").await.unwrap(), [survey_id]);
    assert_eq!(repo.listed_surveys("ada lovelace").await.unwrap(), [survey_id]);
    assert_eq!(repo.listed_surveys("Ada Byron").await.unwrap(), Vec::<u64>::new());

    repo.disallow_user(survey_id, "Ada", "Lovelace").await.unwrap();
    assert_eq!(repo.allowed_users(survey_id).await.unwrap(), Vec::<ListedName>::new());
}

#[tokio::test]
#[ignore = "needs a dev database, see the module docs"]
async fn pass_phrases_are_stored_and_replaced_by_survey() {
    let repo = MysqlRepo::connect(&config()).await.unwrap();
    // A survey id no real survey uses, so runs never touch real pass phrases.
    let survey_id = u64::MAX - 1;
    let phrase_of = async |repo: &MysqlRepo| {
        let all = repo.pass_phrases().await.unwrap();
        all.into_iter()
            .find(|(id, _)| *id == survey_id)
            .map(|(_, phrase)| phrase)
    };

    assert_eq!(phrase_of(&repo).await, None);
    repo.set_pass_phrase(survey_id, "one").await.unwrap();
    repo.set_pass_phrase(survey_id, "two").await.unwrap();
    assert_eq!(phrase_of(&repo).await.as_deref(), Some("two"));
}

#[tokio::test]
#[ignore = "needs a dev database, see the module docs"]
async fn survey_definitions_are_stored_and_replaced_by_id() {
    let repo = MysqlRepo::connect(&config()).await.unwrap();
    // A survey id no real survey uses, so runs never touch real surveys.
    let survey_id = u64::MAX - 2;

    repo.save_survey_definition(survey_id, "first").await.unwrap();
    repo.save_survey_definition(survey_id, "second").await.unwrap();
    assert_eq!(
        repo.survey_definition(survey_id).await.unwrap().as_deref(),
        Some("second")
    );
    assert!(repo.survey_definitions().await.unwrap().contains(&"second".to_string()));
    assert_eq!(repo.survey_definition(survey_id - 1).await.unwrap(), None);
}

#[tokio::test]
#[ignore = "needs a dev database, see the module docs"]
async fn answers_to_some_questions_are_deleted_and_can_be_given_again() {
    let repo = MysqlRepo::connect(&config()).await.unwrap();
    let user = format!("it-{}", unique("user"));
    let other = format!("it-{}", unique("other"));
    let (question1, question2) = (text_question("q1"), text_question("q2"));
    let (q1, q2) = (question1.id, question2.id);
    let text = |s: &str| Answer::Text(s.into());
    repo.save_answers(&user, "dev-clear-1", &[(q1, text("a")), (q2, text("b"))])
        .await
        .unwrap();
    repo.save_answers(&other, "dev-clear-2", &[(q1, text("c"))])
        .await
        .unwrap();

    assert_eq!(repo.delete_answers(&user.to_uppercase(), &[q1]).await.unwrap(), 1);
    assert_eq!(repo.delete_answers(&user, &[q1]).await.unwrap(), 0);
    let users = |answers: Vec<UserAnswer>| answers.into_iter().map(|a| a.user).collect::<Vec<_>>();
    assert_eq!(
        users(repo.answers(&question1).await.unwrap()),
        std::slice::from_ref(&other)
    );
    assert_eq!(
        users(repo.answers(&question2).await.unwrap()),
        std::slice::from_ref(&user)
    );
    // They keep their device, and can answer the question again.
    assert_eq!(repo.device_of(&user).await.unwrap().as_deref(), Some("dev-clear-1"));
    repo.save_answers(&user, "dev-clear-1", &[(q1, text("again"))])
        .await
        .unwrap();

    repo.delete_user(&user).await.unwrap();
    repo.delete_user(&other).await.unwrap();
}
