//! Server-side core of Prono: the use cases (uploading surveys, submitting
//! answers, results and scores), the repository they run against, and the
//! database configuration.

mod config;
mod error;
mod memory;
mod mysql;
mod repo;
mod service;

pub use config::{DbConfig, SmtpConfig, SmtpTls};
pub use error::{Error, Result};
pub use memory::MemoryRepo;
pub use mysql::MysqlRepo;
pub use repo::{ListedName, Repo};
pub use service::{
    allow_user, bound_elsewhere, clear_answers, correct_answers, enter, open_surveys, own_results, own_scores, results,
    scores, set_email, submit, survey, surveys, upload_survey, visible_results, visible_scores,
};
