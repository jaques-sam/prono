use actix_web::http::{StatusCode, header};
use actix_web::{HttpRequest, HttpResponse, ResponseError, get, post, web};
use log::{error, warn};
use prono::{Error, Repo};
use prono_api::{API_KEY, DEVICE_ID_HEADER, Entry, Submission};

/// Registers the REST endpoints; their paths are [`prono_api::answers_path`],
/// [`prono_api::surveys_path`], [`prono_api::entry_path`],
/// [`prono_api::own_answers_path`], [`prono_api::correct_answers_path`],
/// [`prono_api::scores_path`], [`prono_api::own_scores_path`] and
/// [`prono_api::user_path`].
pub fn routes(config: &mut web::ServiceConfig) {
    // A body or path that does not parse is a rejected request like any other: logged, and answered like one.
    let json = web::JsonConfig::default().error_handler(|err, _| ApiError::Malformed(err.to_string()).into());
    let path = web::PathConfig::default().error_handler(|err, _| ApiError::Malformed(err.to_string()).into());
    config
        .app_data(json)
        .app_data(path)
        .service(submit_answers)
        .service(open_surveys)
        .service(enter_survey)
        .service(get_own_answers)
        .service(get_correct_answers)
        .service(get_answers)
        .service(get_scores)
        .service(get_own_scores)
        .service(get_user);
}

#[post("/api/surveys/{survey_id}/answers")]
async fn submit_answers(
    repo: web::Data<dyn Repo>,
    survey_id: web::Path<u64>,
    submission: web::Json<Submission>,
    req: HttpRequest,
) -> Result<HttpResponse, ApiError> {
    let device_id = authorized_device(&req)?;
    prono::submit(repo.get_ref(), *survey_id, device_id, &submission).await?;
    Ok(HttpResponse::Ok().finish())
}

/// The surveys a pass phrase opens, as a JSON list of [`prono_api::Survey`]s:
/// `200`, or `403` when it opens none. Same API key and device id as a
/// submission.
#[post("/api/surveys")]
async fn open_surveys(
    repo: web::Data<dyn Repo>,
    pass_phrase: web::Json<Option<String>>,
    req: HttpRequest,
) -> Result<HttpResponse, ApiError> {
    authorized_device(&req)?;
    let surveys = prono::open_surveys(repo.get_ref(), pass_phrase.as_deref()).await?;
    Ok(HttpResponse::Ok().json(surveys))
}

/// Whether a participant may enter a survey: `200`, or `403` when the pass
/// phrase is wrong or the name is not on the survey's name list. Same API key
/// and device id as a submission.
#[post("/api/surveys/{survey_id}/entry")]
async fn enter_survey(
    repo: web::Data<dyn Repo>,
    survey_id: web::Path<u64>,
    entry: web::Json<Entry>,
    req: HttpRequest,
) -> Result<HttpResponse, ApiError> {
    let device_id = authorized_device(&req)?;
    prono::enter(repo.get_ref(), *survey_id, device_id, &entry).await?;
    Ok(HttpResponse::Ok().finish())
}

/// The participant's own [`prono_api::Results`] of a survey, from whatever
/// device: their name and the survey's pass phrase identify them. Same API key
/// and device id as a submission.
#[post("/api/surveys/{survey_id}/own-answers")]
async fn get_own_answers(
    repo: web::Data<dyn Repo>,
    survey_id: web::Path<u64>,
    entry: web::Json<Entry>,
    req: HttpRequest,
) -> Result<HttpResponse, ApiError> {
    authorized_device(&req)?;
    let results = prono::own_results(repo.get_ref(), *survey_id, &entry).await?;
    Ok(HttpResponse::Ok().json(results))
}

/// The [`prono_api::CorrectAnswers`] of a scored survey, once the participant
/// answered it: their name and the survey's pass phrase identify them. Same API
/// key and device id as a submission.
#[post("/api/surveys/{survey_id}/correct-answers")]
async fn get_correct_answers(
    repo: web::Data<dyn Repo>,
    survey_id: web::Path<u64>,
    entry: web::Json<Entry>,
    req: HttpRequest,
) -> Result<HttpResponse, ApiError> {
    authorized_device(&req)?;
    let correct = prono::correct_answers(repo.get_ref(), *survey_id, &entry).await?;
    Ok(HttpResponse::Ok().json(correct))
}

