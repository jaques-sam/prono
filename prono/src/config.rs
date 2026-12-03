use std::path::PathBuf;

use serde::Deserialize;

const CONFIG_FILENAME: &str = "secure_config.toml";

/// Database connection settings.
///
/// Deliberately not `Debug`: it holds the password.
pub struct DbConfig {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub pass: String,
}

/// The mail server that sends e-mail (the invitations of `prono-cli`).
///
/// Deliberately not `Debug`: it holds the password.
pub struct SmtpConfig {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub pass: String,
    pub tls: SmtpTls,
}

/// How the connection to the mail server is encrypted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SmtpTls {
    /// TLS from the start, usually on port 465.
    Implicit,
    /// A plain connection upgraded with `STARTTLS`, usually on port 587.
    StartTls,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfigFile {
    #[serde(default)]
    db: Connection,
    #[serde(default)]
    smtp: PartialSmtp,
}

/// Where a server is and how to log in, as far as it is configured.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Connection {
    host: Option<String>,
    port: Option<u16>,
    user: Option<String>,
    pass: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct PartialSmtp {
    host: Option<String>,
    port: Option<u16>,
    user: Option<String>,
    pass: Option<String>,
    tls: Option<SmtpTls>,
}

/// `(host, port, user, pass)`
type Complete = (String, u16, String, String);

impl Connection {
    /// Applies each non-empty `PRONO_<PREFIX>_HOST`, `_PORT`, `_USER` and
    /// `_PASS` environment variable, then requires every setting; `what`
    /// names the server in the error.
    fn complete(mut self, prefix: &str, what: &str, env: &impl Fn(&str) -> Option<String>) -> Result<Complete, String> {
        let var = |name: &str| {
            let key = format!("PRONO_{prefix}_{name}");
            env(&key).filter(|value| !value.is_empty()).map(|value| (key, value))
        };
        if let Some((_, host)) = var("HOST") {
            self.host = Some(host);
        }
        if let Some((key, port)) = var("PORT") {
            self.port = Some(port.parse().map_err(|_| format!("{key} is not a port: {port}"))?);
        }
        if let Some((_, user)) = var("USER") {
            self.user = Some(user);
        }
        if let Some((_, pass)) = var("PASS") {
            self.pass = Some(pass);
        }

        match (self.host, self.port, self.user, self.pass) {
            (Some(host), Some(port), Some(user), Some(pass)) => Ok((host, port, user, pass)),
            (host, port, user, pass) => {
                let missing: Vec<_> = [
                    ("host", host.is_none()),
                    ("port", port.is_none()),
                    ("user", user.is_none()),
                    ("pass", pass.is_none()),
                ]
                .into_iter()
                .filter_map(|(name, missing)| missing.then_some(name))
                .collect();
                Err(format!("missing {what} setting(s): {}", missing.join(", ")))
            }
        }
    }
}

impl DbConfig {
    /// Reads `[db]` of `<config dir>/prono/secure_config.toml` when it
    /// exists; each non-empty `PRONO_DB_HOST`, `PRONO_DB_PORT`,
    /// `PRONO_DB_USER` and `PRONO_DB_PASS` environment variable overrides its
    /// setting.
    ///
    /// # Errors
    ///
    /// A readable message if the file is invalid or a setting is missing.
    pub fn load() -> Result<Self, String> {
        load(Self::from_sources)
    }

    fn from_sources(file: Option<&str>, env: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let (host, port, user, pass) = parse(file)?.db.complete("DB", "database", &env)?;
        Ok(Self { host, port, user, pass })
    }
}

impl SmtpConfig {
    /// Reads `[smtp]` of `<config dir>/prono/secure_config.toml` like
    /// [`DbConfig::load`], with `PRONO_SMTP_*` environment variables. `tls`
    /// (`"implicit"` or `"starttls"`) defaults to implicit on port 465 and
    /// `STARTTLS` on any other.
    ///
    /// # Errors
    ///
    /// A readable message if the file is invalid or a setting is missing.
    pub fn load() -> Result<Self, String> {
        load(Self::from_sources)
    }

    fn from_sources(file: Option<&str>, env: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let smtp = parse(file)?.smtp;
        let connection = Connection {
            host: smtp.host,
            port: smtp.port,
            user: smtp.user,
            pass: smtp.pass,
        };
        let (host, port, user, pass) = connection.complete("SMTP", "e-mail (smtp)", &env)?;
        let tls = match env("PRONO_SMTP_TLS").filter(|value| !value.is_empty()) {
            Some(tls) => match tls.to_lowercase().as_str() {
                "implicit" => SmtpTls::Implicit,
                "starttls" => SmtpTls::StartTls,
                _ => return Err(format!("PRONO_SMTP_TLS is neither implicit nor starttls: {tls}")),
            },
            None => smtp.tls.unwrap_or(if port == 465 {
                SmtpTls::Implicit
            } else {
                SmtpTls::StartTls
            }),
        };
        Ok(Self {
            host,
            port,
            user,
            pass,
            tls,
        })
    }
}

/// Reads an environment variable.
type Env = fn(&str) -> Option<String>;

