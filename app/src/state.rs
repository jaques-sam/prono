use std::collections::BTreeMap;

use prono_api::{Answer, CorrectAnswers, Entry, Invalid, Results, Score, Submission, Survey};
use serde::{Deserialize, Serialize};

use crate::client::{Backend, Pending};

/// Seconds the name must stay unchanged before the backend is asked about it.
pub const NAME_CHECK_DELAY: f64 = 0.5;

/// Whether answers may be reset. Release builds, which real participants use,
/// never allow it: a filled-in prono stays filled in. Debug builds keep it for
/// development.
pub const CAN_RESET: bool = cfg!(debug_assertions);

/// What the participant is doing.
#[derive(Default, Serialize, Deserialize)]
pub enum Phase {
    /// Entering a name and picking a survey.
    #[default]
    Start,
    /// Filling in `survey`; `answers` follow its question order.
    Answering { survey: Survey, answers: Vec<Answer> },
    /// Submitted `survey`; showing everyone's answers.
    Done { survey: Survey },
}

/// The answers somebody started to give to a survey, kept over a restart.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Draft {
    /// Whose answers they are: another name starts from scratch.
    pub user: String,
    pub answers: Vec<Answer>,
}

/// Something the participant asked for in the UI.
#[derive(Clone, Copy)]
pub enum Action {
    /// Ask the backend which surveys the typed pass phrase opens.
    SubmitPassPhrase,
    StartSurvey(u64),
    ResetAnswers,
    Submit,
    ChooseAnotherSurvey,
    /// Back from the questions to the start screen (the "Other survey"
    /// button), e.g. after the name was refused; ignored while a request is in
    /// flight.
    OtherSurvey,
    DismissError,
}

/// The app's state and flow, without any drawing: the UI shows it, edits the
/// answers in place, and turns clicks into [`Action`]s.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub first_name: String,
    pub last_name: String,
    /// What is typed in the pass phrase field. A secret: never persisted.
    #[serde(skip)]
    pub pass_phrase: String,
    /// The surveys the backend opened for a submitted pass phrase.
    #[serde(skip)]
    unlocked: Option<Unlocked>,
    pub phase: Phase,
    /// The unfinished answers, by survey id. The questions being answered
    /// cannot go on after a restart (the pass phrase is not persisted), their
    /// answers are kept here until the participant opens the survey again.
    pub drafts: BTreeMap<u64, Draft>,
    #[serde(skip)]
    pub results: Option<Results>,
    /// The scores of a scored survey, once fetched.
    #[serde(skip)]
    pub scores: Option<Vec<Score>>,
    /// The correct answers of a scored survey, once fetched: the backend only
    /// gives them to a participant who answered.
    #[serde(skip)]
    pub correct_answers: Option<CorrectAnswers>,
    /// Shown to the participant until dismissed.
    #[serde(skip)]
    pub error: Option<String>,
    #[serde(skip)]
    request: Option<Request>,
    /// The earlier answers of a returning participant, being fetched. Apart
    /// from `request` because it must not keep the participant from answering.
    #[serde(skip)]
    earlier: Option<Earlier>,
    #[serde(skip)]
    name_check: NameCheck,
}

/// The surveys a pass phrase opened, and that pass phrase: it is what
/// authorizes the submissions to them.
struct Unlocked {
    pass_phrase: String,
    surveys: Vec<Survey>,
}

/// Looking up whether `user` answered a survey before.
struct Earlier {
    user: String,
    results: Pending<Results>,
}

enum Request {
    /// Waiting for the backend to name the surveys `pass_phrase` (as the
    /// backend gets it, blank if it was) opens.
    Unlocking {
        pass_phrase: String,
        pending: Pending<Vec<Survey>>,
    },
    /// Waiting for the backend to let `user` into a survey.
    Entering {
        survey: Survey,
        user: String,
        pending: Pending<()>,
    },
    Submit(Pending<()>),
    Results(Pending<Results>),
    Scores(Pending<Vec<Score>>),
    CorrectAnswers(Pending<CorrectAnswers>),
}

/// Finding out, while the name is typed, whether it filled in a survey from
/// another device: a name stays bound to that device.
#[derive(Default)]
struct NameCheck {
    /// The full name as last seen, and when it changed (in seconds).
    typed: String,
    changed_at: f64,
    /// The name being asked about, and the answer to come.
    pending: Option<(String, Pending<bool>)>,
    /// The last answer: a name and whether it is bound to another device,
    /// `None` if the lookup failed.
    answer: Option<(String, Option<bool>)>,
}

impl State {
    /// Drops what cannot go on after a restart: the questions being answered
    /// need the pass phrase to be submitted, and the answers of a survey with
    /// private results to be seen, and that is never persisted. The
    /// participant enters it again to choose a survey. The answers given so
    /// far are not lost: they are kept as a [`Draft`], and are back when the
    /// participant opens that survey again.
    #[must_use]
    pub fn restored(mut self) -> Self {
        self.phase = match std::mem::take(&mut self.phase) {
            Phase::Answering { survey, answers } => {
                let user = prono_api::full_name(&self.first_name, &self.last_name);
                self.drafts.insert(survey.id, Draft { user, answers });
                Phase::Start
            }
            Phase::Done { survey } if survey.private_results => Phase::Start,
            phase => phase,
        };
        self
    }

    /// The survey being answered or shown, if any.
    pub fn survey(&self) -> Option<&Survey> {
        match &self.phase {
            Phase::Start => None,
            Phase::Answering { survey, .. } | Phase::Done { survey } => Some(survey),
        }
    }

    /// The participant's name as it is stored, "First Last".
    ///
    /// # Errors
    ///
    /// [`Invalid::UserName`] unless both parts are filled in.
    pub fn full_name(&self) -> Result<String, Invalid> {
        prono_api::check_name_parts(&self.first_name, &self.last_name)
    }

    /// Whether a request is in flight.
    pub fn is_busy(&self) -> bool {
        self.request.is_some()
    }

    pub fn apply(&mut self, action: Action, backend: &impl Backend) {
        match action {
            Action::SubmitPassPhrase => self.unlock(backend),
            Action::StartSurvey(survey_id) => self.start(survey_id, backend),
            Action::ResetAnswers => {
                if CAN_RESET && let Phase::Answering { survey, answers } = &mut self.phase {
                    *answers = survey.empty_answers();
                }
            }
            Action::Submit => self.submit(backend),
            Action::ChooseAnotherSurvey => self.back_to_start(),
            Action::OtherSurvey => {
                // Only while nothing is in flight: a submission must not
                // finish unseen.
                if !self.is_busy() {
                    self.back_to_start();
                    self.error = None;
                }
            }
            Action::DismissError => self.error = None,
        }
    }

    fn back_to_start(&mut self) {
        self.phase = Phase::Start;
        self.results = None;
        self.scores = None;
        self.correct_answers = None;
        self.request = None;
        self.earlier = None;
    }

