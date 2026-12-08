mod admin;
mod commands;
mod mail;
mod menu;
mod terminal;

use std::io::IsTerminal as _;
use std::process::ExitCode;

use clap::Parser;
use commands::Commands;
use prono::{DbConfig, MysqlRepo, SmtpConfig};

#[derive(Debug, Parser)]
#[command(
    name = "prono-cli",
    about = "Prono administration. Without a command it opens an interactive menu."
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,
}

#[tokio::main]
async fn main() -> ExitCode {
    env_logger::init();
    let cli = Cli::parse();
    match run(cli).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}

async fn run(cli: Cli) -> Result<(), String> {
    if cli.command.is_none() && !std::io::stdin().is_terminal() {
        return Err("no command given, and there is no terminal for the interactive menu (see --help)".into());
    }
    let config = DbConfig::load()?;
    let repo = MysqlRepo::connect(&config).await.map_err(|e| e.to_string())?;
    // Only needed to send invitations: a missing setting is told then.
    let mailer = mail::SmtpMailer::new(SmtpConfig::load());

    match cli.command {
        Some(command) => println!("{}", admin::run(&repo, &mailer, command).await?),
        None => menu::run(&repo, &mailer, &mut terminal::Terminal).await,
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use commands::{NameAction, SurveyAction, UserAction};

    use super::*;

    fn parse(args: &[&str]) -> Result<Option<Commands>, clap::Error> {
        Cli::try_parse_from(std::iter::once("prono-cli").chain(args.iter().copied())).map(|cli| cli.command)
    }

    #[test]
    fn no_command_means_the_interactive_menu() {
        assert_eq!(parse(&[]).unwrap(), None);
    }

    #[test]
    fn parse_users() {
        assert_eq!(
            parse(&["users", "show"]).unwrap(),
            Some(Commands::Users {
                action: UserAction::Show
            })
        );
        assert_eq!(
            parse(&["users", "delete", "alice"]).unwrap(),
            Some(Commands::Users {
                action: UserAction::Delete { name: "alice".into() }
            })
        );
        assert!(parse(&["users", "delete"]).is_err());
        assert_eq!(
            parse(&["users", "reset-device", "alice"]).unwrap(),
            Some(Commands::Users {
                action: UserAction::ResetDevice { name: "alice".into() }
            })
        );
        assert!(parse(&["users", "reset-device"]).is_err());
        assert_eq!(
            parse(&["users", "rename", "alice", "Alice Adams"]).unwrap(),
            Some(Commands::Users {
                action: UserAction::Rename {
                    name: "alice".into(),
                    new_name: "Alice Adams".into()
                }
            })
        );
        assert!(parse(&["users", "rename", "alice"]).is_err());
    }

    #[test]
    fn parse_clear_answers() {
        assert_eq!(
            parse(&["surveys", "clear-answers", "3", "Ann Lee"]).unwrap(),
            Some(Commands::Surveys {
                action: SurveyAction::ClearAnswers {
                    survey_id: 3,
                    name: "Ann Lee".into()
                }
            })
        );
        assert!(parse(&["surveys", "clear-answers", "3"]).is_err());
    }

    #[test]
    fn parse_survey_pass_phrase() {
        assert_eq!(
            parse(&["surveys", "pass-phrase", "3", "open sesame"]).unwrap(),
            Some(Commands::Surveys {
                action: SurveyAction::PassPhrase {
                    survey_id: 3,
                    pass_phrase: "open sesame".into()
                }
            })
        );
        assert!(parse(&["surveys", "pass-phrase", "3"]).is_err());
        assert!(parse(&["surveys", "pass-phrase", "x", "open sesame"]).is_err());
    }

    #[test]
    fn the_access_commands_are_gone() {
        for command in ["allow", "disallow", "show", "pass-phrase"] {
            assert!(
                parse(&["access", command, "2", "Ada", "Lovelace"]).is_err(),
                "{command}"
            );
        }
    }

    #[test]
    fn parse_email_addresses_of_names() {
        let names = |action| {
            Some(Commands::Surveys {
                action: SurveyAction::Names { action },
            })
        };
        assert_eq!(
            parse(&[
                "surveys",
                "names",
                "allow",
                "2",
                "Ada",
                "Lovelace",
                "--email",
                "ada@example.org"
            ])
            .unwrap(),
            names(NameAction::Allow {
                survey_id: 2,
                first_name: "Ada".into(),
                last_name: "Lovelace".into(),
                email: Some("ada@example.org".into()),
            })
        );
        for (args, email) in [
            (&["ada@example.org"][..], Some("ada@example.org".to_string())),
            (&[][..], None),
        ] {
            let command = ["surveys", "names", "email", "2", "Ada", "Lovelace"].iter().chain(args);
            assert_eq!(
                parse(&command.copied().collect::<Vec<_>>()).unwrap(),
                names(NameAction::Email {
                    survey_id: 2,
                    first_name: "Ada".into(),
                    last_name: "Lovelace".into(),
                    email,
                })
            );
        }
    }

    #[test]
    fn parse_invitations_to_everybody_or_one_name() {
        let invite = |first_name: Option<&str>, last_name: Option<&str>| {
            Some(Commands::Surveys {
                action: SurveyAction::Names {
                    action: NameAction::Invite {
                        survey_id: 6,
                        first_name: first_name.map(Into::into),
                        last_name: last_name.map(Into::into),
                    },
                },
            })
        };
        assert_eq!(parse(&["surveys", "names", "invite", "6"]).unwrap(), invite(None, None));
        assert_eq!(
            parse(&["surveys", "names", "invite", "6", "Ada", "Lovelace"]).unwrap(),
            invite(Some("Ada"), Some("Lovelace"))
        );
        // A first name alone is no name.
        assert!(parse(&["surveys", "names", "invite", "6", "Ada"]).is_err());
    }

    #[test]
    fn parse_copying_a_name_list() {
        assert_eq!(
            parse(&["surveys", "names", "copy", "2", "6"]).unwrap(),
            Some(Commands::Surveys {
                action: SurveyAction::Names {
                    action: NameAction::Copy {
                        from_survey_id: 2,
                        survey_id: 6,
                    }
                }
            })
        );
        assert!(parse(&["surveys", "names", "copy", "2"]).is_err());
    }

    #[test]
    fn parse_surveys() {
        assert_eq!(
            parse(&["surveys", "list"]).unwrap(),
            Some(Commands::Surveys {
                action: SurveyAction::List
            })
        );
        assert_eq!(
            parse(&["surveys", "upload", "a/b.json"]).unwrap(),
            Some(Commands::Surveys {
                action: SurveyAction::Upload {
                    file: "a/b.json".into()
                }
            })
        );
        assert_eq!(
            parse(&["surveys", "scores", "3"]).unwrap(),
            Some(Commands::Surveys {
                action: SurveyAction::Scores { survey_id: 3 }
            })
        );
        assert_eq!(
            parse(&["surveys", "answers", "3"]).unwrap(),
            Some(Commands::Surveys {
                action: SurveyAction::Answers {
                    survey_id: 3,
                    user: None
                }
            })
        );
        assert_eq!(
            parse(&["surveys", "answers", "3", "--user", "Ada Lovelace"]).unwrap(),
            Some(Commands::Surveys {
                action: SurveyAction::Answers {
                    survey_id: 3,
                    user: Some("Ada Lovelace".into())
                }
            })
        );
        assert!(parse(&["surveys", "upload"]).is_err());
    }
}