/// The [`prono_api::Results`] of a survey: everybody's answers, or only the
/// caller's own when the survey has `private_results`. The caller is
/// recognised by the API key and device id of a submission; without them a
/// private survey shows no answers at all.
#[get("/api/surveys/{survey_id}/answers")]
async fn get_answers(
    repo: web::Data<dyn Repo>,
    survey_id: web::Path<u64>,
    req: HttpRequest,
) -> Result<HttpResponse, ApiError> {
    let device_id = authorized_device(&req).ok();
    let results = prono::visible_results(repo.get_ref(), *survey_id, device_id).await?;
    Ok(HttpResponse::Ok().json(results))
}

/// The scores of a scored survey, best first, as a JSON list of
/// [`prono_api::Score`]s: everybody's, or only the caller's own when the survey
/// has `private_results`. The caller is recognised like for [`get_answers`].
#[get("/api/surveys/{survey_id}/scores")]
async fn get_scores(
    repo: web::Data<dyn Repo>,
    survey_id: web::Path<u64>,
    req: HttpRequest,
) -> Result<HttpResponse, ApiError> {
    let device_id = authorized_device(&req).ok();
    let scores = prono::visible_scores(repo.get_ref(), *survey_id, device_id).await?;
    Ok(HttpResponse::Ok().json(scores))
}

/// The participant's own [`prono_api::Score`] in a scored survey, as a JSON
/// list, from whatever device: their name and the survey's pass phrase identify
/// them. Same API key and device id as a submission.
#[post("/api/surveys/{survey_id}/own-scores")]
async fn get_own_scores(
    repo: web::Data<dyn Repo>,
    survey_id: web::Path<u64>,
    entry: web::Json<Entry>,
    req: HttpRequest,
) -> Result<HttpResponse, ApiError> {
    authorized_device(&req)?;
    let scores = prono::own_scores(repo.get_ref(), *survey_id, &entry).await?;
    Ok(HttpResponse::Ok().json(scores))
}

/// What the app may know about the user `name`: whether they filled in a
/// survey from another device than the caller's, as a JSON `bool`, and nothing
/// more. Same API key and device id as a submission.
#[get("/api/users/{name}")]
async fn get_user(
    repo: web::Data<dyn Repo>,
    name: web::Path<String>,
    req: HttpRequest,
) -> Result<HttpResponse, ApiError> {
    let device_id = authorized_device(&req)?;
    let elsewhere = prono::bound_elsewhere(repo.get_ref(), device_id, &name).await?;
    Ok(HttpResponse::Ok().json(elsewhere))
}

/// Checks the API key and returns the id of the calling device.
fn authorized_device(req: &HttpRequest) -> Result<&str, ApiError> {
    if header_value(req, header::AUTHORIZATION.as_str()).and_then(|v| v.strip_prefix("Bearer ")) != Some(API_KEY) {
        return Err(ApiError::Unauthorized);
    }
    header_value(req, DEVICE_ID_HEADER).ok_or(ApiError::MissingDeviceId)
}

fn header_value<'a>(req: &'a HttpRequest, name: &str) -> Option<&'a str> {
    req.headers().get(name).and_then(|v| v.to_str().ok())
}

/// A failed request. The response body is a JSON string the app shows to the
/// participant.
#[derive(Debug, thiserror::Error)]
enum ApiError {
    #[error("Invalid or missing API key")]
    Unauthorized,
    #[error("Missing {DEVICE_ID_HEADER} header")]
    MissingDeviceId,
    #[error("Malformed request: {0}")]
    Malformed(String),
    #[error(transparent)]
    Prono(#[from] Error),
}

impl ResponseError for ApiError {
    fn status_code(&self) -> StatusCode {
        match self {
            ApiError::Unauthorized => StatusCode::UNAUTHORIZED,
            ApiError::MissingDeviceId | ApiError::Malformed(_) => StatusCode::BAD_REQUEST,
            ApiError::Prono(err) => match err {
                Error::Invalid(_) | Error::InvalidDeviceId | Error::InvalidSurvey(_) | Error::InvalidEmail(_) => {
                    StatusCode::BAD_REQUEST
                }
                Error::DeviceMismatch | Error::DeviceInUse | Error::NotListed | Error::WrongPassPhrase => {
                    StatusCode::FORBIDDEN
                }
                Error::AnswerExists => StatusCode::CONFLICT,
                Error::Repository(_) => StatusCode::INTERNAL_SERVER_ERROR,
            },
        }
    }

