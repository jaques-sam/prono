# Prono-cli

- [Prono-cli](#prono-cli)
  - [Summary](#summary)
  - [How it connects](#how-it-connects)
  - [Build \& Run](#build--run)


## Summary

The cli app is meant for the administrator only.

Run without a command it opens an interactive menu (arrows and enter to choose, Esc to go back), for everything below.
With a command it does just that, for scripts.

It has the following functionality:

- surveys (stored in table `Survey`, the backend and the apps get them from there):
  - `surveys list`
  - `surveys upload <file>`: upload a survey definition, see [Adding a questionnaire](../README.md#adding-a-questionnaire);
    it replaces the survey with the same id
  - `surveys pass-phrase <survey id> <phrase>`: the pass phrase that opens a survey, stored in `SurveyPassPhrase`
    (the survey stays closed until it is set; surveys with the same pass phrase are shown together)
  - `surveys names allow|disallow <survey id> <first name> <last name>` and `surveys names show <survey id>`: the
    name list of a survey with `"name_list": true`, stored in `SurveyAllowedUser`; besides the pass phrase, only those
    names (compared ignoring case) may answer it. Every name gets a personal pass phrase when it is put on the list
    (listing it again keeps it, or gives one to a name listed before there were any); a survey with
    `"personal_pass_phrases": true` is opened with it instead of the shared pass phrase, and `allow` and `show` tell it
  - `surveys names allow ... --email <address>` and `surveys names email <survey id> <first name> <last name>
    [<address>]`: the e-mail address of a name on a list, where an invitation can be sent (without an address,
    `email` removes it); `show` lists them, with whether and when they were invited
  - `surveys names copy <from survey id> <survey id>`: puts everybody on the name list of the first survey on that of
    the second (both need `"name_list": true`), with their e-mail addresses but without their invitations; they get
    a new personal pass phrase, which is told for a survey with `"personal_pass_phrases": true`. Names already on the
    list stay as they are, so it can be repeated
  - `surveys names invite <survey id> [<first name> <last name>]`: e-mails an invitation from
    `noreply@kr8ium.com`, with the link (`https://kr8ium.com/survey/`), the name to enter and the pass phrase (the
    personal one, or else the survey's), to every listed name that has an e-mail address and no invitation yet; or to
    the one name given, also when it had one. When it was sent is stored in `SurveyAllowedUser.invited_at`. Only this
    command (or *Send invitations* in the menu, after confirming) sends e-mail. It needs the `[smtp]` settings below
  - `surveys scores <survey id>`: the ranking of a scored survey
  - `surveys answers <survey id> [--user <name>]`: the answers of all participants, or of one (always all of them,
    also for a survey with `"private_results": true`)
  - `surveys clear-answers <survey id> <name>`: deletes the answers of one participant ("First Last") to that survey,
    so they can fill it in again (*Clear the answers of a participant* in the menu, after confirming). They keep their
    device and their answers to other surveys
- users (stored in `Users`, with their answers in `AnswerResponse`):
  - `users show`
  - `users reset-device <name>`: takes the user off their device (`Users.device_id` becomes `NULL`), keeping their
    answers: they can fill in surveys from whatever device next, and the first device they submit from is theirs again
  - `users rename <name> <new name>`: renames the user ("First Last", not taken by another user, case aside),
    keeping their device and answers (*Rename a user* in the menu, after confirming)
  - `users delete <name>`: the user and all their answers


## How it connects

The CLI does **not** use the backend's REST API. It links the server-side core (`prono`) and talks to the database
itself, over `sqlx`:

```mermaid
flowchart LR
    cli["prono-cli"] -- "prono core + sqlx (MySQL protocol)" --> db[(MariaDB)]
    app["apps"] -- REST --> backend["prono-backend"] -- "prono core + sqlx" --> db
```

- The backend and the CLI share the same code (`prono::upload_survey`, `scores`, the `Repo` trait with `MysqlRepo`),
  so they cannot disagree on the rules. Both only differ in how they are reached: the backend through REST for the
  apps, the CLI through a command line or a menu for the administrator.
- That is also why the CLI needs the database credentials (`secure_config.toml` or `PRONO_DB_*`, see below), and
  a database that is reachable from the machine it runs on: on the NAS itself, over the LAN, or through an SSH tunnel
  (see [Database](../backend/README.md#database)). It does not need the backend to be running.
- The REST API has no administration at all: the apps can only fetch the surveys a pass phrase opens, submit answers
  and read results. Everything in this CLI (uploading surveys, pass phrases, name lists, users) is only possible
  with direct database access.
- Treat `secure_config.toml` as the administrator's key: whoever has it can read and change everything.

## Sending e-mail

Invitations go through the mail server in the `[smtp]` section of the same `secure_config.toml` (only needed to send
them; each setting can be overridden by `PRONO_SMTP_HOST`, `PRONO_SMTP_PORT`, `PRONO_SMTP_USER`, `PRONO_SMTP_PASS`
and `PRONO_SMTP_TLS`):

```toml
[smtp]
host = "mail.samagali.myds.me"  # Synology MailPlus
port = 825
user = "the_mail_user"
pass = "the_mail_password"
# tls = "starttls"              # or "implicit"; by default implicit on port 465, STARTTLS on any other
```

The certificate must match `host`. The account must be allowed to send as `noreply@kr8ium.com`, and kr8ium.com
needs SPF (and preferably DKIM) records for the mail server, or the invitations end up as spam.


## Build & Run

```sh
cargo run --bin prono-cli
```

See help with `cargo run --bin prono-cli -- --help`.

It connects to the database with the same [configuration](../backend/README.md#configuration) as the backend.
