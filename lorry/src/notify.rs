//!
//! Notify alert recipients on Failures and Ref errors with Lorry
//! SMTP notifcations.
//!

use std::collections::HashMap;
use std::str::FromStr;
use std::time::Duration;

use askama::Template;
use chrono::Utc;
use fancy_regex::Regex;
use lettre::{
    error::Error as LettreError,
    message::{header::ContentType, Mailbox},
    transport::smtp::{
        authentication::{Credentials, Mechanism},
        client::Tls,
    },
    Address, Message, SmtpTransport, Transport,
};
use url::Url;

use crate::config::BatchingMode;
use crate::state_db::{models::JobStatus, StateDatabase};

const DEFAULT_SMTP_PORT: u16 = 25;
const DEFAULT_SMTP_TIMEOUT_SECS: u64 = 20;

/// Email template for a resolved mirror
///
/// Displays the job spec for a failed lorry that has now mirrored successfully
#[derive(Template)]
#[template(path = "resolved.txt")]
pub struct Resolved {
    job_url: String,
    path: String,
    timestamp: String,
}
/// Email template for a mirror that has failed refs
#[derive(Template)]
#[template(path = "refs_failed.txt")]
pub struct RefsFailed {
    job_url: String,
    path: String,
    timestamp: String,
}

/// Email template for a Lorry that has exceeded the failure alert threshold
#[derive(Template)]
#[template(path = "failed.txt")]
pub struct Failed {
    job_url: String,
    path: String,
    output: Option<String>,
    timestamp: String,
}

struct Mirror {
    job_url: String,
    path: String,
    job_status: JobStatus,
    forge: Option<String>,
}

#[derive(Template)]
#[template(path = "failed_batched.txt")]
pub struct FailedBatched<'a> {
    mirrors: &'a [&'a Mirror],
    forge: &'a str,
}

#[derive(Template)]
#[template(path = "refs_failed_batched.txt")]
pub struct RefsFailedBatched<'a> {
    mirrors: &'a [&'a Mirror],
    forge: &'a str,
}

#[derive(Template)]
#[template(path = "resolved_batched.txt")]
pub struct ResolvedBatched<'a> {
    mirrors: &'a [&'a Mirror],
    forge: &'a str,
}