    fn error_response(&self) -> HttpResponse {
        let status = self.status_code();
        let message = if status.is_server_error() {
            // Details stay in the log, not in front of participants.
            error!("{status}: {self}");
            "Internal server error".to_string()
        } else {
            warn!("{status}: {self}");
            self.to_string()
        };
        HttpResponse::build(status).json(message)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use actix_web::{App, test as actix_test};
    use prono::MemoryRepo;
    use prono_api::{Answer, CorrectAnswers, Results, Score, Survey, samples};

    use super::*;

    const SURVEY_ID: u64 = 1;
    const COURSE_ID: u64 = 2;
    /// The pass phrase of the Starship survey and the quiz.
    const PASS_PHRASE: &str = "open sesame";
    const COURSE_PASS_PHRASE: &str = "rust rocks";
    const QUIZ_ID: u64 = 3;
    const QUIZ: &str = r#"{
        "survey_id": 3, "title": "Quiz", "description": "A quiz",
        "questions": [{"question": "Capital of Belgium", "answer_type": "text", "correct_answer": "Brussels"}]
    }"#;
    const PRIVATE_QUIZ_ID: u64 = 4;
    const PRIVATE_QUIZ_PASS_PHRASE: &str = "for your eyes only";
    const PRIVATE_QUIZ: &str = r#"{
        "survey_id": 4, "title": "Private quiz", "description": "A quiz", "private_results": true,
        "questions": [{"question": "Seat of the EU", "answer_type": "text", "correct_answer": "Brussels"}]
    }"#;

    fn submission(user: &str) -> Submission {
        let survey = samples::starship();
        Submission::new(user, &survey, &survey.empty_answers()).with_pass_phrase(PASS_PHRASE)
    }

    fn post(survey_id: u64, device_id: Option<&str>, key: &str, body: &Submission) -> actix_test::TestRequest {
        let mut req = actix_test::TestRequest::post()
            .uri(&prono_api::answers_path(survey_id))
            .insert_header((header::AUTHORIZATION, format!("Bearer {key}")))
            .set_json(body);
        if let Some(device_id) = device_id {
            req = req.insert_header((DEVICE_ID_HEADER, device_id));
        }
        req
    }

    /// Sends each request in turn to one backend and returns the statuses
    /// and the last response body.
    async fn run(requests: Vec<actix_test::TestRequest>) -> (Vec<StatusCode>, String) {
        let repo = MemoryRepo::with_surveys([samples::STARSHIP_JSON, samples::COURSE_JSON, QUIZ, PRIVATE_QUIZ]);
        repo.set_pass_phrase(SURVEY_ID, PASS_PHRASE).await.unwrap();
        repo.set_pass_phrase(COURSE_ID, COURSE_PASS_PHRASE).await.unwrap();
        prono::allow_user(&repo, COURSE_ID, "Ada", "Lovelace").await.unwrap();
        repo.set_pass_phrase(QUIZ_ID, PASS_PHRASE).await.unwrap();
        repo.set_pass_phrase(PRIVATE_QUIZ_ID, PRIVATE_QUIZ_PASS_PHRASE)
            .await
            .unwrap();
        let repo: web::Data<dyn Repo> = web::Data::from(Arc::new(repo) as Arc<dyn Repo>);
        let app = actix_test::init_service(App::new().app_data(repo).configure(routes)).await;
        let mut statuses = Vec::new();
        let mut body = String::new();
        for req in requests {
            let resp = actix_test::call_service(&app, req.to_request()).await;
            statuses.push(resp.status());
            body = String::from_utf8(actix_test::read_body(resp).await.to_vec()).unwrap();
        }
        (statuses, body)
    }