    /// Takes in finished requests, and fetches results when they are
    /// missing. Call it every frame.
    pub fn poll(&mut self, backend: &impl Backend) {
        self.poll_earlier();
        match self.request.take() {
            Some(Request::Unlocking { pass_phrase, pending }) => match pending.take() {
                None => self.request = Some(Request::Unlocking { pass_phrase, pending }),
                Some(Ok(surveys)) => self.unlocked = Some(Unlocked { pass_phrase, surveys }),
                Some(Err(err)) => {
                    // Whatever was offered belongs to an earlier pass phrase.
                    self.unlocked = None;
                    self.error = Some(err);
                }
            },
            Some(Request::Entering { survey, user, pending }) => match pending.take() {
                None => self.request = Some(Request::Entering { survey, user, pending }),
                Some(Ok(())) => self.open(survey, user, backend),
                Some(Err(err)) => self.error = Some(err),
            },
            Some(Request::Submit(pending)) => match pending.take() {
                None => self.request = Some(Request::Submit(pending)),
                Some(Ok(())) => match std::mem::take(&mut self.phase) {
                    Phase::Answering { survey, .. } => {
                        self.phase = Phase::Done { survey };
                        self.results = None;
                        self.scores = None;
                        self.correct_answers = None;
                    }
                    other => self.phase = other,
                },
                Some(Err(err)) => self.error = Some(err),
            },
            Some(Request::Results(pending)) => match pending.take() {
                None => self.request = Some(Request::Results(pending)),
                Some(Ok(results)) => self.results = Some(results),
                Some(Err(err)) => self.error = Some(err),
            },
            Some(Request::Scores(pending)) => match pending.take() {
                None => self.request = Some(Request::Scores(pending)),
                Some(Ok(scores)) => self.scores = Some(scores),
                Some(Err(err)) => self.error = Some(err),
            },
            Some(Request::CorrectAnswers(pending)) => match pending.take() {
                None => self.request = Some(Request::CorrectAnswers(pending)),
                Some(Ok(correct)) => self.correct_answers = Some(correct),
                Some(Err(err)) => self.error = Some(err),
            },
            None => {}
        }

        // After an error, wait until it is dismissed before retrying. The
        // scores and the correct answers of a scored survey follow the results.
        if let Phase::Done { survey } = &self.phase
            && self.request.is_none()
            && self.error.is_none()
        {
            if self.results.is_none() {
                let user = self.full_name().unwrap_or_default();
                let pending = self.fetch_results(survey, user, backend);
                self.request = Some(Request::Results(pending));
            } else if survey.scored && self.scores.is_none() {
                let user = self.full_name().unwrap_or_default();
                self.request = Some(Request::Scores(self.fetch_scores(survey, user, backend)));
            } else if survey.scored && self.correct_answers.is_none() {
                let entry = self.entry(self.full_name().unwrap_or_default());
                self.request = Some(Request::CorrectAnswers(backend.correct_answers(survey.id, &entry)));
            }
        }
    }

    /// Shows everyone's answers instead of the questions once it turns out
    /// the participant answered the survey before: answers are final. The
    /// lookup is a convenience: when it fails or finds nothing, the
    /// participant just answers (the backend refuses a second submission
    /// anyway).
    fn poll_earlier(&mut self) {
        let Some(earlier) = self.earlier.take() else { return };
        let Some(found) = earlier.results.take() else {
            self.earlier = Some(earlier);
            return;
        };
        let (Phase::Answering { survey, .. }, Ok(results)) = (&self.phase, found) else {
            return;
        };
        if survey.answers_of(&results, &earlier.user).is_some() {
            self.phase = Phase::Done { survey: survey.clone() };
            self.results = Some(results);
        }
    }

    /// Asks the backend whether the typed name already filled in a survey,
    /// once the
    /// name stayed unchanged for [`NAME_CHECK_DELAY`] (`now` is in seconds).
    /// It only asks for a changed, valid name, so moving the cursor or
    /// clicking around costs nothing. A failed lookup is reported in
    /// [`State::error`] and not repeated until the name changes. Call it
    /// every frame.
    ///
    /// Returns how many seconds to wait before it must be called again, if
    /// it is waiting for the typing to pause.
    pub fn check_name(&mut self, backend: &impl Backend, now: f64) -> Option<f64> {
        if let Some((name, pending)) = self.name_check.pending.take() {
            match pending.take() {
                None => self.name_check.pending = Some((name, pending)),
                Some(Ok(answered)) => self.name_check.answer = Some((name, Some(answered))),
                Some(Err(err)) => {
                    self.name_check.answer = Some((name, None));
                    self.error = Some(err);
                }
            }
        }
        if !matches!(self.phase, Phase::Start) {
            return None;
        }

        let name = prono_api::full_name(&self.first_name, &self.last_name);
        let valid = self.full_name().is_ok();
        let check = &mut self.name_check;
        if name != check.typed {
            check.typed.clone_from(&name);
            check.changed_at = now;
        }
        let known = |asked: &String| *asked == name;
        if !valid
            || check.answer.as_ref().is_some_and(|(asked, _)| known(asked))
            || check.pending.as_ref().is_some_and(|(asked, _)| known(asked))
        {
            return None;
        }

        let wait = NAME_CHECK_DELAY - (now - check.changed_at);
        if wait > 0.0 {
            return Some(wait);
        }
        let elsewhere = backend.bound_elsewhere(&name);
        check.pending = Some((name, elsewhere));
        None
    }

    /// A warning for the participant if the typed name filled in a survey
    /// from another device, once the backend said so.
    pub fn name_warning(&self) -> Option<String> {
        let name = self.full_name().ok()?;
        match &self.name_check.answer {
            Some((asked, Some(true))) if *asked == name => Some(format!(
                "For security reasons, \"{name}\" can only fill in surveys on the device it first answered from:\n \
                 here you can only see the surveys it filled in. If that was not you, please use another name."
            )),
            _ => None,
        }
    }

    /// Asks the backend for the surveys the typed pass phrase opens: nothing
    /// is offered before, and nothing without a right pass phrase.
    fn unlock(&mut self, backend: &impl Backend) {
        if self.is_busy() {
            return;
        }
        self.error = None;
        let pass_phrase = prono_api::clean_pass_phrase(&self.pass_phrase);
        self.request = Some(Request::Unlocking {
            pending: backend.open_surveys(pass_phrase.as_deref()),
            pass_phrase: pass_phrase.unwrap_or_default(),
        });
    }

    /// The surveys the typed pass phrase opens, if the backend named them for
    /// exactly this pass phrase: changing the field hides them until it is
    /// submitted again.
    pub fn open_surveys(&self) -> Option<&[Survey]> {
        let unlocked = self.unlocked.as_ref()?;
        let typed = prono_api::clean_pass_phrase(&self.pass_phrase)?;
        (typed == unlocked.pass_phrase).then_some(unlocked.surveys.as_slice())
    }

    fn start(&mut self, survey_id: u64, backend: &impl Backend) {
        if self.is_busy() {
            return;
        }
        let user = match self.full_name() {
            Ok(user) => user,
            Err(err) => {
                self.error = Some(err.to_string());
                return;
            }
        };
        let survey = self
            .open_surveys()
            .and_then(|surveys| surveys.iter().find(|survey| survey.id == survey_id))
            .cloned();
        let Some(survey) = survey else {
            self.error = Some("This survey is not available for you".into());
            return;
        };
        self.error = None;
        // The backend tells whether this name may enter, before the questions
        // are shown: the name list stays on the backend, and so does the
        // device a name is bound to (another device only sees the surveys
        // the name filled in).
        self.request = Some(Request::Entering {
            pending: backend.enter(survey.id, &self.entry(user.clone())),
            survey,
            user,
        });
    }

    /// `user`'s [`Entry`], with the pass phrase that opened the surveys.
    fn entry(&self, user: String) -> Entry {
        let pass_phrase = self
            .unlocked
            .as_ref()
            .and_then(|u| prono_api::clean_pass_phrase(&u.pass_phrase));
        Entry { user, pass_phrase }
    }

    /// The results `survey` shows to `user`: everyone's answers, or only
    /// their own for a survey with private results, found by name and pass
    /// phrase, so on any device.
    fn fetch_results(&self, survey: &Survey, user: String, backend: &impl Backend) -> Pending<Results> {
        if survey.private_results {
            backend.own_results(survey.id, &self.entry(user))
        } else {
            backend.results(survey.id)
        }
    }

    /// The scores `survey` shows to `user`: everyone's, or only their own for
    /// a survey with private results, like [`fetch_results`](Self::fetch_results).
    fn fetch_scores(&self, survey: &Survey, user: String, backend: &impl Backend) -> Pending<Vec<Score>> {
        if survey.private_results {
            backend.own_scores(survey.id, &self.entry(user))
        } else {
            backend.scores(survey.id)
        }
    }

    /// Shows the questions of `survey` to `user`.
    fn open(&mut self, survey: Survey, user: String, backend: &impl Backend) {
        let answers = self
            .take_draft(&survey, &user)
            .unwrap_or_else(|| survey.empty_answers());
        // A returning participant's answers are found among the results.
        self.earlier = Some(Earlier {
            results: self.fetch_results(&survey, user.clone(), backend),
            user,
        });
        self.phase = Phase::Answering { answers, survey };
    }

