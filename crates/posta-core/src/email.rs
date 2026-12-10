//! Email notifications through the person's own mail server (Additions
//! 0.12, see `docs/CONTRACT.md`).
//!
//! The server settings live in the settings table; the password lives in
//! the secret store (the OS keychain by default), like channel tokens. Mail
//! goes out with `lettre` over SMTP: TLS from the start (usually port 465),
//! STARTTLS (usually 587), or, only when asked for, no encryption (a server
//! on this computer or network; signing in that way is refused for any
//! other server). The saved password is kept with the host and port it was
//! saved for and is sent only there: for another server it must be typed
//! again. Tests replace the sender with
//! [`Posta::set_mail_sender`], so they never reach a mail server.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use lettre::message::Mailbox;
use lettre::message::header::ContentType;
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::db;
use crate::notices::Notice;
use crate::{Error, Posta, Result};

/// Setting key of the mail server settings (without the password).
pub const EMAIL_SETTINGS_KEY: &str = "email_settings";
/// Secret-store key of the mail server password.
pub const EMAIL_PASSWORD_KEY: &str = "email-smtp";

/// The mail server (host, port) a saved password belongs to.
type MailServer = (String, u16);

/// How long a send may take before it is given up.
const SEND_TIMEOUT: Duration = Duration::from_secs(30);

/// How the connection to the mail server is protected.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SmtpSecurity {
    /// TLS from the start (port 465).
    Tls,
    /// Plain connection upgraded with STARTTLS (port 587). Refuses servers
    /// that can't upgrade.
    #[default]
    Starttls,
    /// No encryption: only for a server on this computer or network.
    None,
}

/// The mail server and addresses. `password` is write-only: it is never
/// returned (empty), and an empty one when saving keeps the saved one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EmailSettings {
    pub host: String,
    pub port: u16,
    pub security: SmtpSecurity,
    /// The sign-in name; empty when the server needs none.
    pub username: String,
    pub password: String,
    /// Whether a password is saved (read only).
    pub password_saved: bool,
    /// The sender, for example `Posta <me@example.com>`.
    pub from: String,
    /// Where notifications go.
    pub to: String,
}

/// Sends one plain-text email. The default uses SMTP; tests record.
#[async_trait]
pub trait MailSender: Send + Sync {
    async fn send(&self, settings: &EmailSettings, subject: &str, body: &str) -> Result<()>;
}

/// The SMTP sender.
pub struct SmtpSender;

fn mailbox(field: &str, s: &str) -> Result<Mailbox> {
    s.trim().parse::<Mailbox>().map_err(|_| {
        Error::Invalid(format!(
            "The {field} address `{}` doesn’t look like an email address.",
            s.trim()
        ))
    })
}

#[async_trait]
impl MailSender for SmtpSender {
    async fn send(&self, s: &EmailSettings, subject: &str, body: &str) -> Result<()> {
        let msg = Message::builder()
            .from(mailbox("sender", &s.from)?)
            .to(mailbox("recipient", &s.to)?)
            .subject(subject)
            .header(ContentType::TEXT_PLAIN)
            .body(body.to_string())
            .map_err(|e| Error::Invalid(format!("The email could not be written: {e}")))?;
        let host = s.host.trim();
        let builder = match s.security {
            SmtpSecurity::Tls => AsyncSmtpTransport::<Tokio1Executor>::relay(host),
            SmtpSecurity::Starttls => AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(host),
            SmtpSecurity::None => Ok(AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(
                host,
            )),
        }
        .map_err(|e| Error::Connect(format!("Could not use the mail server {host}: {e}")))?;
        let mut builder = builder.port(s.port).timeout(Some(SEND_TIMEOUT));
        if !s.username.trim().is_empty() {
            builder = builder.credentials(Credentials::new(
                s.username.trim().to_string(),
                s.password.clone(),
            ));
        }
        builder
            .build()
            .send(msg)
            .await
            .map(|_| ())
            .map_err(|e| Error::Connect(describe_send_error(host, &e)))
    }
}

/// A sentence for a failed send. Never includes the password.
fn describe_send_error(host: &str, e: &lettre::transport::smtp::Error) -> String {
    if e.is_permanent() {
        let code = e.status().map(|c| c.to_string()).unwrap_or_default();
        if code.starts_with("535") || code.starts_with("534") || code.starts_with("530") {
            return format!(
                "The mail server {host} refused the user name or password ({code}). Some providers need an app password."
            );
        }
        return format!("The mail server {host} refused the email: {e}");
    }
    if e.is_timeout() {
        return format!(
            "The mail server {host} did not answer in time. Check the server and port."
        );
    }
    format!("Could not send through {host}: {e}. Check the server, port and security.")
}

