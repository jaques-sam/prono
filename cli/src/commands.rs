//! What the administrator can ask for, as typed on the command line or
//! picked in the interactive menu (see [`crate::menu`]).

use std::path::PathBuf;

use clap::Subcommand;

#[derive(Debug, PartialEq, Eq, Subcommand)]
pub enum Commands {
    /// Manage surveys
    Surveys {
        #[command(subcommand)]
        action: SurveyAction,
    },
    /// Manage users
    Users {
        #[command(subcommand)]
        action: UserAction,
    },
}

#[derive(Debug, PartialEq, Eq, Subcommand)]
pub enum SurveyAction {
    /// Show all surveys
    List,
    /// Upload a survey definition (JSON, see `api/src/definition.rs`), replacing the survey with
    /// the same id
    Upload {
        /// The definition file
        file: PathBuf,
    },
    /// Show who got how many answers right in a scored survey
    Scores { survey_id: u64 },
    /// Set the pass phrase of a survey, which is the only way to see and answer it. Surveys that
    /// share a pass phrase are all shown to whoever enters it
    PassPhrase { survey_id: u64, pass_phrase: String },
    /// Manage the name list of a survey that has `"name_list": true`: besides the pass phrase,
    /// only the names on it may answer that survey
    Names {
        #[command(subcommand)]
        action: NameAction,
    },
    /// Show the answers to a survey: a table of all participants, or those of one
    Answers {
        survey_id: u64,
        /// Only show the answers of this participant
        #[arg(long)]
        user: Option<String>,
    },
    /// Delete the answers of one participant to a survey, so they can fill it in again. The
    /// participant, their device and their answers to other surveys stay
    ClearAnswers {
        survey_id: u64,
        /// The participant, as "First Last"
        name: String,
    },
}

#[derive(Debug, PartialEq, Eq, Subcommand)]
pub enum NameAction {
    /// Put a participant on the name list of a survey, which gives them a personal pass phrase
    Allow {
        survey_id: u64,
        first_name: String,
        last_name: String,
        /// Their e-mail address, where an invitation can be sent
        #[arg(long)]
        email: Option<String>,
    },
    /// Set the e-mail address of a participant on the name list of a survey; without one, remove it
    Email {
        survey_id: u64,
        first_name: String,
        last_name: String,
        email: Option<String>,
    },
    /// E-mail an invitation, with the link and the pass phrase, to the names on the list of a survey
    /// that have an e-mail address but no invitation yet; or to one name, again if it had one
    Invite {
        survey_id: u64,
        #[arg(requires = "last_name")]
        first_name: Option<String>,
        last_name: Option<String>,
    },
    /// Put everybody on the name list of one survey on that of another (with their e-mail
    /// addresses, not their invitations); names already there stay as they are
    Copy {
        /// The survey whose list is copied
        from_survey_id: u64,
        /// The survey whose list gets the names
        survey_id: u64,
    },
    /// Take a participant off the name list of a survey
    Disallow {
        survey_id: u64,
        first_name: String,
        last_name: String,
    },
    /// Show the name list of a survey
    Show { survey_id: u64 },
}

#[derive(Debug, PartialEq, Eq, Subcommand)]
pub enum UserAction {
    /// Show all users
    Show,
    /// Take a user off their device, so they can fill in surveys from whatever device next
    ResetDevice {
        /// Username to reset
        name: String,
    },
    /// Rename a user, keeping their device and answers
    Rename {
        /// Username to rename
        name: String,
        /// The new username, as "First Last"
        new_name: String,
    },
    /// Delete a user and all their answers
    Delete {
        /// Username to delete
        name: String,
    },
}