    /// The answers `user` started to give to `survey`, if the survey still
    /// asks what they answered. A draft that does not fit is dropped.
    fn take_draft(&mut self, survey: &Survey, user: &str) -> Option<Vec<Answer>> {
        let draft = self.drafts.remove(&survey.id)?;
        let fits = draft.user == user
            && survey.questions.len() == draft.answers.len()
            && survey
                .questions
                .iter()
                .zip(&draft.answers)
                .all(|(q, a)| q.kind == a.kind());
        fits.then_some(draft.answers)
    }

    /// What submitting now would send, or what is wrong with it.
    fn submission(&self) -> Result<Submission, String> {
        let Phase::Answering { survey, answers } = &self.phase else {
            return Err("There are no questions to submit".into());
        };
        let user = self.full_name().map_err(|err| err.to_string())?;
        let pass_phrase = self
            .unlocked
            .as_ref()
            .map_or("", |unlocked| unlocked.pass_phrase.as_str());
        let submission = Submission::new(&user, survey, answers).with_pass_phrase(pass_phrase);
        submission.validate(survey).map_err(|err| err.to_string())?;
        Ok(submission)
    }

    /// Whether the questions are answered well enough to submit: the Submit
    /// button is only enabled then.
    pub fn can_submit(&self) -> bool {
        self.submission().is_ok()
    }