    #[actix_web::test]
    async fn submitted_answers_are_returned() {
        let (statuses, body) = run(vec![
            post(SURVEY_ID, Some("dev-1"), API_KEY, &submission("alice")),
            actix_test::TestRequest::get().uri(&prono_api::answers_path(SURVEY_ID)),
        ])
        .await;
        assert_eq!(statuses, [StatusCode::OK, StatusCode::OK]);

        let results: Results = serde_json::from_str(&body).unwrap();
        let survey = samples::starship();
        let first = &results[&survey.questions[0].id];
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].user, "alice");
    }

    fn get_answers(survey_id: u64, device_id: Option<&str>, key: &str) -> actix_test::TestRequest {
        let mut req = actix_test::TestRequest::get()
            .uri(&prono_api::answers_path(survey_id))
            .insert_header((header::AUTHORIZATION, format!("Bearer {key}")));
        if let Some(device_id) = device_id {
            req = req.insert_header((DEVICE_ID_HEADER, device_id));
        }
        req
    }

    /// The users that answered `body`, the results of the course survey.
    fn users_in(body: &str) -> Vec<String> {
        let results: Results = serde_json::from_str(body).unwrap();
        let mut users: Vec<_> = results.into_values().flatten().map(|answer| answer.user).collect();
        users.dedup();
        users
    }

    #[actix_web::test]
    async fn a_private_survey_returns_only_the_answers_of_the_calling_device() {
        let survey = samples::course();
        let answers = samples::course_answers();
        let submit = |user: &str, device: &str| {
            let submission = Submission::new(user, &survey, &answers).with_pass_phrase(COURSE_PASS_PHRASE);
            post(COURSE_ID, Some(device), API_KEY, &submission)
        };
        let ada = || submit("Ada Lovelace", "dev-1");

        let (statuses, body) = run(vec![ada(), get_answers(COURSE_ID, Some("dev-1"), API_KEY)]).await;
        assert_eq!(statuses, [StatusCode::OK; 2]);
        assert_eq!(users_in(&body), ["Ada Lovelace"]);

        // Another device, a missing device id and a wrong key all see nothing.
        for get in [
            get_answers(COURSE_ID, Some("dev-2"), API_KEY),
            get_answers(COURSE_ID, None, API_KEY),
            get_answers(COURSE_ID, Some("dev-1"), "wrong key"),
        ] {
            let (statuses, body) = run(vec![ada(), get]).await;
            assert_eq!(statuses[1], StatusCode::OK);
            assert_eq!(users_in(&body), Vec::<String>::new());
        }
    }

    #[actix_web::test]
    async fn errors_map_to_statuses_and_messages() {
        let mut wrong_kind = submission("carol");
        wrong_kind.answers[0].1 = Answer::Text("soon".into());

        let (statuses, body) = run(vec![
            post(SURVEY_ID, Some("dev-1"), "wrong key", &submission("alice")),
            post(SURVEY_ID, None, API_KEY, &submission("alice")),
            post(999, Some("dev-1"), API_KEY, &submission("alice")),
            post(SURVEY_ID, Some("dev-1"), API_KEY, &wrong_kind),
            post(SURVEY_ID, Some("dev-1"), API_KEY, &submission("alice")),
            post(SURVEY_ID, Some("dev-2"), API_KEY, &submission("alice")),
            post(SURVEY_ID, Some("dev-1"), API_KEY, &submission("bob")),
            post(SURVEY_ID, Some("dev-1"), API_KEY, &submission("alice")),
        ])
        .await;
        assert_eq!(
            statuses,
            [
                StatusCode::UNAUTHORIZED,
                StatusCode::BAD_REQUEST,
                StatusCode::BAD_REQUEST,
                StatusCode::BAD_REQUEST,
                StatusCode::OK,
                StatusCode::FORBIDDEN,
                StatusCode::FORBIDDEN,
                StatusCode::CONFLICT,
            ]
        );
        assert_eq!(body, "\"You already answered this survey\"");
    }

    #[actix_web::test]
    async fn malformed_question_id_is_a_bad_request() {
        let body = r#"{"user":"alice","answers":[["not-a-uuid",{"Text":"x"}]]}"#;
        let req = actix_test::TestRequest::post()
            .uri(&prono_api::answers_path(SURVEY_ID))
            .insert_header((header::AUTHORIZATION, format!("Bearer {API_KEY}")))
            .insert_header((DEVICE_ID_HEADER, "dev-1"))
            .insert_header((header::CONTENT_TYPE, "application/json"))
            .set_payload(body);
        let (statuses, _) = run(vec![req]).await;
        assert_eq!(statuses, [StatusCode::BAD_REQUEST]);
    }

    fn get_user(name: &str, device_id: Option<&str>, key: &str) -> actix_test::TestRequest {
        let mut req = actix_test::TestRequest::get()
            .uri(&prono_api::user_path(name))
            .insert_header((header::AUTHORIZATION, format!("Bearer {key}")));
        if let Some(device_id) = device_id {
            req = req.insert_header((DEVICE_ID_HEADER, device_id));
        }
        req
    }

    #[actix_web::test]
    async fn user_check_reports_whether_the_name_is_bound_to_another_device() {
        let answered_from_dev_1 = || post(SURVEY_ID, Some("dev-1"), API_KEY, &submission("alice"));
        let (statuses, body) = run(vec![answered_from_dev_1(), get_user("alice", Some("dev-2"), API_KEY)]).await;
        assert_eq!(statuses, [StatusCode::OK; 2]);
        assert_eq!(body, "true");

        let (_, body) = run(vec![answered_from_dev_1(), get_user("alice", Some("dev-1"), API_KEY)]).await;
        assert_eq!(body, "false");
        let (_, body) = run(vec![get_user("alice", Some("dev-2"), API_KEY)]).await;
        assert_eq!(body, "false");
    }

    #[actix_web::test]
    async fn a_survey_needs_its_own_pass_phrase() {
        let survey = samples::course();
        let answers = samples::course_answers();
        let with = |phrase: &str| Submission::new("Ada Lovelace", &survey, &answers).with_pass_phrase(phrase);
        let (statuses, body) = run(vec![
            post(COURSE_ID, Some("dev-1"), API_KEY, &with(PASS_PHRASE)),
            post(COURSE_ID, Some("dev-1"), API_KEY, &with(COURSE_PASS_PHRASE)),
        ])
        .await;
        assert_eq!(statuses, [StatusCode::FORBIDDEN, StatusCode::OK]);
        assert_eq!(body, "");
    }

    #[actix_web::test]
    async fn a_name_list_survey_refuses_a_name_that_is_not_on_its_list() {
        let survey = samples::course();
        let submission =
            Submission::new("Bob Ray", &survey, &samples::course_answers()).with_pass_phrase(COURSE_PASS_PHRASE);
        let (statuses, body) = run(vec![post(COURSE_ID, Some("dev-1"), API_KEY, &submission)]).await;
        assert_eq!(statuses, [StatusCode::FORBIDDEN]);
        assert_eq!(body, "\"You are not on the list for this survey\"");
    }

    #[actix_web::test]
    async fn wrong_pass_phrase_is_forbidden() {
        let survey = samples::starship();
        let wrong = Submission::new("alice", &survey, &survey.empty_answers()).with_pass_phrase("nope");
        let (statuses, body) = run(vec![post(SURVEY_ID, Some("dev-1"), API_KEY, &wrong)]).await;
        assert_eq!(statuses, [StatusCode::FORBIDDEN]);
        assert_eq!(body, "\"Wrong pass phrase\"");
    }

    fn open(device_id: Option<&str>, key: &str, pass_phrase: Option<&str>) -> actix_test::TestRequest {
        let mut req = actix_test::TestRequest::post()
            .uri(prono_api::surveys_path())
            .insert_header((header::AUTHORIZATION, format!("Bearer {key}")))
            .set_json(pass_phrase);
        if let Some(device_id) = device_id {
            req = req.insert_header((DEVICE_ID_HEADER, device_id));
        }
        req
    }

    /// `POST`s the [`Entry`] of `user` to `path` from `device_id`.
    fn post_entry(path: &str, device_id: &str, user: &str, pass_phrase: Option<&str>) -> actix_test::TestRequest {
        let entry = Entry {
            user: user.into(),
            pass_phrase: pass_phrase.map(Into::into),
        };
        actix_test::TestRequest::post()
            .uri(path)
            .insert_header((header::AUTHORIZATION, format!("Bearer {API_KEY}")))
            .insert_header((DEVICE_ID_HEADER, device_id))
            .set_json(entry)
    }

    fn enter(survey_id: u64, user: &str, pass_phrase: Option<&str>) -> actix_test::TestRequest {
        post_entry(&prono_api::entry_path(survey_id), "dev-1", user, pass_phrase)
    }

    #[actix_web::test]
    async fn another_device_enters_only_to_see_the_surveys_the_name_filled_in() {
        let alice = || post(SURVEY_ID, Some("dev-1"), API_KEY, &submission("Ada Lovelace"));
        let from_dev_2 = |survey_id, pass_phrase| {
            post_entry(
                &prono_api::entry_path(survey_id),
                "dev-2",
                "Ada Lovelace",
                Some(pass_phrase),
            )
        };
        let (statuses, _) = run(vec![alice(), from_dev_2(SURVEY_ID, PASS_PHRASE)]).await;
        assert_eq!(statuses, [StatusCode::OK; 2]);

        let (statuses, body) = run(vec![alice(), from_dev_2(COURSE_ID, COURSE_PASS_PHRASE)]).await;
        assert_eq!(statuses, [StatusCode::OK, StatusCode::FORBIDDEN]);
        assert!(body.starts_with("\"For security reasons"), "{body}");
    }

    #[actix_web::test]
    async fn a_participant_gets_their_own_answers_on_any_device() {
        let survey = samples::course();
        let submission =
            Submission::new("Ada Lovelace", &survey, &samples::course_answers()).with_pass_phrase(COURSE_PASS_PHRASE);
        let ada = || post(COURSE_ID, Some("dev-1"), API_KEY, &submission);
        let own = |pass_phrase| {
            post_entry(
                &prono_api::own_answers_path(COURSE_ID),
                "dev-2",
                "ada lovelace",
                Some(pass_phrase),
            )
        };

        let (statuses, body) = run(vec![ada(), own(COURSE_PASS_PHRASE)]).await;
        assert_eq!(statuses, [StatusCode::OK; 2]);
        assert_eq!(users_in(&body), ["Ada Lovelace"]);

        let (statuses, body) = run(vec![ada(), own(PASS_PHRASE)]).await;
        assert_eq!(statuses[1], StatusCode::FORBIDDEN);
        assert_eq!(body, "\"Wrong pass phrase\"");

        let wrong_key = own(COURSE_PASS_PHRASE).insert_header((header::AUTHORIZATION, "Bearer wrong key"));
        let (statuses, _) = run(vec![ada(), wrong_key]).await;
        assert_eq!(statuses[1], StatusCode::UNAUTHORIZED);
    }

    #[actix_web::test]
    async fn only_a_listed_name_enters_a_name_list_survey() {
        let (statuses, body) = run(vec![
            enter(COURSE_ID, "Ada Lovelace", Some(COURSE_PASS_PHRASE)),
            enter(COURSE_ID, "Bob Ray", Some(COURSE_PASS_PHRASE)),
        ])
        .await;
        assert_eq!(statuses, [StatusCode::OK, StatusCode::FORBIDDEN]);
        assert_eq!(body, "\"You are not on the list for this survey\"");

        // Any name enters a survey without a name list, but not without its pass phrase.
        let (statuses, _) = run(vec![
            enter(SURVEY_ID, "Bob Ray", Some(PASS_PHRASE)),
            enter(SURVEY_ID, "Bob Ray", Some("nope")),
            enter(SURVEY_ID, "Bob Ray", None),
        ])
        .await;
        assert_eq!(statuses, [StatusCode::OK, StatusCode::FORBIDDEN, StatusCode::FORBIDDEN]);
    }

    fn opened(body: &str) -> Vec<u64> {
        let surveys: Vec<Survey> = serde_json::from_str(body).unwrap();
        surveys.iter().map(|survey| survey.id).collect()
    }

    #[actix_web::test]
    async fn a_pass_phrase_opens_the_surveys_that_have_it() {
        let (statuses, body) = run(vec![open(Some("dev-1"), API_KEY, Some(PASS_PHRASE))]).await;
        assert_eq!(statuses, [StatusCode::OK]);
        assert_eq!(opened(&body), [SURVEY_ID, QUIZ_ID]);
        let surveys: Vec<Survey> = serde_json::from_str(&body).unwrap();
        assert_eq!(surveys[0], samples::starship());

        let (_, body) = run(vec![open(Some("dev-1"), API_KEY, Some(COURSE_PASS_PHRASE))]).await;
        assert_eq!(opened(&body), [COURSE_ID]);
    }

    #[actix_web::test]
    async fn a_pass_phrase_that_opens_nothing_is_forbidden() {
        for wrong in [Some("nope"), Some(""), None] {
            let (statuses, body) = run(vec![open(Some("dev-1"), API_KEY, wrong)]).await;
            assert_eq!(statuses, [StatusCode::FORBIDDEN]);
            assert_eq!(body, "\"Wrong pass phrase\"");
        }
    }

    #[actix_web::test]
    async fn opening_surveys_needs_the_api_key_and_a_device_id() {
        let (statuses, body) = run(vec![
            open(Some("dev-1"), "wrong-key", Some(PASS_PHRASE)),
            open(None, API_KEY, Some(PASS_PHRASE)),
        ])
        .await;
        assert_eq!(statuses, [StatusCode::UNAUTHORIZED, StatusCode::BAD_REQUEST]);
        // Not even the existence of a survey is told.
        assert!(!body.contains("Starship"));
    }

    #[actix_web::test]
    async fn scores_rank_the_participants_of_a_scored_survey() {
        let quiz = Survey::from_json(QUIZ).unwrap();
        let answer = |user: &str, text: &str| {
            Submission::new(user, &quiz, &[Answer::Text(text.into())]).with_pass_phrase(PASS_PHRASE)
        };
        let (statuses, body) = run(vec![
            post(QUIZ_ID, Some("dev-1"), API_KEY, &answer("Ann", "Paris")),
            post(QUIZ_ID, Some("dev-2"), API_KEY, &answer("Bob", "Brussels")),
            actix_test::TestRequest::get().uri(&prono_api::scores_path(QUIZ_ID)),
        ])
        .await;
        assert_eq!(statuses, [StatusCode::OK; 3]);
        let scores: Vec<Score> = serde_json::from_str(&body).unwrap();
        let points = |user: &str, points| Score {
            user: user.into(),
            points,
        };
        assert_eq!(scores, [points("Bob", 1), points("Ann", 0)]);
        // The correct answers do not leave the backend, not even in the survey list.
        let (_, body) = run(vec![open(Some("dev-1"), API_KEY, Some(PASS_PHRASE))]).await;
        assert!(!body.contains("Brussels"));
        assert!(body.contains(r#""scored":true"#));
    }

    #[actix_web::test]
    async fn a_private_scored_survey_gives_each_participant_only_their_own_score() {
        let quiz = Survey::from_json(PRIVATE_QUIZ).unwrap();
        let answer = |user: &str, device, text: &str| {
            let submission =
                Submission::new(user, &quiz, &[Answer::Text(text.into())]).with_pass_phrase(PRIVATE_QUIZ_PASS_PHRASE);
            post(PRIVATE_QUIZ_ID, Some(device), API_KEY, &submission)
        };
        let scores_after = async |request: actix_test::TestRequest| {
            let (statuses, body) = run(vec![
                answer("Ann", "dev-1", "Paris"),
                answer("Bob", "dev-2", "Brussels"),
                request,
            ])
            .await;
            (statuses[2], body)
        };
        let get = || actix_test::TestRequest::get().uri(&prono_api::scores_path(PRIVATE_QUIZ_ID));
        let own = |pass_phrase| {
            post_entry(
                &prono_api::own_scores_path(PRIVATE_QUIZ_ID),
                "dev-3",
                "Bob",
                Some(pass_phrase),
            )
        };
        let only_bob = r#"[{"user":"Bob","points":1}]"#;

        let (status, body) = scores_after(get()).await;
        assert_eq!((status, body.as_str()), (StatusCode::OK, "[]"));
        let from_dev_2 = get()
            .insert_header((header::AUTHORIZATION, format!("Bearer {API_KEY}")))
            .insert_header((DEVICE_ID_HEADER, "dev-2"));
        let (status, body) = scores_after(from_dev_2).await;
        assert_eq!((status, body.as_str()), (StatusCode::OK, only_bob));

        let (status, body) = scores_after(own(PRIVATE_QUIZ_PASS_PHRASE)).await;
        assert_eq!((status, body.as_str()), (StatusCode::OK, only_bob));
        let (status, _) = scores_after(own("nope")).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let wrong_key = own(PRIVATE_QUIZ_PASS_PHRASE).insert_header((header::AUTHORIZATION, "Bearer wrong key"));
        let (status, _) = scores_after(wrong_key).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    #[actix_web::test]
    async fn the_correct_answers_go_only_to_a_participant_who_answered() {
        let quiz = Survey::from_json(QUIZ).unwrap();
        let ann = Submission::new("Ann", &quiz, &[Answer::Text("Paris".into())]).with_pass_phrase(PASS_PHRASE);
        let correct =
            |user, pass_phrase| post_entry(&prono_api::correct_answers_path(QUIZ_ID), "dev-2", user, pass_phrase);

        let (statuses, body) = run(vec![
            post(QUIZ_ID, Some("dev-1"), API_KEY, &ann),
            correct("Ann", Some(PASS_PHRASE)),
        ])
        .await;
        assert_eq!(statuses, [StatusCode::OK; 2]);
        let answers: CorrectAnswers = serde_json::from_str(&body).unwrap();
        assert_eq!(answers[&quiz.questions[0].id], Answer::Text("Brussels".into()));

        let (statuses, body) = run(vec![
            post(QUIZ_ID, Some("dev-1"), API_KEY, &ann),
            correct("Bob", Some(PASS_PHRASE)),
            correct("Ann", Some("nope")),
        ])
        .await;
        assert_eq!(
            statuses,
            [StatusCode::OK, StatusCode::BAD_REQUEST, StatusCode::FORBIDDEN]
        );
        assert_eq!(body, "\"Wrong pass phrase\"");
        let (_, body) = run(vec![correct("Bob", Some(PASS_PHRASE))]).await;
        assert!(!body.contains("Brussels"));

        // Without the API key nothing is told either.
        let keyless = actix_test::TestRequest::post()
            .uri(&prono_api::correct_answers_path(QUIZ_ID))
            .insert_header((DEVICE_ID_HEADER, "dev-1"))
            .set_json(Entry {
                user: "Ann".into(),
                pass_phrase: Some(PASS_PHRASE.into()),
            });
        let (statuses, _) = run(vec![post(QUIZ_ID, Some("dev-1"), API_KEY, &ann), keyless]).await;
        assert_eq!(statuses[1], StatusCode::UNAUTHORIZED);
    }

    #[actix_web::test]
    async fn scores_of_a_survey_without_correct_answers_are_a_bad_request() {
        let (statuses, body) = run(vec![
            actix_test::TestRequest::get().uri(&prono_api::scores_path(SURVEY_ID)),
            actix_test::TestRequest::get().uri(&prono_api::scores_path(999)),
        ])
        .await;
        assert_eq!(statuses, [StatusCode::BAD_REQUEST; 2]);
        assert_eq!(body, "\"Unknown survey 999\"");
    }

    #[actix_web::test]
    async fn user_check_handles_special_characters() {
        let name = "Zoë a/b?";
        let (statuses, body) = run(vec![
            post(SURVEY_ID, Some("dev-1"), API_KEY, &submission(name)),
            get_user(name, Some("dev-2"), API_KEY),
        ])
        .await;
        assert_eq!(statuses, [StatusCode::OK; 2]);
        assert_eq!(body, "true");
    }

    #[actix_web::test]
    async fn user_check_follows_the_submission_rules() {
        let (statuses, _) = run(vec![
            get_user("alice", Some("dev-1"), "wrong key"),
            get_user("alice", None, API_KEY),
            get_user("alice", Some(" "), API_KEY),
            get_user(&"x".repeat(100), Some("dev-1"), API_KEY),
        ])
        .await;
        assert_eq!(
            statuses,
            [
                StatusCode::UNAUTHORIZED,
                StatusCode::BAD_REQUEST,
                StatusCode::BAD_REQUEST,
                StatusCode::BAD_REQUEST,
            ]
        );
    }

    #[actix_web::test]
    async fn a_malformed_request_is_a_bad_request_with_a_message() {
        let not_json = actix_test::TestRequest::post()
            .uri(&prono_api::answers_path(SURVEY_ID))
            .insert_header((header::AUTHORIZATION, format!("Bearer {API_KEY}")))
            .insert_header((DEVICE_ID_HEADER, "dev-1"))
            .insert_header((header::CONTENT_TYPE, "application/json"))
            .set_payload("{not json");
        let not_a_number = actix_test::TestRequest::get().uri("/api/surveys/abc/answers");
        for req in [not_json, not_a_number] {
            let (statuses, body) = run(vec![req]).await;
            assert_eq!(statuses, [StatusCode::BAD_REQUEST]);
            assert!(body.starts_with("\"Malformed request: "), "{body}");
        }
    }

    #[test]
    fn repository_details_are_not_exposed() {
        let err = ApiError::Prono(Error::Repository("password=hunter2".into()));
        assert_eq!(err.status_code(), StatusCode::INTERNAL_SERVER_ERROR);
        let body = actix_web::body::MessageBody::try_into_bytes(err.error_response().into_body()).unwrap();
        assert_eq!(body, "\"Internal server error\"");
    }
}
