//! Sending e-mail: the invitations to a survey (see `surveys names invite`).

use std::time::Duration;

use lettre::message::Mailbox;
use lettre::message::header::ContentType;
use lettre::transport::smtp::authentication::Credentials;
use lettre::{Message, SmtpTransport, Transport as _};
use prono::{SmtpConfig, SmtpTls};

/// Who every e-mail comes from. Replies are not read.
pub const SENDER: &str = "Prono <noreply@kr8ium.com>";

/// Where the participants open the surveys.
pub const SURVEY_URL: &str = "https://kr8ium.com/survey/";

/// How long to wait for the mail server.
const TIMEOUT: Duration = Duration::from_secs(30);

/// A plain-text e-mail to one person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mail {
    pub to_name: String,
    pub to: String,
    pub subject: String,
    pub body: String,
}

/// Sends e-mail.
pub trait Mailer {
    /// Sends `mail`, or tells why it could not.
    ///
    /// # Errors
    ///
    /// A message for the administrator.
    fn send(&self, mail: &Mail) -> Result<(), String>;
}

/// Sends through the mail server of [`SmtpConfig`].
pub struct SmtpMailer {
    /// Or why there is none: told only when something is to be sent, so
    /// everything else works without a mail server.
    transport: Result<SmtpTransport, String>,
}

impl SmtpMailer {
    #[must_use]
    pub fn new(config: Result<SmtpConfig, String>) -> Self {
        Self {
            transport: config.and_then(|config| transport(&config)),
        }
    }
}

impl Mailer for SmtpMailer {
    fn send(&self, mail: &Mail) -> Result<(), String> {
        let transport = self.transport.as_ref().map_err(Clone::clone)?;
        // Blocking, which is fine for a command line tool that sends a few.
        transport
            .send(&message(mail)?)
            .map(drop)
            .map_err(|err| format!("the mail server did not take it: {err}"))
    }
}

fn transport(config: &SmtpConfig) -> Result<SmtpTransport, String> {
    let builder = match config.tls {
        SmtpTls::Implicit => SmtpTransport::relay(&config.host),
        SmtpTls::StartTls => SmtpTransport::starttls_relay(&config.host),
    }
    .map_err(|err| format!("invalid mail server {}: {err}", config.host))?;
    Ok(builder
        .port(config.port)
        .credentials(Credentials::new(config.user.clone(), config.pass.clone()))
        .timeout(Some(TIMEOUT))
        .build())
}

fn message(mail: &Mail) -> Result<Message, String> {
    let address = mail
        .to
        .parse()
        .map_err(|err| format!("invalid e-mail address {}: {err}", mail.to))?;
    Message::builder()
        .from(SENDER.parse().expect("a valid sender"))
        .to(Mailbox::new(Some(mail.to_name.clone()), address))
        .subject(&mail.subject)
        .header(ContentType::TEXT_PLAIN)
        .body(mail.body.clone())
        .map_err(|err| format!("cannot write the e-mail: {err}"))
}

/// Keeps the mail it is given instead of sending it, for tests.
#[cfg(test)]
#[derive(Default)]
pub struct Outbox {
    pub sent: std::sync::Mutex<Vec<Mail>>,
    /// Refuses mail to this address.
    pub refuse: Option<&'static str>,
}

#[cfg(test)]
impl Outbox {
    pub fn sent(&self) -> Vec<Mail> {
        self.sent.lock().unwrap().clone()
    }
}

#[cfg(test)]
impl Mailer for Outbox {
    fn send(&self, mail: &Mail) -> Result<(), String> {
        if self.refuse == Some(mail.to.as_str()) {
            return Err("refused".into());
        }
        self.sent.lock().unwrap().push(mail.clone());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mail(to: &str) -> Mail {
        Mail {
            to_name: "Ada Lovelace".into(),
            to: to.into(),
            subject: "Invitation: Team day".into(),
            body: "Hello Ada".into(),
        }
    }

    fn config(host: &str, port: u16, tls: SmtpTls) -> SmtpConfig {
        SmtpConfig {
            host: host.into(),
            port,
            user: "noreply".into(),
            pass: "secret".into(),
            tls,
        }
    }

    #[test]
    fn a_mail_comes_from_the_sender_in_plain_text() {
        let text = String::from_utf8(message(&mail("ada@example.org")).unwrap().formatted()).unwrap();
        for header in [
            "From: Prono <noreply@kr8ium.com>",
            "To: \"Ada Lovelace\" <ada@example.org>",
            "Subject: Invitation: Team day",
            "Content-Type: text/plain; charset=utf-8",
        ] {
            assert!(text.contains(header), "{header} in {text}");
        }
        assert!(text.ends_with("Hello Ada"), "{text}");
        assert!(message(&mail("not an address")).is_err());
    }

    #[test]
    fn without_a_mail_server_sending_tells_why() {
        let mailer = SmtpMailer::new(Err("missing e-mail (smtp) setting(s): host".into()));
        assert_eq!(
            mailer.send(&mail("ada@example.org")),
            Err("missing e-mail (smtp) setting(s): host".into())
        );
    }

    #[test]
    fn an_unreachable_mail_server_is_reported() {
        // Nothing listens on port 1.
        for tls in [SmtpTls::Implicit, SmtpTls::StartTls] {
            let mailer = SmtpMailer::new(Ok(config("127.0.0.1", 1, tls)));
            let err = mailer.send(&mail("ada@example.org")).unwrap_err();
            assert!(err.starts_with("the mail server did not take it"), "{err}");
        }
        let mailer = SmtpMailer::new(Ok(config("127.0.0.1", 1, SmtpTls::StartTls)));
        assert!(
            mailer
                .send(&mail("not an address"))
                .unwrap_err()
                .contains("invalid e-mail address")
        );
    }
}