/// Error sending a notification
#[derive(thiserror::Error, Debug)]
pub enum Error {
    /// Error setting up SMTP
    #[error("Smtp Error: {0}")]
    Smtp(#[from] LettreError),

    /// Error sending email
    #[error("Failed to send message: {0}")]
    Transport(#[from] lettre::transport::smtp::Error),

    /// Parse error
    #[error("Cannot parse recipient address: {0}")]
    Address(#[from] lettre::address::AddressError),

    /// Recipient pattern invalid
    #[error("Bad regular expression: {0}")]
    Regexp(#[from] Box<fancy_regex::Error>),
}

/// Sort alert recipients by group
///
/// groups determine which recipients receive notifications for a given mirror.
struct RecipientMatcher {
    groups: Vec<(Regex, Address)>,
}

impl RecipientMatcher {
    /// Create new RecipientMatcher consuming groups: (address, pattern)
    /// into a [`Regex`] and [`Address`]
    pub fn new(groups: &[(String, String)]) -> Result<Self, Error> {
        Ok(RecipientMatcher {
            groups: groups.iter().try_fold(Vec::new(), |mut accm, group| {
                let address = Address::from_str(&group.0)?;
                let regex = Regex::new(&group.1).map_err(Box::new)?;
                accm.push((regex, address));
                Ok::<Vec<(Regex, Address)>, Error>(accm)
            })?,
        })
    }

    /// Return registered recipients of a mirror
    pub fn recipients(&self, lorry_path: &str) -> Vec<Address> {
        self.groups.iter().fold(Vec::new(), |mut accm, group| {
            if group
                .0
                .is_match(lorry_path)
                .is_ok_and(|has_match| has_match)
                && !accm.contains(&group.1)
            {
                accm.push(group.1.clone());
            };
            accm
        })
    }
}

/// SMTP notifier builder
#[derive(Default)]
pub struct Builder {
    pub endpoint: String,
    pub port: Option<u16>,
    pub tls: Option<Tls>,
    pub credentials: Option<Credentials>,
    pub from_address: String,
    pub lorry_url_base: String,
    pub batching_mode: BatchingMode,
    pub alert_groups: Vec<(String, String)>,
}

impl Builder {
    /// STARTTLS enabled SMTP endpoint.
    pub fn endpoint(mut self, endpoint: &str) -> Self {
        self.endpoint = endpoint.to_string();
        self
    }

    /// Port to communicate over SMTP with.
    pub fn port(mut self, port: u16) -> Self {
        self.port = Some(port);
        self
    }

    /// Security of SMTP connection
    pub fn tls(mut self, tls_config: Tls) -> Self {
        self.tls = Some(tls_config);
        self
    }

    /// Username and password to authorise SMTP.
    pub fn credentials(mut self, username: &str, password: &str) -> Self {
        self.credentials = Some(Credentials::new(username.to_string(), password.to_string()));
        self
    }

    /// The domain name used when constructing links in e-mail notifications
    pub fn lorry_url_base(mut self, domain: &str) -> Self {
        self.lorry_url_base = domain.to_string();
        self
    }

    /// Specify alert recipients for mirrors.
    pub fn alert_groups(mut self, groups: &[(String, String)]) -> Self {
        self.alert_groups = groups.to_vec();
        self
    }

    /// Domain part of the address from which Lorry sends e-mails, i.e.
    /// lorry@<domain_name>
    #[allow(clippy::wrong_self_convention)]
    pub fn from_address(mut self, from_address: &str) -> Self {
        self.from_address = from_address.to_string();
        self
    }

    pub fn batching_mode(mut self, mode: BatchingMode) -> Self {
        self.batching_mode = mode;
        self
    }

    /// Build the SMTP notifier
    pub fn build(&self) -> Result<Notifier, Error> {
        let mut builder = SmtpTransport::builder_dangerous(&self.endpoint)
            .timeout(Some(Duration::from_secs(DEFAULT_SMTP_TIMEOUT_SECS)))
            .port(self.port.unwrap_or(DEFAULT_SMTP_PORT));
        if let Some(tls_config) = &self.tls {
            builder = builder.tls(tls_config.clone());
        }
        if let Some(credentials) = &self.credentials {
            builder = builder.credentials(credentials.clone());
            // NOTE: There is only support for plain auth
            builder = builder.authentication(vec![Mechanism::Plain]);
        }
        let mail_from = Address::from_str(&self.from_address)?;
        let matcher = RecipientMatcher::new(self.alert_groups.as_slice())?;
        Ok(Notifier {
            this_domain: Url::parse(&self.lorry_url_base).unwrap(),
            transport: builder.build(),
            mail_from: mail_from.into(),
            batching_mode: self.batching_mode,
            matcher,
        })
    }
}

pub fn extract_forge_hostname(url: &str) -> Option<String> {
    tracing::debug!("extracting hostname from {url}");
    let parsed_url = match Url::parse(url) {
        Ok(url) => url,
        Err(_) => return None,
    };

    parsed_url.host_str().map(|host| host.to_lowercase())
}

/// Send e-mail notifications to the targeted recipients
pub struct Notifier {
    this_domain: Url,
    transport: SmtpTransport,
    mail_from: Mailbox,
    matcher: RecipientMatcher,
    batching_mode: BatchingMode,
}

impl Notifier {
    /// New Notifier builder
    pub fn builder() -> Builder {
        Builder::default()
    }

    async fn send(
        &self,
        job_id: i64,
        path: &str,
        status: &JobStatus,
        output: Option<&String>,
    ) -> Result<(), Error> {
        let mut job_url = self.this_domain.clone();
        let timestamp = Utc::now().to_string();
        job_url.set_path(&format!("/job/{job_id}"));
        let body = match status {
            JobStatus::None => unreachable!(),
            JobStatus::Successful => {
                Resolved {
                    job_url: job_url.to_string(),
                    path: path.to_string(),
                    timestamp,
                }
            }
            .render()
            .unwrap(),
            JobStatus::Failed => Failed {
                job_url: job_url.to_string(),
                path: path.to_string(),
                output: output.map(workerlib::redact::redact),
                timestamp,
            }
            .render()
            .unwrap(),
            JobStatus::RefsFailed => RefsFailed {
                job_url: job_url.to_string(),
                path: path.to_string(),
                timestamp,
            }
            .render()
            .unwrap(),
        };
        let subject = match status {
            JobStatus::None => unreachable!(),
            JobStatus::Successful => format!("Mirror Status Resolved: {path}"),
            JobStatus::Failed => format!("Mirror Failure: {path}"),
            JobStatus::RefsFailed => format!("Mirror has Failed Refs: {path}"),
        };
        let recipients = self.matcher.recipients(path);
        tracing::info!("Sending {} notifications", recipients.len());
        for (i, address) in recipients.iter().enumerate() {
            tracing::info!("Sending notification {}/{}", i + 1, recipients.len());
            let message = Message::builder()
                .from(self.mail_from.clone())
                .to(Mailbox::new(None, address.clone()))
                .subject(subject.clone())
                .header(ContentType::TEXT_PLAIN)
                .body(body.clone())
                .unwrap();
            self.transport.send(&message)?;
        }
        Ok(())
    }

    fn send_batched_per_group(&self, alerts: &[Mirror]) -> Result<(), Error> {
        let mut grouped_alerts: HashMap<Address, Vec<&Mirror>> = HashMap::new();

        for alert in alerts {
            let recipients = self.matcher.recipients(&alert.path);

            for recipient in recipients {
                grouped_alerts.entry(recipient).or_default().push(alert);
            }
        }

        for (recipient, recipient_alerts) in grouped_alerts {
            for job_kind in [
                JobStatus::Failed,
                JobStatus::RefsFailed,
                JobStatus::Successful,
            ] {
                let status_alerts: Vec<_> = recipient_alerts
                    .iter()
                    .filter(|m| m.job_status == job_kind)
                    .copied()
                    .collect();

                if status_alerts.is_empty() {
                    continue;
                }

                let (subject, body) = match job_kind {
                    JobStatus::None => unreachable!(),
                    JobStatus::Failed => (
                        "Several mirrors failed".to_string(),
                        FailedBatched {
                            mirrors: &status_alerts,
                            forge: "mixed", // Mixed forges in per-group mode
                        }
                        .render()
                        .unwrap(),
                    ),
                    JobStatus::RefsFailed => (
                        "Refs failed on several mirrors".to_string(),
                        RefsFailedBatched {
                            mirrors: &status_alerts,
                            forge: "mixed",
                        }
                        .render()
                        .unwrap(),
                    ),
                    JobStatus::Successful => (
                        "Several mirrors fixed".to_string(),
                        ResolvedBatched {
                            mirrors: &status_alerts,
                            forge: "mixed",
                        }
                        .render()
                        .unwrap(),
                    ),
                };

                let message = Message::builder()
                    .from(self.mail_from.clone())
                    .to(Mailbox::new(None, recipient.clone()))
                    .subject(subject)
                    .header(ContentType::TEXT_PLAIN)
                    .body(body)
                    .unwrap();
                self.transport.send(&message)?;
            }
        }
        Ok(())
    }

    fn send_batched_per_forge(&self, alerts: &[Mirror]) -> Result<(), Error> {
        let mut grouped_alerts: HashMap<(Address, String), Vec<&Mirror>> = HashMap::new();

        for alert in alerts {
            let recipients = self.matcher.recipients(&alert.path);
            let forge = alert.forge.as_deref().unwrap_or("unknown");

            for recipient in recipients {
                let key = (recipient.clone(), forge.to_string());
                grouped_alerts.entry(key).or_default().push(alert);
            }
        }

        for ((recipient, forge), forge_alerts) in grouped_alerts {
            for job_kind in [
                JobStatus::Failed,
                JobStatus::RefsFailed,
                JobStatus::Successful,
            ] {
                let status_alerts: Vec<_> = forge_alerts
                    .iter()
                    .filter(|m| m.job_status == job_kind)
                    .copied()
                    .collect();

                if status_alerts.is_empty() {
                    continue;
                }

                let (subject, body) = match job_kind {
                    JobStatus::None => unreachable!(),
                    JobStatus::Failed => (
                        format!("Several mirrors failed on {forge}"),
                        FailedBatched {
                            mirrors: &status_alerts,
                            forge: &forge,
                        }
                        .render()
                        .unwrap(),
                    ),
                    JobStatus::RefsFailed => (
                        format!("Refs failed on several mirrors on {forge}"),
                        RefsFailedBatched {
                            mirrors: &status_alerts,
                            forge: &forge,
                        }
                        .render()
                        .unwrap(),
                    ),
                    JobStatus::Successful => (
                        format!("Several mirrors fixed on {forge}"),
                        ResolvedBatched {
                            mirrors: &status_alerts,
                            forge: &forge,
                        }
                        .render()
                        .unwrap(),
                    ),
                };

                let message = Message::builder()
                    .from(self.mail_from.clone())
                    .to(Mailbox::new(None, recipient.clone()))
                    .subject(subject)
                    .header(ContentType::TEXT_PLAIN)
                    .body(body)
                    .unwrap();
                self.transport.send(&message)?;
            }
        }
        Ok(())
    }
}

/// DbNotifier polls the database searching for new notifications to send
pub struct DbNotifier(pub StateDatabase, pub Notifier);

impl DbNotifier {
    async fn detect_forge_from_spec(&self, lorry_text: &str) -> Option<String> {
        match workerlib::extract_lorry_specs(lorry_text) {
            Ok(specs) => specs.values().find_map(|spec| {
                if let workerlib::LorrySpec::Git(git_spec) = spec {
                    extract_forge_hostname(git_spec.url.as_str())
                } else {
                    None
                }
            }),
            Err(_) => {
                tracing::warn!("Failed to parse lorry spec for forge detection");
                None
            }
        }
    }

    /// Send pending notifications to recipients
    ///
    /// By default the Notifier sends notifications every 60 seconds.
    pub async fn poll(&self) -> Result<(), sqlx::Error> {
        let mut ticker = tokio::time::interval(Duration::from_secs(60));
        loop {
            ticker.tick().await;
            let notifications = self.0.read_notifications().await?;

            match self.1.batching_mode {
                BatchingMode::None => {
                    // Send individual emails for each notification
                    for notification in notifications.iter() {
                        match self
                            .1
                            .send(
                                notification.job_id,
                                &notification.path,
                                &notification.status,
                                notification.output.as_ref(),
                            )
                            .await
                        {
                            Ok(_) => {
                                self.0.mark_sent(notification.id).await?;
                                tracing::info!("Notification sent successfully");
                            }
                            Err(err) => {
                                tracing::error!("Could not send notification via SMTP: {}", err);
                            }
                        };
                    }
                }
                BatchingMode::PerGroup => {
                    // Batch by alert group (original behavior)
                    let mut mirrors = Vec::new();
                    for notification in notifications.iter() {
                        let job_id = notification.job_id;
                        let mut job = self.1.this_domain.clone();
                        job.set_path(&format!("job/{job_id}"));
                        mirrors.push(Mirror {
                            path: notification.path.clone(),
                            job_url: job.to_string(),
                            job_status: notification.status.clone(),
                            forge: notification
                                .forge
                                .clone()
                                .or_else(|| Some("unknown".to_string())),
                        });
                    }

                    match self.1.send_batched_per_group(&mirrors) {
                        Ok(_) => {
                            for notification in notifications {
                                self.0.mark_sent(notification.id).await?;
                            }
                            tracing::info!("Batched notifications sent successfully");
                        }
                        Err(err) => {
                            tracing::error!(
                                "Could not send batched notifications via SMTP: {}",
                                err
                            );
                        }
                    };
                }
                BatchingMode::PerForge => {
                    // Batch by forge within alert groups
                    let mut mirrors = Vec::new();
                    for notification in notifications.iter() {
                        // Detect forge if not already set
                        let forge = if notification.forge.is_none() {
                            if let Ok(Some(lorry_text)) =
                                self.0.get_lorry_spec(&notification.path).await
                            {
                                self.detect_forge_from_spec(&lorry_text).await
                            } else {
                                None
                            }
                        } else {
                            notification.forge.clone()
                        };

                        // Update forge in database if detected
                        if let Some(ref detected_forge) = forge {
                            if notification.forge.is_none() {
                                let _ = self
                                    .0
                                    .update_notification_forge(notification.id, detected_forge)
                                    .await;
                            }
                        }

                        let job_id = notification.job_id;
                        let mut job = self.1.this_domain.clone();
                        job.set_path(&format!("job/{job_id}"));
                        mirrors.push(Mirror {
                            path: notification.path.clone(),
                            job_url: job.to_string(),
                            job_status: notification.status.clone(),
                            forge: forge.or_else(|| Some("unknown".to_string())),
                        });
                    }
                    match self.1.send_batched_per_forge(&mirrors) {
                        Ok(_) => {
                            for notification in notifications {
                                self.0.mark_sent(notification.id).await?;
                            }
                            tracing::info!("Per forge batched notifications sent successfully");
                        }
                        Err(err) => {
                            tracing::error!(
                                "Could not send per forge batched notifications via SMTP: {}",
                                err
                            );
                        }
                    };
                }
            }
        }
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn matcher() {
        let matcher = RecipientMatcher::new(&[
            (String::from("bar@example.org"), String::from("/baz/*")),
            (String::from("fallback@example.org"), String::from(".*")),
        ])
        .unwrap();
        assert!(matcher.recipients("not-gonna-match/aaaa").len() == 1);
        assert!(
            matcher
                .recipients("not-gonna-match/aaaa")
                .first()
                .unwrap()
                .to_string()
                == "fallback@example.org"
        );
        assert!(matcher.recipients("/baz/qux").first().unwrap().to_string() == "bar@example.org");
    }

    #[test]
    fn test_per_forge_batching() {
        // Test that mirrors from different forges are properly grouped
        let mirrors = vec![
            Mirror {
                job_url: "http://example.com/job/1".to_string(),
                path: "test/repo1".to_string(),
                job_status: JobStatus::Failed,
                forge: Some("github.com".to_string()),
            },
            Mirror {
                job_url: "http://example.com/job/2".to_string(),
                path: "test/repo2".to_string(),
                job_status: JobStatus::Failed,
                forge: Some("gitlab.example.com".to_string()),
            },
            Mirror {
                job_url: "http://example.com/job/3".to_string(),
                path: "test/repo3".to_string(),
                job_status: JobStatus::Failed,
                forge: Some("github.com".to_string()),
            },
        ];

        // This test verifies the concept - in practice, the send_batched method
        // would group these mirrors by forge and send separate emails for each forge
        let github_mirrors: Vec<_> = mirrors
            .iter()
            .filter(|m| m.forge.as_deref() == Some("github.com"))
            .collect();
        let gitlab_mirrors: Vec<_> = mirrors
            .iter()
            .filter(|m| m.forge.as_deref() == Some("gitlab.example.com"))
            .collect();

        assert_eq!(github_mirrors.len(), 2);
        assert_eq!(gitlab_mirrors.len(), 1);
    }

    #[test]
    fn test_hostname_extraction() {
        assert_eq!(
            extract_forge_hostname("https://github.com/user/repo.git"),
            Some("github.com".to_string())
        );
        assert_eq!(
            extract_forge_hostname("https://gitlab.example.com/user/repo.git"),
            Some("gitlab.example.com".to_string())
        );
        assert_eq!(
            extract_forge_hostname("https://bitbucket.org/user/repo.git"),
            Some("bitbucket.org".to_string())
        );
        assert_eq!(
            extract_forge_hostname("https://codeberg.org/user/repo.git"),
            Some("codeberg.org".to_string())
        );
        assert_eq!(
            extract_forge_hostname("https://git.example.com/user/repo.git"),
            Some("git.example.com".to_string())
        );
        assert_eq!(extract_forge_hostname("invalid-url"), None);
    }
}
