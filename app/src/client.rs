use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use prono_api::{API_KEY, CorrectAnswers, DEVICE_ID_HEADER, Entry, Results, Score, Submission, Survey};

pub const PROD_URL: &str = "https://prono.samagali.myds.me";
#[cfg(target_arch = "wasm32")]
pub const DEV_URL: &str = "http://localhost:8081";

/// What the app needs from the Prono backend. Requests never block: they
/// return a [`Pending`] result to poll.
pub trait Backend {
    fn submit(&self, survey_id: u64, submission: &Submission) -> Pending<()>;
    /// The surveys `pass_phrase` (see [`prono_api::clean_pass_phrase`])
    /// opens; an error says it opens none. The only source of surveys.
    fn open_surveys(&self, pass_phrase: Option<&str>) -> Pending<Vec<Survey>>;
    /// Whether `entry`'s participant may enter survey `survey_id`: an error
    /// says why not, like a name that is not on the survey's name list.
    fn enter(&self, survey_id: u64, entry: &Entry) -> Pending<()>;
    fn results(&self, survey_id: u64) -> Pending<Results>;
    /// The answers `entry`'s participant gave to survey `survey_id`, on any
    /// device: what a survey with private results shows.
    fn own_results(&self, survey_id: u64, entry: &Entry) -> Pending<Results>;
    /// The scores of a scored survey, best first.
    fn scores(&self, survey_id: u64) -> Pending<Vec<Score>>;
    /// Only the score of `entry`'s participant, on any device: what a scored
    /// survey with private results shows.
    fn own_scores(&self, survey_id: u64, entry: &Entry) -> Pending<Vec<Score>>;
    /// The correct answers of a scored survey, which the backend only gives
    /// to `entry`'s participant once they answered it.
    fn correct_answers(&self, survey_id: u64, entry: &Entry) -> Pending<CorrectAnswers>;
    /// Whether `user` (the full name) filled in a survey from another device,
    /// the only one it can use.
    fn bound_elsewhere(&self, user: &str) -> Pending<bool>;
}

/// The result of a request that may still be in flight. The error is a
/// message for the participant.
pub struct Pending<T>(Arc<Mutex<Option<Result<T, String>>>>);

impl<T> Pending<T> {
    /// A request that already finished with `result`, for fakes.
    pub fn ready(result: Result<T, String>) -> Self {
        Self(Arc::new(Mutex::new(Some(result))))
    }

    /// A request that never finishes, for fakes.
    pub fn never() -> Self {
        Self(Arc::default())
    }

    /// The result, once the request finished.
    pub fn take(&self) -> Option<Result<T, String>> {
        lock(&self.0).take()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The backend's REST API, the same on desktop and on the web.
pub struct HttpBackend {
    base_url: String,
    device_id: String,
    /// Repainted when a response arrives, so the UI picks it up.
    ctx: egui::Context,
}

impl HttpBackend {
    pub fn new(base_url: String, device_id: String, ctx: egui::Context) -> Self {
        Self {
            base_url,
            device_id,
            ctx,
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base_url)
    }

    /// Adds the API key and the device id that identify this app.
    fn authorized(&self, mut request: ehttp::Request) -> ehttp::Request {
        request.headers.insert("Authorization", format!("Bearer {API_KEY}"));
        request.headers.insert(DEVICE_ID_HEADER, &self.device_id);
        request
    }

    fn send<T: Send + 'static>(
        &self,
        request: ehttp::Request,
        parse: fn(&ehttp::Response) -> Result<T, String>,
    ) -> Pending<T> {
        let slot = Arc::default();
        let pending = Pending(Arc::clone(&slot));
        let ctx = self.ctx.clone();
        ehttp::fetch(request, move |response| {
            let result = match response {
                Ok(response) if response.ok => parse(&response),
                Ok(response) => Err(error_message(&response)),
                Err(err) => Err(format!("Cannot reach the server ({err})")),
            };
            *lock(&slot) = Some(result);
            ctx.request_repaint();
        });
        pending
    }
}

impl Backend for HttpBackend {
    fn submit(&self, survey_id: u64, submission: &Submission) -> Pending<()> {
        match ehttp::Request::post_json(self.url(&prono_api::answers_path(survey_id)), submission) {
            Ok(request) => self.send(self.authorized(request), |_| Ok(())),
            Err(err) => Pending(Arc::new(Mutex::new(Some(Err(err.to_string()))))),
        }
    }

    fn open_surveys(&self, pass_phrase: Option<&str>) -> Pending<Vec<Survey>> {
        match ehttp::Request::post_json(self.url(prono_api::surveys_path()), &pass_phrase) {
            Ok(request) => self.send(self.authorized(request), parse_json),
            Err(err) => Pending::ready(Err(err.to_string())),
        }
    }

    fn enter(&self, survey_id: u64, entry: &Entry) -> Pending<()> {
        match ehttp::Request::post_json(self.url(&prono_api::entry_path(survey_id)), entry) {
            Ok(request) => self.send(self.authorized(request), |_| Ok(())),
            Err(err) => Pending::ready(Err(err.to_string())),
        }
    }

    fn results(&self, survey_id: u64) -> Pending<Results> {
        // The device id tells the backend whose answers a survey with private results may show.
        let request = ehttp::Request::get(self.url(&prono_api::answers_path(survey_id)));
        self.send(self.authorized(request), parse_json)
    }

    fn own_results(&self, survey_id: u64, entry: &Entry) -> Pending<Results> {
        match ehttp::Request::post_json(self.url(&prono_api::own_answers_path(survey_id)), entry) {
            Ok(request) => self.send(self.authorized(request), parse_json),
            Err(err) => Pending::ready(Err(err.to_string())),
        }
    }

    fn scores(&self, survey_id: u64) -> Pending<Vec<Score>> {
        self.send(
            ehttp::Request::get(self.url(&prono_api::scores_path(survey_id))),
            parse_json,
        )
    }

    fn own_scores(&self, survey_id: u64, entry: &Entry) -> Pending<Vec<Score>> {
        match ehttp::Request::post_json(self.url(&prono_api::own_scores_path(survey_id)), entry) {
            Ok(request) => self.send(self.authorized(request), parse_json),
            Err(err) => Pending::ready(Err(err.to_string())),
        }
    }

    fn correct_answers(&self, survey_id: u64, entry: &Entry) -> Pending<CorrectAnswers> {
        match ehttp::Request::post_json(self.url(&prono_api::correct_answers_path(survey_id)), entry) {
            Ok(request) => self.send(self.authorized(request), parse_json),
            Err(err) => Pending::ready(Err(err.to_string())),
        }
    }

    fn bound_elsewhere(&self, user: &str) -> Pending<bool> {
        let request = ehttp::Request::get(self.url(&prono_api::user_path(user)));
        self.send(self.authorized(request), parse_json)
    }
}

fn parse_json<T: serde::de::DeserializeOwned>(response: &ehttp::Response) -> Result<T, String> {
    response
        .json()
        .map_err(|err| format!("Unexpected answer from the server ({err})"))
}

/// The backend sends its error message as a JSON string.
fn error_message(response: &ehttp::Response) -> String {
    response
        .json::<String>()
        .unwrap_or_else(|_| format!("Server error: {} {}", response.status, response.status_text))
}