    fn submit(&mut self, backend: &impl Backend) {
        let Phase::Answering { survey, .. } = &self.phase else {
            return;
        };
        if self.is_busy() {
            return;
        }
        let survey_id = survey.id;
        match self.submission() {
            Ok(submission) => {
                self.error = None;
                self.request = Some(Request::Submit(backend.submit(survey_id, &submission)));
            }
            Err(err) => self.error = Some(err),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use prono_api::{AnswerKind, UserAnswer, samples};

    use super::*;

    const SURVEY_ID: u64 = 1;
    const COURSE_ID: u64 = 2;
    /// The pass phrase the fake backend knows.
    const PASS_PHRASE: &str = "open sesame";

    /// The sample survey `id`.
    fn sample(id: u64) -> Survey {
        match id {
            SURVEY_ID => samples::starship(),
            COURSE_ID => samples::course(),
            _ => panic!("no sample survey {id}"),
        }
    }

    /// Answers requests immediately with `submit_result`, or never if `None`.
    struct FakeBackend {
        submit_result: Option<Result<(), String>>,
        submissions: RefCell<Vec<Submission>>,
        /// What `open_surveys` says, or never answers if `None`.
        open_answer: Option<Result<Vec<Survey>, String>>,
        /// The pass phrase of each request for surveys, in order.
        open_requests: RefCell<Vec<Option<String>>>,
        results_requests: Cell<usize>,
        /// What `enter` says, or never answers if `None`.
        enter_answer: Option<Result<(), String>>,
        /// The survey and the entry of each request to enter, in order.
        enter_requests: RefCell<Vec<(u64, Entry)>>,
        /// What `scores` returns, or never answers if `None`.
        scores_answer: Option<Result<Vec<Score>, String>>,
        scores_requests: Cell<usize>,
        /// The survey and the entry of each request for the own score, in
        /// order; answered with `scores_answer`.
        own_scores_requests: RefCell<Vec<(u64, Entry)>>,
        /// What `correct_answers` returns, or never answers if `None`.
        correct_answer: Option<Result<CorrectAnswers, String>>,
        /// The survey and the entry of each request for correct answers, in order.
        correct_requests: RefCell<Vec<(u64, Entry)>>,
        /// What `bound_elsewhere` returns, or never answers if `None`.
        name_answer: Option<Result<bool, String>>,
        name_requests: RefCell<Vec<String>>,
        /// What `results` returns, or never answers if `None`.
        results_answer: Option<Result<Results, String>>,
        /// What `own_results` returns, or never answers if `None`.
        own_answer: Option<Result<Results, String>>,
        /// The survey and the entry of each request for own results, in order.
        own_requests: RefCell<Vec<(u64, Entry)>>,
    }

    /// The sample surveys with the given ids.
    fn surveys_of(ids: &[u64]) -> Vec<Survey> {
        ids.iter().map(|id| sample(*id)).collect()
    }

    impl FakeBackend {
        fn new(submit_result: Option<Result<(), String>>) -> Self {
            Self {
                submit_result,
                submissions: RefCell::default(),
                open_answer: Some(Ok(surveys_of(&[SURVEY_ID, COURSE_ID]))),
                open_requests: RefCell::default(),
                results_requests: Cell::default(),
                enter_answer: Some(Ok(())),
                enter_requests: RefCell::default(),
                scores_answer: Some(Ok(Vec::new())),
                scores_requests: Cell::default(),
                own_scores_requests: RefCell::default(),
                correct_answer: Some(Ok(CorrectAnswers::new())),
                correct_requests: RefCell::default(),
                name_answer: Some(Ok(false)),
                name_requests: RefCell::default(),
                results_answer: Some(Ok(Results::new())),
                own_answer: Some(Ok(Results::new())),
                own_requests: RefCell::default(),
            }
        }

        fn with_open_answer(mut self, answer: Option<Result<Vec<Survey>, String>>) -> Self {
            self.open_answer = answer;
            self
        }

        fn with_enter_answer(mut self, answer: Option<Result<(), String>>) -> Self {
            self.enter_answer = answer;
            self
        }

        fn with_results(mut self, answer: Option<Result<Results, String>>) -> Self {
            self.results_answer = answer;
            self
        }

        fn with_own_results(mut self, answer: Option<Result<Results, String>>) -> Self {
            self.own_answer = answer;
            self
        }

        fn with_correct_answers(mut self, answer: Option<Result<CorrectAnswers, String>>) -> Self {
            self.correct_answer = answer;
            self
        }

        fn with_scores(mut self, answer: Option<Result<Vec<Score>, String>>) -> Self {
            self.scores_answer = answer;
            self
        }

        fn with_name_answer(mut self, answer: Option<Result<bool, String>>) -> Self {
            self.name_answer = answer;
            self
        }

        /// Every name filled in a survey from another device (or none did).
        fn with_elsewhere(self, elsewhere: bool) -> Self {
            self.with_name_answer(Some(Ok(elsewhere)))
        }
    }

    impl Backend for FakeBackend {
        fn submit(&self, _survey_id: u64, submission: &Submission) -> Pending<()> {
            self.submissions.borrow_mut().push(submission.clone());
            self.submit_result.clone().map_or_else(Pending::never, Pending::ready)
        }

        fn open_surveys(&self, pass_phrase: Option<&str>) -> Pending<Vec<Survey>> {
            self.open_requests.borrow_mut().push(pass_phrase.map(Into::into));
            self.open_answer.clone().map_or_else(Pending::never, Pending::ready)
        }

        fn enter(&self, survey_id: u64, entry: &Entry) -> Pending<()> {
            self.enter_requests.borrow_mut().push((survey_id, entry.clone()));
            self.enter_answer.clone().map_or_else(Pending::never, Pending::ready)
        }

        fn results(&self, _survey_id: u64) -> Pending<Results> {
            self.results_requests.set(self.results_requests.get() + 1);
            self.results_answer.clone().map_or_else(Pending::never, Pending::ready)
        }

        fn own_results(&self, survey_id: u64, entry: &Entry) -> Pending<Results> {
            self.own_requests.borrow_mut().push((survey_id, entry.clone()));
            self.own_answer.clone().map_or_else(Pending::never, Pending::ready)
        }

        fn scores(&self, _survey_id: u64) -> Pending<Vec<Score>> {
            self.scores_requests.set(self.scores_requests.get() + 1);
            self.scores_answer.clone().map_or_else(Pending::never, Pending::ready)
        }

        fn own_scores(&self, survey_id: u64, entry: &Entry) -> Pending<Vec<Score>> {
            self.own_scores_requests.borrow_mut().push((survey_id, entry.clone()));
            self.scores_answer.clone().map_or_else(Pending::never, Pending::ready)
        }

        fn correct_answers(&self, survey_id: u64, entry: &Entry) -> Pending<CorrectAnswers> {
            self.correct_requests.borrow_mut().push((survey_id, entry.clone()));
            self.correct_answer.clone().map_or_else(Pending::never, Pending::ready)
        }

        fn bound_elsewhere(&self, user: &str) -> Pending<bool> {
            self.name_requests.borrow_mut().push(user.into());
            self.name_answer.clone().map_or_else(Pending::never, Pending::ready)
        }
    }

    /// A state with `name` ("First Last", the last part may be missing) typed.
    fn typing(name: &str) -> State {
        let (first, last) = name.trim().split_once(' ').unwrap_or((name, ""));
        State {
            first_name: first.into(),
            last_name: last.into(),
            ..State::default()
        }
    }

    /// Lets the typing of `state` pause from `from` on, until the backend's
    /// answer is in.
    fn look_up(state: &mut State, backend: &FakeBackend, from: f64) {
        state.check_name(backend, from);
        state.check_name(backend, from + 1.0); // asks
        state.check_name(backend, from + 1.1); // answer in
    }

    /// A state whose typed name the backend answered for.
    fn known(name: &str, backend: &FakeBackend) -> State {
        let mut state = typing(name);
        look_up(&mut state, backend, 0.0);
        state
    }

    /// A state with `name` typed and the right pass phrase submitted, so the
    /// backend named the surveys it opens.
    fn unlocked(name: &str, backend: &FakeBackend) -> State {
        let mut state = known(name, backend);
        state.pass_phrase = PASS_PHRASE.into();
        state.apply(Action::SubmitPassPhrase, backend);
        state.poll(backend);
        state
    }

    /// Starts survey `survey_id`, and enters it once the backend lets the
    /// name in.
    fn start(state: &mut State, survey_id: u64, backend: &FakeBackend) {
        state.apply(Action::StartSurvey(survey_id), backend);
        state.poll(backend);
    }

    fn answering(name: &str) -> State {
        let backend = FakeBackend::new(None);
        let mut state = unlocked(name, &backend);
        start(&mut state, SURVEY_ID, &backend);
        state
    }

    fn ids(surveys: Option<&[Survey]>) -> Option<Vec<u64>> {
        surveys.map(|surveys| surveys.iter().map(|survey| survey.id).collect())
    }

    #[test]
    fn full_name_needs_a_first_and_a_last_name() {
        let padded = State {
            first_name: "  Sam ".into(),
            last_name: " Smith  ".into(),
            ..State::default()
        };
        assert_eq!(padded.full_name().as_deref(), Ok("Sam Smith"));
        assert_eq!(typing("Sam").full_name(), Err(Invalid::UserName));
        assert_eq!(typing("  Smith").full_name(), Err(Invalid::UserName));
        assert_eq!(typing("   ").full_name(), Err(Invalid::UserName));
        let long = "a".repeat(prono_api::MAX_USER_NAME_LEN);
        assert_eq!(typing(&format!("{long} b")).full_name(), Err(Invalid::UserName));
        assert!(typing(&format!("{} b", &long[2..])).full_name().is_ok());
    }

    #[test]
    fn starting_requires_a_full_name() {
        for name in ["Sam", "  "] {
            let mut state = typing(name);
            state.apply(Action::StartSurvey(SURVEY_ID), &FakeBackend::new(None));
            assert!(matches!(state.phase, Phase::Start));
            assert_eq!(
                state.error.as_deref(),
                Some("Please fill in your first and last name (at most 64 characters)")
            );
        }
    }

    #[test]
    fn starting_shows_blank_answers() {
        let state = answering("Sam Smith");
        let Phase::Answering { survey, answers } = &state.phase else {
            panic!("not answering");
        };
        assert_eq!(survey.id, SURVEY_ID);
        assert_eq!(*answers, sample(SURVEY_ID).empty_answers());
    }

    #[test]
    fn nothing_is_offered_before_the_pass_phrase_is_submitted() {
        let backend = FakeBackend::new(None);
        let mut state = known("Sam Smith", &backend);
        assert_eq!(ids(state.open_surveys()), None);
        state.pass_phrase = PASS_PHRASE.into();
        state.poll(&backend);
        assert_eq!(ids(state.open_surveys()), None, "typing is not submitting");
        assert!(backend.open_requests.borrow().is_empty());
    }

    #[test]
    fn submitting_the_pass_phrase_asks_the_backend_for_its_surveys() {
        let backend = FakeBackend::new(None).with_open_answer(None);
        let mut state = known("Sam Smith", &backend);
        state.pass_phrase = "  open sesame ".into();

        state.apply(Action::SubmitPassPhrase, &backend);
        state.poll(&backend);
        assert!(state.is_busy(), "still waiting for the backend");
        assert_eq!(ids(state.open_surveys()), None);
        assert_eq!(*backend.open_requests.borrow(), [Some("open sesame".to_string())]);

        // Nothing is asked twice while the backend is asked.
        state.apply(Action::SubmitPassPhrase, &backend);
        assert_eq!(backend.open_requests.borrow().len(), 1);

        let backend = FakeBackend::new(None);
        let state = unlocked("Sam Smith", &backend);
        assert_eq!(ids(state.open_surveys()), Some(vec![SURVEY_ID, COURSE_ID]));
        assert!(!state.is_busy());
        assert!(state.error.is_none());
    }

    #[test]
    fn a_refused_pass_phrase_offers_nothing_and_shows_the_error() {
        let backend = FakeBackend::new(None).with_open_answer(Some(Err("Wrong pass phrase".into())));
        for typed in ["wrong", "", "   "] {
            let mut state = known("Sam Smith", &backend);
            state.pass_phrase = typed.into();
            state.apply(Action::SubmitPassPhrase, &backend);
            state.poll(&backend);
            assert_eq!(ids(state.open_surveys()), None, "opened with \"{typed}\"");
            assert!(!state.is_busy());
            assert_eq!(state.error.as_deref(), Some("Wrong pass phrase"));
        }
        assert_eq!(
            *backend.open_requests.borrow(),
            [Some("wrong".to_string()), None, None],
            "a blank phrase is sent as none"
        );
    }

    #[test]
    fn a_refused_pass_phrase_takes_back_what_an_earlier_one_opened() {
        let mut state = unlocked("Sam Smith", &FakeBackend::new(None));
        assert!(state.open_surveys().is_some());

        let refusing = FakeBackend::new(None).with_open_answer(Some(Err("Wrong pass phrase".into())));
        state.pass_phrase = "wrong".into();
        state.apply(Action::SubmitPassPhrase, &refusing);
        state.poll(&refusing);
        state.pass_phrase = PASS_PHRASE.into();
        assert_eq!(ids(state.open_surveys()), None);
    }

    #[test]
    fn changing_the_pass_phrase_hides_the_surveys_until_it_is_submitted_again() {
        let backend = FakeBackend::new(None);
        let mut state = unlocked("Sam Smith", &backend);
        assert!(state.open_surveys().is_some());

        state.pass_phrase = "open sesam".into();
        assert_eq!(ids(state.open_surveys()), None);
        state.pass_phrase.clear();
        assert_eq!(ids(state.open_surveys()), None);
        // Surrounding blanks do not matter, as for the backend.
        state.pass_phrase = format!(" {PASS_PHRASE}\n");
        assert!(state.open_surveys().is_some());
    }

    #[test]
    fn a_survey_the_pass_phrase_does_not_open_cannot_be_started() {
        let backend = FakeBackend::new(None).with_open_answer(Some(Ok(surveys_of(&[SURVEY_ID]))));
        let mut state = unlocked("Sam Smith", &backend);
        assert_eq!(ids(state.open_surveys()), Some(vec![SURVEY_ID]));
        start(&mut state, COURSE_ID, &backend);
        assert!(matches!(state.phase, Phase::Start));
        assert_eq!(state.error.as_deref(), Some("This survey is not available for you"));
        assert_eq!(backend.results_requests.get(), 0);

        start(&mut state, SURVEY_ID, &backend);
        assert!(matches!(state.phase, Phase::Answering { .. }));
        assert!(state.error.is_none());
    }

    #[test]
    fn a_survey_with_a_name_list_is_entered_once_the_backend_lets_the_name_in() {
        let backend = FakeBackend::new(None);
        let mut state = unlocked("Sam Smith", &backend);
        state.apply(Action::StartSurvey(COURSE_ID), &backend);
        assert!(matches!(state.phase, Phase::Start), "not before the backend said so");
        assert!(state.is_busy());
        assert_eq!(backend.results_requests.get(), 0);

        state.poll(&backend);
        assert!(matches!(state.phase, Phase::Answering { .. }));
        assert!(state.error.is_none());
        let entry = Entry {
            user: "Sam Smith".into(),
            pass_phrase: Some(PASS_PHRASE.into()),
        };
        assert_eq!(*backend.enter_requests.borrow(), [(COURSE_ID, entry)]);
    }

    #[test]
    fn a_name_that_is_not_on_the_list_does_not_enter_the_survey() {
        let backend =
            FakeBackend::new(None).with_enter_answer(Some(Err("You are not on the list for this survey".into())));
        let mut state = unlocked("Sam Smith", &backend);
        start(&mut state, COURSE_ID, &backend);
        state.poll(&backend);
        assert!(matches!(state.phase, Phase::Start));
        assert_eq!(state.error.as_deref(), Some("You are not on the list for this survey"));
        assert!(!state.is_busy());
        assert_eq!(backend.results_requests.get(), 0, "the survey was not even loaded");
    }

    #[test]
    fn also_a_survey_without_a_name_list_waits_for_the_backend_to_let_the_name_in() {
        // It may still refuse a name bound to another device.
        let backend = FakeBackend::new(None).with_enter_answer(None);
        let mut state = unlocked("Sam Smith", &backend);
        start(&mut state, SURVEY_ID, &backend);
        assert!(matches!(state.phase, Phase::Start));
        assert!(state.is_busy());
        assert_eq!(backend.enter_requests.borrow()[0].0, SURVEY_ID);
    }

    #[test]
    fn a_name_bound_to_another_device_does_not_enter_a_survey_it_did_not_fill_in() {
        let refused = "For security reasons, this name can only fill in surveys on the device it first answered from";
        let backend = FakeBackend::new(None).with_enter_answer(Some(Err(refused.into())));
        let mut state = unlocked("Sam Smith", &backend);
        start(&mut state, SURVEY_ID, &backend);
        assert!(matches!(state.phase, Phase::Start));
        assert_eq!(state.error.as_deref(), Some(refused));
    }

    #[test]
    fn a_private_survey_finds_my_own_answers_by_name_and_pass_phrase() {
        let survey = sample(COURSE_ID);
        let mine = |user: &str| -> Results {
            survey
                .questions
                .iter()
                .zip(samples::course_answers())
                .map(|(question, answer)| {
                    (
                        question.id,
                        vec![UserAnswer {
                            user: user.into(),
                            answer,
                        }],
                    )
                })
                .collect()
        };
        let backend = FakeBackend::new(None).with_own_results(Some(Ok(mine("Sam Smith"))));
        let mut state = unlocked("sam smith", &backend);
        start(&mut state, COURSE_ID, &backend);
        state.poll(&backend);

        assert!(matches!(state.phase, Phase::Done { .. }), "my answers are shown");
        assert_eq!(state.results, Some(mine("Sam Smith")));
        let entry = Entry {
            user: "sam smith".into(),
            pass_phrase: Some(PASS_PHRASE.into()),
        };
        assert_eq!(*backend.own_requests.borrow(), [(COURSE_ID, entry)]);
        assert_eq!(backend.results_requests.get(), 0, "not everyone's results");
    }

    #[test]
    fn a_private_survey_fetches_my_own_answers_after_submitting() {
        let backend = FakeBackend::new(Some(Ok(())));
        let mut state = unlocked("Sam Smith", &backend);
        start(&mut state, COURSE_ID, &backend);
        if let Phase::Answering { answers, .. } = &mut state.phase {
            *answers = samples::course_answers();
        }
        state.apply(Action::Submit, &backend);
        state.poll(&backend); // submitted
        state.poll(&backend); // results fetched
        assert!(matches!(state.phase, Phase::Done { .. }));
        assert_eq!(
            backend.own_requests.borrow().len(),
            2,
            "on opening, and after submitting"
        );
        assert_eq!(backend.results_requests.get(), 0);
    }

    #[test]
    fn a_survey_cannot_be_started_before_its_pass_phrase_was_submitted() {
        let backend = FakeBackend::new(None);
        // Not even asked.
        let mut state = known("Sam Smith", &backend);
        start(&mut state, SURVEY_ID, &backend);
        assert!(matches!(state.phase, Phase::Start));
        assert!(state.error.is_some());

        // The surveys are for the pass phrase that was submitted, not for the typed one.
        let mut state = unlocked("Sam Smith", &backend);
        state.pass_phrase = "something else".into();
        start(&mut state, SURVEY_ID, &backend);
        assert!(matches!(state.phase, Phase::Start));
        assert!(state.error.is_some());
    }

    #[test]
    fn reset_restores_blank_answers_only_where_allowed() {
        let mut state = answering("Sam Smith");
        let filled = Answer::PredictionDate {
            day: None,
            month: 1,
            year: 2099,
        };
        if let Phase::Answering { answers, .. } = &mut state.phase {
            answers[0] = filled.clone();
        }
        state.apply(Action::ResetAnswers, &FakeBackend::new(None));
        let Phase::Answering { answers, .. } = &state.phase else {
            panic!("not answering");
        };
        if CAN_RESET {
            assert_eq!(*answers, sample(SURVEY_ID).empty_answers());
        } else {
            assert_eq!(answers[0], filled);
        }
    }

    #[test]
    fn successful_submit_shows_results() {
        let backend = FakeBackend::new(Some(Ok(())));
        let mut state = answering(" Sam  Smith ");
        state.apply(Action::Submit, &backend);
        assert!(state.is_busy());
        assert_eq!(backend.submissions.borrow()[0].user, "Sam Smith");
        assert_eq!(
            backend.submissions.borrow()[0].pass_phrase.as_deref(),
            Some(PASS_PHRASE)
        );

        state.poll(&backend); // submit done, results requested
        assert!(matches!(&state.phase, Phase::Done { survey } if survey.id == SURVEY_ID));
        state.poll(&backend); // results arrived
        assert_eq!(state.results, Some(Results::new()));
        assert!(!state.is_busy());

        state.poll(&backend);
        assert_eq!(backend.results_requests.get(), 1);
    }

    #[test]
    fn failed_submit_keeps_answers_and_shows_error() {
        let backend = FakeBackend::new(Some(Err("You already answered this survey".into())));
        let mut state = answering("Sam Smith");
        state.apply(Action::Submit, &backend);
        state.poll(&backend);

        assert!(matches!(state.phase, Phase::Answering { .. }));
        assert_eq!(state.error.as_deref(), Some("You already answered this survey"));
        state.apply(Action::DismissError, &backend);
        assert!(state.error.is_none());
    }

    #[test]
    fn submit_is_ignored_while_busy() {
        let backend = FakeBackend::new(None);
        let mut state = answering("Sam Smith");
        state.apply(Action::Submit, &backend);
        state.apply(Action::Submit, &backend);
        state.poll(&backend);
        assert_eq!(backend.submissions.borrow().len(), 1);
        assert!(state.is_busy());
    }

    #[test]
    fn submit_without_a_full_name_shows_an_error() {
        // E.g. a state restored from before the name had two parts.
        let backend = FakeBackend::new(None);
        let mut state = answering("Sam Smith");
        state.last_name.clear();
        state.apply(Action::Submit, &backend);
        assert!(state.error.is_some());
        assert!(backend.submissions.borrow().is_empty());
    }

    #[test]
    fn choosing_another_survey_returns_to_start_and_keeps_the_offered_surveys() {
        let backend = FakeBackend::new(None);
        let mut state = unlocked("Sam Smith", &backend);
        state.phase = Phase::Done {
            survey: sample(SURVEY_ID),
        };
        state.results = Some(Results::new());
        state.apply(Action::ChooseAnotherSurvey, &backend);
        assert!(matches!(state.phase, Phase::Start));
        assert!(state.results.is_none());
        assert_eq!((state.first_name.as_str(), state.last_name.as_str()), ("Sam", "Smith"));
        assert_eq!(ids(state.open_surveys()), Some(vec![SURVEY_ID, COURSE_ID]));
    }

    #[test]
    fn a_restart_drops_the_questions_but_keeps_the_results() {
        // The pass phrase that submits the answers is not persisted.
        let restored = answering("Sam Smith").restored();
        assert!(matches!(restored.phase, Phase::Start));

        let done = State {
            phase: Phase::Done {
                survey: sample(SURVEY_ID),
            },
            ..State::default()
        };
        assert!(matches!(done.restored().phase, Phase::Done { .. }));

        // Seeing my own answers of a private survey takes the pass phrase.
        let private = State {
            phase: Phase::Done {
                survey: sample(COURSE_ID),
            },
            ..State::default()
        };
        assert!(matches!(private.restored().phase, Phase::Start));
    }

    /// The state of `name` answering the Starship survey with year 2040 for
    /// its first question, closed and opened again (through what is persisted).
    fn reopened_after_answering_2040(name: &str) -> State {
        let mut state = answering(name);
        let Phase::Answering { answers, .. } = &mut state.phase else {
            panic!("not answering")
        };
        let Answer::PredictionDate { year, .. } = &mut answers[0] else {
            panic!("not a date")
        };
        *year = 2040;
        let json = serde_json::to_string(&state).unwrap();
        serde_json::from_str::<State>(&json).unwrap().restored()
    }

    /// The year the first question of the survey being answered has.
    fn first_year(state: &State) -> u16 {
        let Phase::Answering { answers, .. } = &state.phase else {
            panic!("not answering")
        };
        let Answer::PredictionDate { year, .. } = &answers[0] else {
            panic!("not a date")
        };
        *year
    }

    /// Types the pass phrase again, and opens the Starship survey.
    fn reopen_starship(state: &mut State, backend: &FakeBackend) {
        state.pass_phrase = PASS_PHRASE.into();
        state.apply(Action::SubmitPassPhrase, backend);
        state.poll(backend);
        start(state, SURVEY_ID, backend);
    }

    #[test]
    fn the_answers_typed_before_a_restart_are_back_when_the_survey_is_opened_again() {
        let backend = FakeBackend::new(None);
        let mut state = reopened_after_answering_2040("Sam Smith");
        assert!(matches!(state.phase, Phase::Start));
        assert!(!state.drafts.is_empty());

        // The pass phrase is typed again, as it is never persisted.
        reopen_starship(&mut state, &backend);
        assert_eq!(first_year(&state), 2040);
        assert!(state.drafts.is_empty(), "the draft is in the questions again");
    }

    #[test]
    fn a_draft_survives_restarts_until_the_survey_is_opened() {
        let state = reopened_after_answering_2040("Sam Smith");
        let json = serde_json::to_string(&state).unwrap();
        let again: State = serde_json::from_str(&json).unwrap();
        assert_eq!(again.restored().drafts, state.drafts);
    }

    #[test]
    fn a_draft_is_only_for_the_name_and_the_survey_it_was_typed_for() {
        let backend = FakeBackend::new(None);
        let mut other_name = reopened_after_answering_2040("Sam Smith");
        other_name.first_name = "Ann".into();
        reopen_starship(&mut other_name, &backend);
        assert_ne!(first_year(&other_name), 2040);

        // A survey that asks other things since: its draft does not fit.
        let mut changed = reopened_after_answering_2040("Sam Smith");
        changed.drafts.get_mut(&SURVEY_ID).unwrap().answers.pop();
        reopen_starship(&mut changed, &backend);
        assert_ne!(first_year(&changed), 2040);
        assert!(changed.drafts.is_empty(), "a draft that does not fit is dropped");
    }

    #[test]
    fn going_back_from_the_questions_does_not_keep_the_answers() {
        let backend = FakeBackend::new(None);
        let mut state = answering("Sam Smith");
        state.apply(Action::OtherSurvey, &backend);
        assert!(state.drafts.is_empty());
    }

    #[test]
    fn submitting_needs_every_required_question_answered() {
        let backend = FakeBackend::new(None);
        let mut state = unlocked("Sam Smith", &backend);
        assert!(!state.can_submit(), "no questions yet");

        start(&mut state, COURSE_ID, &backend);
        assert!(!state.can_submit(), "the course has blank answers");
        let Phase::Answering { survey, answers } = &mut state.phase else {
            panic!("not answering")
        };
        for (question, answer) in survey.questions.iter().zip(answers.iter_mut()) {
            *answer = match question.kind {
                AnswerKind::Poll => Answer::Poll(question.possible_answers[0].clone()),
                _ => Answer::Text("An answer".into()),
            };
        }
        assert!(state.can_submit());
    }

    #[test]
    fn the_starship_survey_can_be_submitted_as_it_is() {
        let mut state = answering("Sam Smith");
        assert!(state.can_submit());
        state.last_name.clear();
        assert!(!state.can_submit(), "the name is needed too");
    }

    #[test]
    fn persisting_keeps_the_phase_but_never_the_pass_phrase() {
        let state = answering("Sam Smith");
        let json = serde_json::to_string(&state).unwrap();
        assert!(!json.contains(PASS_PHRASE));
        let restored: State = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.survey(), state.survey());
        assert_eq!(restored.pass_phrase, "");
        assert_eq!(ids(restored.open_surveys()), None);
    }

    #[test]
    fn state_persisted_with_the_old_single_name_still_restores() {
        use serde::de::value::{Error, MapDeserializer};

        let old = MapDeserializer::<_, Error>::new([("user_name", "Sam Smith")].into_iter());
        let restored = State::deserialize(old).unwrap();
        assert!(restored.first_name.is_empty() && restored.last_name.is_empty());
        assert!(matches!(restored.phase, Phase::Start));
        assert_eq!(ids(restored.open_surveys()), None);
    }

    #[test]
    fn name_is_checked_once_typing_pauses() {
        let backend = FakeBackend::new(None);
        let mut state = typing("Sam Smith");

        let wait = state.check_name(&backend, 10.0);
        assert_eq!(wait, Some(NAME_CHECK_DELAY));
        assert!(backend.name_requests.borrow().is_empty());

        // Still typing: the name changes, the delay starts over.
        state.last_name.push('!');
        assert!(state.check_name(&backend, 10.0 + NAME_CHECK_DELAY / 2.0).is_some());
        assert!(backend.name_requests.borrow().is_empty());

        // Typing paused.
        assert_eq!(state.check_name(&backend, 10.0 + NAME_CHECK_DELAY * 2.0), None);
        assert_eq!(*backend.name_requests.borrow(), ["Sam Smith!"]);
    }

    #[test]
    fn unchanged_name_is_not_asked_again() {
        // Moving the cursor or clicking around does not change the name.
        let backend = FakeBackend::new(None);
        let mut state = typing(" Sam  Smith ");
        state.check_name(&backend, 0.0);
        for frame in 1..=20 {
            state.check_name(&backend, f64::from(frame));
        }
        assert_eq!(*backend.name_requests.borrow(), ["Sam Smith"]);
    }

    #[test]
    fn warns_while_the_name_is_bound_to_another_device() {
        let backend = FakeBackend::new(None).with_elsewhere(true);
        let mut state = typing("Sam Smith");
        assert!(state.name_warning().is_none());

        state.check_name(&backend, 0.0);
        state.check_name(&backend, 1.0); // asks
        assert!(state.name_warning().is_none(), "no answer yet");
        state.check_name(&backend, 1.1); // answer in
        assert!(
            state
                .name_warning()
                .is_some_and(|warning| warning.starts_with("For security reasons"))
        );

        state.last_name = "Smith2".into();
        assert!(state.name_warning().is_none());
        state.last_name = " Smith ".into();
        assert!(state.name_warning().is_some());
    }

    #[test]
    fn no_warning_for_a_new_name() {
        let backend = FakeBackend::new(None).with_elsewhere(false);
        let state = known("Sam Smith", &backend);
        assert!(state.name_warning().is_none());
        assert!(state.error.is_none());
    }

    #[test]
    fn failed_lookup_shows_its_error_once() {
        let backend = FakeBackend::new(None).with_name_answer(Some(Err("Cannot reach the server".into())));
        let mut state = known("Sam Smith", &backend);
        assert_eq!(state.error.as_deref(), Some("Cannot reach the server"));
        assert!(state.name_warning().is_none());

        // Not asked again every frame while the name stays the same, and the
        // dismissed error does not come back.
        state.apply(Action::DismissError, &backend);
        for frame in 2..10 {
            state.check_name(&backend, f64::from(frame));
        }
        assert_eq!(backend.name_requests.borrow().len(), 1);
        assert!(state.error.is_none());

        // A new name is asked about.
        state.last_name = "Jones".into();
        look_up(&mut state, &backend, 20.0);
        assert_eq!(*backend.name_requests.borrow(), ["Sam Smith", "Sam Jones"]);
    }

    #[test]
    fn invalid_names_are_not_asked() {
        let backend = FakeBackend::new(None);
        for name in ["  ", "Sam", "Smith "] {
            let mut state = typing(name);
            state.check_name(&backend, 0.0);
            assert_eq!(state.check_name(&backend, 5.0), None);
        }
        let mut state = typing(&format!("{} b", "x".repeat(prono_api::MAX_USER_NAME_LEN)));
        state.check_name(&backend, 6.0);
        assert_eq!(state.check_name(&backend, 11.0), None);
        assert!(backend.name_requests.borrow().is_empty());
    }

    #[test]
    fn answer_of_an_older_name_is_dropped() {
        let backend = FakeBackend::new(None).with_name_answer(None);
        let mut state = typing("Sam Smith");
        state.check_name(&backend, 0.0);
        state.check_name(&backend, 1.0); // asks about "Sam Smith", never answered
        state.first_name = "Tom".into();
        state.check_name(&backend, 2.0);
        state.check_name(&backend, 3.0); // asks about "Tom Smith"
        assert_eq!(*backend.name_requests.borrow(), ["Sam Smith", "Tom Smith"]);
    }

    #[test]
    fn name_is_only_checked_on_the_start_screen() {
        let backend = FakeBackend::new(None);
        let mut state = answering("Sam Smith");
        state.check_name(&backend, 0.0);
        assert_eq!(state.check_name(&backend, 5.0), None);
        assert!(backend.name_requests.borrow().is_empty());
    }

    #[test]
    fn submitting_keeps_the_name_free_on_this_device_and_the_survey_list() {
        let backend = FakeBackend::new(Some(Ok(())));
        let mut state = unlocked("Sam Smith", &backend);
        assert!(state.name_warning().is_none());
        start(&mut state, SURVEY_ID, &backend);
        state.apply(Action::Submit, &backend);
        state.poll(&backend); // submitted
        state.apply(Action::ChooseAnotherSurvey, &backend);

        // No flicker: the list stays, no new request is needed.
        assert_eq!(ids(state.open_surveys()), Some(vec![SURVEY_ID, COURSE_ID]));
        assert_eq!(backend.open_requests.borrow().len(), 1);
        assert!(state.name_warning().is_none(), "the name is bound to this device");
        state.check_name(&backend, 5.0);
        assert_eq!(backend.name_requests.borrow().len(), 1);
    }

    #[test]
    fn the_submission_carries_the_submitted_pass_phrase_not_the_typed_one() {
        let backend = FakeBackend::new(None);
        let mut state = unlocked("Sam Smith", &backend);
        start(&mut state, SURVEY_ID, &backend);
        state.pass_phrase = "changed meanwhile".into();
        state.apply(Action::Submit, &backend);
        assert_eq!(
            backend.submissions.borrow()[0].pass_phrase.as_deref(),
            Some(PASS_PHRASE)
        );
    }

    fn date(month: u8, year: u16) -> Answer {
        Answer::PredictionDate { day: None, month, year }
    }

    /// Everyone's results where `user` predicted `month`/`year` everywhere.
    fn results_of(user: &str, month: u8, year: u16) -> Results {
        sample(SURVEY_ID)
            .questions
            .iter()
            .map(|question| {
                let answer = UserAnswer {
                    user: user.into(),
                    answer: date(month, year),
                };
                (question.id, vec![answer])
            })
            .collect()
    }

    fn answers_of(state: &State) -> &[Answer] {
        match &state.phase {
            Phase::Answering { answers, .. } => answers,
            _ => panic!("not answering"),
        }
    }

    fn started(user: &str, backend: &FakeBackend) -> State {
        let mut state = unlocked(user, backend);
        start(&mut state, SURVEY_ID, backend);
        state
    }

    fn blank(state: &State) -> bool {
        answers_of(state) == sample(SURVEY_ID).empty_answers()
    }

    #[test]
    fn earlier_answers_lead_to_the_results() {
        let results = results_of("Sam Smith", 4, 2033);
        let backend = FakeBackend::new(None).with_results(Some(Ok(results.clone())));
        let mut state = started(" Sam  Smith ", &backend);
        assert!(blank(&state), "the questions show until the lookup is in");

        state.poll(&backend);
        assert!(matches!(&state.phase, Phase::Done { survey } if survey.id == SURVEY_ID));
        assert_eq!(state.results, Some(results));
        assert!(!state.is_busy(), "the results are already there");
        assert!(state.error.is_none());
    }

    #[test]
    fn earlier_answers_win_over_what_was_typed_meanwhile() {
        let backend = FakeBackend::new(None).with_results(Some(Ok(results_of("Sam Smith", 4, 2033))));
        let mut state = started("Sam Smith", &backend);
        if let Phase::Answering { answers, .. } = &mut state.phase {
            answers[0] = date(1, 2099);
        }
        state.poll(&backend);
        assert!(matches!(state.phase, Phase::Done { .. }));
    }

    #[test]
    fn answers_of_other_names_do_not_lead_to_the_results() {
        let backend = FakeBackend::new(None).with_results(Some(Ok(results_of("Bob Brown", 4, 2033))));
        let mut state = started("Sam Smith", &backend);
        state.poll(&backend);
        assert!(blank(&state));
    }

    #[test]
    fn lookup_waits_for_the_answer_and_happens_once() {
        let backend = FakeBackend::new(None).with_results(None);
        let mut state = started("Sam Smith", &backend);
        state.poll(&backend);
        state.poll(&backend);
        assert_eq!(backend.results_requests.get(), 1);
        assert!(blank(&state));
    }

    #[test]
    fn failed_lookup_is_ignored() {
        let backend = FakeBackend::new(None).with_results(Some(Err("Cannot reach the server".into())));
        let mut state = started("Sam Smith", &backend);
        state.poll(&backend);
        assert!(blank(&state));
        assert!(state.error.is_none());
    }

    #[test]
    fn lookup_does_not_outlive_the_questions() {
        let backend = FakeBackend::new(None).with_results(Some(Ok(results_of("Sam Smith", 4, 2033))));
        let mut state = started("Sam Smith", &backend);
        state.apply(Action::OtherSurvey, &backend);
        state.poll(&backend);
        assert!(matches!(state.phase, Phase::Start));
        start(&mut state, SURVEY_ID, &backend);
        state.apply(Action::ChooseAnotherSurvey, &backend);
        state.poll(&backend);
        assert!(matches!(state.phase, Phase::Start));
    }

    #[test]
    fn changing_the_name_goes_back_to_the_start() {
        let backend = FakeBackend::new(Some(Err(
            "For security reasons, this name can only fill in surveys on the device it first answered from".into(),
        )));
        let mut state = answering("Sam Smith");
        state.apply(Action::Submit, &backend);
        state.poll(&backend);
        assert!(state.error.is_some());

        state.apply(Action::OtherSurvey, &backend);
        assert!(matches!(state.phase, Phase::Start));
        assert!(state.error.is_none());
        assert_eq!((state.first_name.as_str(), state.last_name.as_str()), ("Sam", "Smith"));
        assert!(state.open_surveys().is_some(), "no need to enter the pass phrase again");
    }

    #[test]
    fn changing_the_name_is_ignored_while_submitting() {
        let backend = FakeBackend::new(None);
        let mut state = answering("Sam Smith");
        state.apply(Action::Submit, &backend);
        state.apply(Action::OtherSurvey, &backend);
        assert!(matches!(state.phase, Phase::Answering { .. }));
        assert!(state.is_busy());
    }

    /// The Starship survey, but scored.
    fn scored_survey() -> Survey {
        let mut survey = sample(SURVEY_ID);
        survey.scored = true;
        survey
    }

    fn done_with(survey: Survey) -> State {
        State {
            phase: Phase::Done { survey },
            ..State::default()
        }
    }

    fn score(user: &str, points: usize) -> Score {
        Score {
            user: user.into(),
            points,
        }
    }

    #[test]
    fn a_scored_survey_fetches_the_scores_after_the_results() {
        let ranking = vec![score("Ann", 2), score("Bob", 1)];
        let backend = FakeBackend::new(None).with_scores(Some(Ok(ranking.clone())));
        let mut state = done_with(scored_survey());

        state.poll(&backend); // results requested
        assert_eq!(backend.scores_requests.get(), 0, "the results come first");
        state.poll(&backend); // results in, scores requested
        assert!(state.results.is_some() && state.scores.is_none());
        assert_eq!(backend.scores_requests.get(), 1);
        state.poll(&backend); // scores in
        assert_eq!(state.scores, Some(ranking));
        state.poll(&backend); // correct answers in
        assert!(!state.is_busy());

        state.poll(&backend);
        assert_eq!((backend.results_requests.get(), backend.scores_requests.get()), (1, 1));
    }

    #[test]
    fn a_scored_survey_with_private_results_only_asks_for_the_own_score() {
        let own = vec![score("Sam Smith", 1)];
        let backend = FakeBackend::new(None).with_scores(Some(Ok(own.clone())));
        let mut state = unlocked("Sam Smith", &backend);
        let mut survey = scored_survey();
        survey.private_results = true;
        state.phase = Phase::Done { survey };
        for _ in 0..4 {
            state.poll(&backend);
        }

        let sam = Entry {
            user: "Sam Smith".into(),
            pass_phrase: Some(PASS_PHRASE.into()),
        };
        assert_eq!(*backend.own_scores_requests.borrow(), [(SURVEY_ID, sam)]);
        assert_eq!(backend.scores_requests.get(), 0, "never everybody's scores");
        assert_eq!(state.scores, Some(own));
    }

    #[test]
    fn a_survey_without_scores_never_asks_for_them() {
        let backend = FakeBackend::new(None);
        let mut state = done_with(sample(SURVEY_ID));
        for _ in 0..4 {
            state.poll(&backend);
        }
        assert!(state.results.is_some());
        assert_eq!(backend.scores_requests.get(), 0);
        assert_eq!(state.scores, None);
    }

    #[test]
    fn failed_scores_are_reported_and_not_retried_until_dismissed() {
        let backend = FakeBackend::new(None).with_scores(Some(Err("Cannot reach the server".into())));
        let mut state = done_with(scored_survey());
        for _ in 0..3 {
            state.poll(&backend);
        }
        assert_eq!(state.error.as_deref(), Some("Cannot reach the server"));
        state.poll(&backend);
        assert_eq!(backend.scores_requests.get(), 1);

        state.apply(Action::DismissError, &backend);
        state.poll(&backend);
        assert_eq!(backend.scores_requests.get(), 2);
    }

    #[test]
    fn submitting_a_scored_survey_forgets_old_scores_and_going_back_clears_them() {
        let backend = FakeBackend::new(Some(Ok(())));
        let mut state = unlocked("Sam Smith", &backend);
        start(&mut state, SURVEY_ID, &backend);
        if let Phase::Answering { survey, .. } = &mut state.phase {
            survey.scored = true;
        }
        state.scores = Some(vec![score("Old", 1)]);
        state.apply(Action::Submit, &backend);
        state.poll(&backend);
        assert_eq!(state.scores, None);

        state.scores = Some(vec![score("Ann", 1)]);
        state.apply(Action::ChooseAnotherSurvey, &backend);
        assert_eq!(state.scores, None);
    }

    #[test]
    fn a_scored_survey_fetches_the_correct_answers_after_the_scores() {
        let survey = scored_survey();
        let correct = CorrectAnswers::from([(survey.questions[0].id, Answer::Poll("Right".into()))]);
        let backend = FakeBackend::new(None).with_correct_answers(Some(Ok(correct.clone())));
        let mut state = done_with(survey);
        state.pass_phrase = "open sesame".into();
        state.first_name = "Sam".into();
        state.last_name = "Smith".into();

        state.poll(&backend); // results requested
        state.poll(&backend); // results in, scores requested
        state.poll(&backend); // scores in, correct answers requested
        assert!(backend.correct_requests.borrow().len() == 1 && state.correct_answers.is_none());
        state.poll(&backend); // correct answers in
        assert_eq!(state.correct_answers, Some(correct));
        assert!(!state.is_busy());

        state.poll(&backend);
        assert_eq!(backend.correct_requests.borrow().len(), 1);
        let (survey_id, entry) = backend.correct_requests.borrow()[0].clone();
        assert_eq!((survey_id, entry.user.as_str()), (SURVEY_ID, "Sam Smith"));
    }

    #[test]
    fn a_survey_that_is_not_scored_never_asks_for_correct_answers() {
        let backend = FakeBackend::new(None);
        let mut state = done_with(sample(SURVEY_ID));
        for _ in 0..4 {
            state.poll(&backend);
        }
        assert!(backend.correct_requests.borrow().is_empty());
        assert_eq!(state.correct_answers, None);
    }

    #[test]
    fn failed_correct_answers_are_reported_and_not_retried_until_dismissed() {
        let backend = FakeBackend::new(None).with_correct_answers(Some(Err("Cannot reach the server".into())));
        let mut state = done_with(scored_survey());
        for _ in 0..4 {
            state.poll(&backend);
        }
        assert_eq!(state.error.as_deref(), Some("Cannot reach the server"));
        state.poll(&backend);
        assert_eq!(backend.correct_requests.borrow().len(), 1);

        state.apply(Action::DismissError, &backend);
        state.poll(&backend);
        assert_eq!(backend.correct_requests.borrow().len(), 2);
    }

    #[test]
    fn the_correct_answers_are_forgotten_when_going_back() {
        let backend = FakeBackend::new(None);
        let mut state = done_with(scored_survey());
        state.correct_answers = Some(CorrectAnswers::new());
        state.apply(Action::ChooseAnotherSurvey, &backend);
        assert_eq!(state.correct_answers, None);
    }

    #[test]
    fn unanswered_results_scores_and_correct_answers_are_awaited_once() {
        let backend = FakeBackend::new(None)
            .with_results(None)
            .with_scores(None)
            .with_correct_answers(None);
        for (stage, results, scores) in [(0, false, false), (1, true, false), (2, true, true)] {
            let mut state = done_with(scored_survey());
            state.results = results.then(Results::new);
            state.scores = scores.then(Vec::new);
            for _ in 0..3 {
                state.poll(&backend);
            }
            assert!(state.is_busy());
            let asked = (
                backend.results_requests.get(),
                backend.scores_requests.get(),
                backend.correct_requests.borrow().len(),
            );
            let expected = [(1, 0, 0), (1, 1, 0), (1, 1, 1)][stage];
            assert_eq!(asked, expected);
        }
    }

    #[test]
    fn only_a_survey_being_answered_or_shown_is_current() {
        assert_eq!(State::default().survey(), None);
        assert_eq!(done_with(sample(SURVEY_ID)).survey(), Some(&sample(SURVEY_ID)));
    }

    #[test]
    fn a_submission_that_lands_after_leaving_the_survey_changes_nothing() {
        let mut state = State {
            request: Some(Request::Submit(Pending::ready(Ok(())))),
            ..State::default()
        };
        state.poll(&FakeBackend::new(None));
        assert!(matches!(state.phase, Phase::Start));
        assert!(state.request.is_none());
    }
}