/// The email for a batch of notices: the subject names the only one, or
/// how many there are.
pub fn notice_email(notices: &[Notice]) -> (String, String) {
    let subject = match notices {
        [one] => format!("Posta: {}", one.title),
        many => format!("Posta: {} updates", many.len()),
    };
    let mut body = String::new();
    for n in notices {
        body.push_str(&n.title);
        body.push('\n');
        body.push_str(&n.body);
        body.push_str("\n\n");
    }
    body.push_str(
        "Open Posta to see the details.\n\nYou get these emails because you turned them on in Posta’s settings, under Notifications.\n",
    );
    (subject, body)
}

impl Posta {
    /// Uses `sender` for email instead of SMTP (tests); `None` goes back to
    /// SMTP.
    pub fn set_mail_sender(&self, sender: Option<Arc<dyn MailSender>>) {
        *self
            .inner
            .mail_sender
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = sender;
    }

    fn mail_sender(&self) -> Arc<dyn MailSender> {
        self.inner
            .mail_sender
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .unwrap_or_else(|| Arc::new(SmtpSender))
    }

    fn saved_password(&self) -> Result<Option<String>> {
        Ok(self.saved_mail_secret()?.map(|(p, _)| p))
    }

    /// The saved password and the server (host, port) it was saved for. A
    /// password saved before the server was recorded is bound, on this
    /// first read, to the server saved now.
    fn saved_mail_secret(&self) -> Result<Option<(String, Option<MailServer>)>> {
        let Some(m) = self.inner.secrets.get(EMAIL_PASSWORD_KEY)? else {
            return Ok(None);
        };
        let Some(password) = m.get("password").and_then(Value::as_str).map(String::from) else {
            return Ok(None);
        };
        let host = m.get("host").and_then(Value::as_str).map(String::from);
        let port = m
            .get("port")
            .and_then(Value::as_u64)
            .and_then(|p| u16::try_from(p).ok());
        if let (Some(h), Some(p)) = (host, port) {
            return Ok(Some((password, Some((h, p)))));
        }
        let saved: Option<EmailSettings> = self
            .db(|c| db::get_setting(c, EMAIL_SETTINGS_KEY))?
            .and_then(|j| serde_json::from_str(&j).ok());
        let server = saved
            .filter(|s| !s.host.trim().is_empty() && s.port != 0)
            .map(|s| (s.host.trim().to_ascii_lowercase(), s.port));
        if let Some((h, p)) = &server {
            self.save_mail_secret(&password, h, *p)?;
        }
        Ok(Some((password, server)))
    }

    fn save_mail_secret(&self, password: &str, host: &str, port: u16) -> Result<()> {
        let map = match json!({ "password": password, "host": host.to_ascii_lowercase(), "port": port })
        {
            Value::Object(m) => m,
            _ => unreachable!("an object"),
        };
        self.inner.secrets.set(EMAIL_PASSWORD_KEY, &map)
    }

    /// The saved mail settings, password left out; `None` when not set up.
    pub fn email_settings(&self) -> Result<Option<EmailSettings>> {
        let Some(json) = self.db(|c| db::get_setting(c, EMAIL_SETTINGS_KEY))? else {
            return Ok(None);
        };
        let mut s: EmailSettings = serde_json::from_str(&json)?;
        s.password = String::new();
        s.password_saved = self.saved_password()?.is_some_and(|p| !p.is_empty());
        Ok(Some(s))
    }