/// Reads the config file, if there is one, into `from_sources` with the
/// environment; errors name the file.
fn load<T>(from_sources: fn(Option<&str>, Env) -> Result<T, String>) -> Result<T, String> {
    let path = config_path();
    let file = match std::fs::read_to_string(&path) {
        Ok(text) => Some(text),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => return Err(format!("cannot read {}: {err}", path.display())),
    };
    from_sources(file.as_deref(), |key| std::env::var(key).ok())
        .map_err(|err| format!("{err} (config file: {})", path.display()))
}

fn config_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_default()
        .join("prono")
        .join(CONFIG_FILENAME)
}

fn parse(file: Option<&str>) -> Result<ConfigFile, String> {
    file.map_or_else(
        || Ok(ConfigFile::default()),
        |text| toml::from_str(text).map_err(|err| format!("invalid config file: {err}")),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = r#"
        [db]
        host = "host"
        port = 5555
        user = "user"
        pass = "pass"
    "#;

    fn no_env(_: &str) -> Option<String> {
        None
    }

    #[test]
    fn reads_file() {
        let config = DbConfig::from_sources(Some(FILE), no_env).unwrap();
        assert_eq!(
            (
                config.host.as_str(),
                config.port,
                config.user.as_str(),
                config.pass.as_str()
            ),
            ("host", 5555, "user", "pass")
        );
    }

    #[test]
    fn env_overrides_file() {
        let env = |key: &str| match key {
            "PRONO_DB_HOST" => Some("other".to_string()),
            "PRONO_DB_PORT" => Some("3306".to_string()),
            "PRONO_DB_USER" => Some(String::new()), // empty: ignored
            _ => None,
        };
        let config = DbConfig::from_sources(Some(FILE), env).unwrap();
        assert_eq!(
            (config.host.as_str(), config.port, config.user.as_str()),
            ("other", 3306, "user")
        );
    }

    #[test]
    fn env_alone_is_enough() {
        let env = |key: &str| Some(if key == "PRONO_DB_PORT" { "1".into() } else { key.into() });
        assert!(DbConfig::from_sources(None, env).is_ok());
    }

    #[test]
    fn missing_settings_are_listed() {
        let err = DbConfig::from_sources(Some("[db]\nhost = \"h\"\nport = 1"), no_env)
            .err()
            .unwrap();
        assert_eq!(err, "missing database setting(s): user, pass");
    }

    const SMTP: &str = r#"
        [db]
        host = "host"
        port = 5555
        user = "user"
        pass = "pass"

        [smtp]
        host = "smtp.example.org"
        port = 465
        user = "noreply"
        pass = "secret"
    "#;

    #[test]
    fn the_database_and_the_mail_server_share_the_file() {
        assert!(DbConfig::from_sources(Some(SMTP), no_env).is_ok());
        let smtp = SmtpConfig::from_sources(Some(SMTP), no_env).unwrap();
        assert_eq!(
            (
                smtp.host.as_str(),
                smtp.port,
                smtp.user.as_str(),
                smtp.pass.as_str(),
                smtp.tls
            ),
            ("smtp.example.org", 465, "noreply", "secret", SmtpTls::Implicit)
        );
    }

    fn tls(file: &str, env: impl Fn(&str) -> Option<String>) -> SmtpTls {
        SmtpConfig::from_sources(Some(file), env).unwrap().tls
    }

    #[test]
    fn smtp_encryption_follows_the_port_unless_set() {
        let port = |port: &'static str| move |key: &str| (key == "PRONO_SMTP_PORT").then(|| port.to_string());
        assert_eq!(tls(SMTP, port("587")), SmtpTls::StartTls);
        assert_eq!(tls(SMTP, port("465")), SmtpTls::Implicit);

        let starttls = SMTP.replace("port = 465", "port = 465\ntls = \"starttls\"");
        assert_eq!(tls(&starttls, port("465")), SmtpTls::StartTls);
        let implicit = |key: &str| match key {
            "PRONO_SMTP_PORT" => Some("8443".to_string()),
            "PRONO_SMTP_TLS" => Some("Implicit".to_string()),
            _ => None,
        };
        assert_eq!(tls(SMTP, implicit), SmtpTls::Implicit);
        let unknown = |key: &str| (key == "PRONO_SMTP_TLS").then(|| "ssl".to_string());
        assert!(SmtpConfig::from_sources(Some(SMTP), unknown).is_err());
    }

    #[test]
    fn missing_smtp_settings_are_listed() {
        let err = SmtpConfig::from_sources(Some(FILE), no_env).err().unwrap();
        assert_eq!(err, "missing e-mail (smtp) setting(s): host, port, user, pass");
        assert!(SmtpConfig::from_sources(Some("[smtp]\ntls = \"ssl\""), no_env).is_err());
    }

    #[test]
    fn invalid_input_is_reported() {
        assert!(DbConfig::from_sources(Some("[db]\nport = \"x\""), no_env).is_err());
        let bad_port = |key: &str| (key == "PRONO_DB_PORT").then(|| "x".to_string());
        assert!(DbConfig::from_sources(Some(FILE), bad_port).is_err());
    }
}