    /// Checks the settings and fills in what is left out: the port from the
    /// security, the saved password when none is given. The saved password
    /// is used only for the server (host and port) it was saved for; for
    /// another server it must be typed again. Signing in without encryption
    /// is allowed only to a server on this computer or network.
    fn complete_email(&self, mut s: EmailSettings) -> Result<EmailSettings> {
        s.host = s.host.trim().to_string();
        s.username = s.username.trim().to_string();
        s.from = s.from.trim().to_string();
        s.to = s.to.trim().to_string();
        if s.host.is_empty() {
            return Err(Error::Invalid("Fill in the mail server.".into()));
        }
        if s.host.contains("://") || s.host.contains('/') || s.host.contains(' ') {
            return Err(Error::Invalid(
                "The mail server is a host name such as smtp.example.com, without https:// or a path."
                    .into(),
            ));
        }
        if s.port == 0 {
            s.port = match s.security {
                SmtpSecurity::Tls => 465,
                SmtpSecurity::Starttls => 587,
                SmtpSecurity::None => 25,
            };
        }
        mailbox("sender", &s.from)?;
        mailbox("recipient", &s.to)?;
        if s.security == SmtpSecurity::None
            && !s.username.is_empty()
            && !crate::automation::fetch::is_local_host(&s.host)
        {
            return Err(Error::Invalid(
                "Signing in without encryption is only allowed for a mail server on this computer or network. Choose TLS or STARTTLS."
                    .into(),
            ));
        }
        if s.password.is_empty() && !s.username.is_empty() {
            match self.saved_mail_secret()? {
                Some((password, Some((host, port))))
                    if host.eq_ignore_ascii_case(&s.host) && port == s.port =>
                {
                    s.password = password;
                }
                Some(_) => {
                    return Err(Error::Invalid(
                        "Enter the password again: the mail server changed. Posta sends a saved password only to the server it was saved for."
                            .into(),
                    ));
                }
                None => {}
            }
        }
        Ok(s)
    }

    /// Saves the mail settings, the password in the secret store. Does not
    /// contact the server; see [`Posta::send_test_email`].
    pub fn set_email_settings(&self, s: EmailSettings) -> Result<EmailSettings> {
        let s = self.complete_email(s)?;
        if s.password.is_empty() {
            self.inner.secrets.delete(EMAIL_PASSWORD_KEY)?;
        } else {
            self.save_mail_secret(&s.password, &s.host, s.port)?;
        }
        let stored = EmailSettings {
            password: String::new(),
            password_saved: false,
            ..s
        };
        let json = serde_json::to_string(&stored)?;
        self.db(|c| db::set_setting(c, EMAIL_SETTINGS_KEY, &json))?;
        self.changed();
        Ok(self.email_settings()?.unwrap_or_default())
    }

    /// Forgets the mail settings and password.
    pub fn clear_email_settings(&self) -> Result<()> {
        self.inner.secrets.delete(EMAIL_PASSWORD_KEY)?;
        self.db(|c| db::delete_setting(c, EMAIL_SETTINGS_KEY))?;
        self.changed();
        Ok(())
    }

    /// Sends a test email with `settings` (an empty password uses the saved
    /// one), or with the saved settings. Returns the address it went to.
    pub async fn send_test_email(&self, settings: Option<EmailSettings>) -> Result<String> {
        let s = match settings {
            Some(s) => self.complete_email(s)?,
            None => {
                let saved = self
                    .email_settings()?
                    .ok_or_else(|| -> Error { crate::messages::Msg::SetUpEmailFirst.into() })?;
                self.complete_email(saved)?
            }
        };
        let body = "This is a test from Posta. Email notifications work.\n\nYou can choose which ones you get in Posta’s settings, under Notifications.\n";
        self.mail_sender()
            .send(&s, "Posta: test email", body)
            .await?;
        Ok(s.to)
    }

    /// Emails `notices` (one email for the batch) with the saved settings.
    /// Does nothing when there are none or email is not set up.
    pub async fn send_notice_email(&self, notices: &[Notice]) -> Result<()> {
        if notices.is_empty() {
            return Ok(());
        }
        let Some(saved) = self.email_settings()? else {
            return Ok(());
        };
        let s = self.complete_email(saved)?;
        let (subject, body) = notice_email(notices);
        self.mail_sender().send(&s, &subject, &body).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notices::NoticeKind;

    #[test]
    fn one_notice_is_the_subject() {
        let n = Notice {
            kind: NoticeKind::Failed,
            title: "Couldn’t post to Shop".into(),
            body: "Too long".into(),
            post_id: None,
            channel_id: None,
            count: 1,
        };
        let (subject, body) = notice_email(std::slice::from_ref(&n));
        assert_eq!(subject, "Posta: Couldn’t post to Shop");
        assert!(body.starts_with("Couldn’t post to Shop\nToo long\n\n"));
        let (subject, _) = notice_email(&[n.clone(), n]);
        assert_eq!(subject, "Posta: 2 updates");
    }

    #[test]
    fn security_reads_as_lowercase_words() {
        let s: EmailSettings = serde_json::from_str(r#"{"host":"h","security":"tls"}"#).unwrap();
        assert_eq!(s.security, SmtpSecurity::Tls);
        assert_eq!(
            serde_json::to_string(&SmtpSecurity::Starttls).unwrap(),
            r#""starttls""#
        );
    }
}
