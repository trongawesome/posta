//! Analytics (additions 0.5): channel statistics over a date range and the
//! statistics of one published post, read live from the platform.
//!
//! Ported from Postiz:
//! - `apps/backend/src/api/routes/analytics.controller.ts` (the two routes:
//!   `GET /analytics/:integration?date=` and `GET /analytics/post/:postId`);
//! - `libraries/nestjs-libraries/src/database/prisma/integrations/
//!   integration.service.ts:880-1052` (`checkAnalytics`: one-hour cache,
//!   refresh on an expired token, the previous period for providers with
//!   `analyticsPreviousPeriod`, and `withPeriodTotals` / `periodTotal`);
//! - `libraries/nestjs-libraries/src/integrations/social/
//!   social.integrations.interface.ts:26-90` (`analytics`, `postAnalytics`,
//!   `analyticsDays`, `analyticsPreviousPeriod`, `AnalyticsData`).
//!
//! Nothing is stored in the database: results are kept in memory for an hour
//! (Postiz keeps them in Redis for 3600 s), keyed by channel and range, or by
//! post. A platform without analytics answers `notAvailable` with a sentence,
//! never an error.
//!
//! Differences from Postiz, on purpose:
//! - Values are numbers, not strings (`AnalyticsData.data[].total` is a string
//!   in Postiz).
//! - Postiz returns `[]` when anything goes wrong; here the answer says why
//!   (`needsPermission`, `needsReconnect`, `tryLater`), so the person knows
//!   what to do. Analytics permissions are optional sign-in choices in Posta
//!   (Postiz always asks for them), so a channel without them is expected.
//! - Rate limits are not waited out: the person is looking at the screen, so
//!   the answer is `tryLater` at once.

use std::collections::HashMap;
use std::sync::Mutex;

use chrono::{DateTime, Duration, NaiveDate, Utc};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::providers::{GRANTED_SCOPES, Provider, ProviderError, Release, Secrets};
use crate::{Posta, Result};

/// How long a result is reused (Postiz caches `checkAnalytics` for 3600 s,
/// integration.service.ts:966-976).
pub const CACHE_SECONDS: i64 = 3600;

// ------------------------------------------------------------------ types

/// How a metric's daily points make its value for the whole period (Postiz
/// `AnalyticsData.aggregation`, social.integrations.interface.ts:86).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum Aggregation {
    /// The points add up (views, new followers). Postiz's default.
    #[default]
    Sum,
    /// Their average (daily unique counts such as reach).
    Average,
    /// The last point (levels such as total followers).
    Latest,
}

/// One point of a metric: a day (`YYYY-MM-DD`) and its value.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AnalyticsPoint {
    pub date: String,
    pub value: f64,
}

/// One part of a breakdown (`Reels` in "Content type").
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BreakdownPart {
    pub label: String,
    pub value: f64,
}

/// A metric split by one dimension (Postiz `AnalyticsBreakdown`,
/// social.integrations.interface.ts:74-77).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AnalyticsBreakdown {
    /// The dimension, for example "Content type" or "Reaction".
    pub label: String,
    pub values: Vec<BreakdownPart>,
}

/// The same metric over the period before (Postiz `AnalyticsData.previous`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PreviousPeriod {
    pub total: f64,
    /// `YYYY-MM-DD`.
    pub from: String,
    pub to: String,
}

/// One named metric as the platform reported it (Postiz `AnalyticsData`,
/// social.integrations.interface.ts:79-90).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AnalyticsMetric {
    /// Shown as is ("Page Impressions", "Reach").
    pub label: String,
    /// One point per day for a series; a single point for a period total or
    /// a snapshot.
    pub data: Vec<AnalyticsPoint>,
    #[serde(default)]
    pub aggregation: Aggregation,
    /// The value is a percentage (Postiz `average: true`, Instagram's skip
    /// rate).
    #[serde(default)]
    pub percent: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub breakdowns: Vec<AnalyticsBreakdown>,
    /// The value for the whole period, from `data` and `aggregation`
    /// (filled by the core).
    #[serde(default)]
    pub total: Option<f64>,
    /// The same metric over the previous period of the same length, where
    /// the platform can give it (filled by the core).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<PreviousPeriod>,
}

impl AnalyticsMetric {
    pub fn new(label: &str, aggregation: Aggregation, data: Vec<AnalyticsPoint>) -> Self {
        Self {
            label: label.into(),
            data,
            aggregation,
            percent: false,
            breakdowns: Vec::new(),
            total: None,
            previous: None,
        }
    }

    /// A metric with a single value on `date`.
    pub fn single(label: &str, aggregation: Aggregation, date: &str, value: f64) -> Self {
        Self::new(
            label,
            aggregation,
            vec![AnalyticsPoint {
                date: date.into(),
                value,
            }],
        )
    }

    /// Postiz `periodTotal` (integration.service.ts:1033-1052).
    pub fn period_total(&self) -> Option<f64> {
        let values: Vec<f64> = self
            .data
            .iter()
            .map(|p| p.value)
            .filter(|v| v.is_finite())
            .collect();
        let last = *values.last()?;
        let sum: f64 = values.iter().sum();
        Some(match self.aggregation {
            Aggregation::Latest => last,
            Aggregation::Average => (sum / values.len() as f64 * 100.0).round() / 100.0,
            Aggregation::Sum if self.percent => (sum / values.len() as f64 * 100.0).round() / 100.0,
            Aggregation::Sum => sum,
        })
    }
}

/// What an analytics answer means.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AnalyticsStatus {
    /// `metrics` holds what the platform reported (possibly nothing).
    Ok,
    /// Posta can't read statistics here; `reason` says why.
    NotAvailable,
    /// The channel was connected without the permission statistics need;
    /// `permission` says which sign-in choice adds it.
    NeedsPermission,
    /// The platform no longer accepts the channel's sign-in.
    NeedsReconnect,
    /// Rate limit or a temporary problem; try again in a few minutes.
    TryLater,
}

/// How to get the missing permission: reconnect the channel with this
/// sign-in choice turned on (`OAuthInfo.optionalScopes`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PermissionHint {
    /// The `optionalScopes` key, for `begin_connect_with`.
    pub option: String,
    /// The choice as the setup screen shows it.
    pub label: String,
    /// The permissions it asks for (to add to the developer app first).
    pub permissions: Vec<String>,
}

/// A channel's statistics over the last `days` days.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ChannelAnalytics {
    pub channel_id: String,
    pub provider: String,
    pub days: u32,
    pub status: AnalyticsStatus,
    /// A sentence for every status but `ok`.
    #[serde(default)]
    pub reason: Option<String>,
    /// `reason` as a coded message for the app's translation
    /// ([`crate::messages`]). Addition (0.18).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason_coded: Option<crate::messages::Coded>,
    #[serde(default)]
    pub permission: Option<PermissionHint>,
    pub metrics: Vec<AnalyticsMetric>,
    /// The period, `YYYY-MM-DD`.
    pub from: String,
    pub to: String,
    /// When the platform was asked (a cached answer keeps its time).
    #[serde(default)]
    pub fetched_at: Option<DateTime<Utc>>,
    /// The platform can give the previous period (Facebook).
    #[serde(default)]
    pub compares_previous: bool,
}

/// The statistics of one published post.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PostAnalytics {
    pub post_id: String,
    pub channel_id: String,
    pub provider: String,
    pub status: AnalyticsStatus,
    #[serde(default)]
    pub reason: Option<String>,
    /// `reason` as a coded message for the app's translation
    /// ([`crate::messages`]). Addition (0.18).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason_coded: Option<crate::messages::Coded>,
    #[serde(default)]
    pub permission: Option<PermissionHint>,
    pub metrics: Vec<AnalyticsMetric>,
    #[serde(default)]
    pub fetched_at: Option<DateTime<Utc>>,
}

/// What a provider offers (`ProviderInfo.analytics`; Postiz
/// `analyticsDays`, `analyticsPreviousPeriod` and `postAnalytics`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct AnalyticsSupport {
    /// The ranges offered, in days (Postiz `analyticsDays`).
    pub days: Vec<u32>,
    /// The previous period can be loaded for comparison (Postiz
    /// `analyticsPreviousPeriod`).
    #[serde(default)]
    pub previous_period: bool,
    /// Per-post statistics (Postiz `postAnalytics`).
    #[serde(default)]
    pub posts: bool,
    /// The permissions reading statistics needs.
    #[serde(default)]
    pub permissions: Vec<String>,
    /// The sign-in choice (`optionalScopes` key) that asks for them.
    #[serde(default)]
    pub option: Option<String>,
}

/// Why a provider's analytics call failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnalyticsError {
    /// The platform says the sign-in lacks a permission (its message).
    MissingPermission(String),
    /// Rate limited or temporarily unavailable (a sentence).
    TryLater(String),
    /// Not available for this post or channel (a sentence), for example a
    /// TikTok draft that has no public post yet.
    NotAvailable(String),
    /// The platform can't find what was asked about with this sign-in (its
    /// message): a deleted post, or an account the sign-in no longer reaches.
    Unreachable(String),
    /// Anything else, classified like publishing errors.
    Provider(ProviderError),
}

impl From<ProviderError> for AnalyticsError {
    fn from(e: ProviderError) -> Self {
        AnalyticsError::Provider(e)
    }
}

/// The permissions in `needed` that a channel is known to lack: it
/// recorded what was granted (`grantedScopes`) and they are not in it.
/// Nothing recorded counts as nothing lacking (the platform decides).
pub fn lacking(channel: &Secrets, key: &str, needed: &[String]) -> Vec<String> {
    match channel.get(key).and_then(Value::as_array) {
        Some(granted) => needed
            .iter()
            .filter(|n| !granted.iter().any(|g| g.as_str() == Some(n.as_str())))
            .cloned()
            .collect(),
        None => Vec::new(),
    }
}

/// [`lacking`] with the shared `grantedScopes` key.
pub fn lacking_granted(channel: &Secrets, needed: &[String]) -> Vec<String> {
    lacking(channel, GRANTED_SCOPES, needed)
}

/// Postiz `withPeriodTotals` (integration.service.ts:991-1031): each
/// metric's period value, and the same value one period earlier when it was
/// loaded. When the current period has fewer points than the earlier one
/// (platforms that report days late), the same number of days is compared.
pub fn with_period_totals(
    metrics: Vec<AnalyticsMetric>,
    previous: &[AnalyticsMetric],
    days: u32,
    today: NaiveDate,
) -> Vec<AnalyticsMetric> {
    metrics
        .into_iter()
        .map(|mut m| {
            m.total = m.period_total();
            let earlier = previous.iter().find(|p| p.label == m.label);
            if let Some(e) = earlier {
                let mut e = e.clone();
                if m.data.len() > 1 && e.data.len() > m.data.len() {
                    e.data.truncate(m.data.len());
                }
                if let Some(total) = e.period_total() {
                    m.previous = Some(PreviousPeriod {
                        total,
                        from: (today - Duration::days(2 * days as i64))
                            .format("%Y-%m-%d")
                            .to_string(),
                        to: (today - Duration::days(days as i64))
                            .format("%Y-%m-%d")
                            .to_string(),
                    });
                }
            }
            m
        })
        .collect()
}

/// A kept answer: when it was read, and the metrics.
type Kept = (DateTime<Utc>, Vec<AnalyticsMetric>);

/// Results kept for [`CACHE_SECONDS`], by key.
#[derive(Default)]
pub(crate) struct Cache {
    entries: Mutex<HashMap<String, Kept>>,
}

impl Cache {
    fn get(&self, key: &str, now: DateTime<Utc>) -> Option<Kept> {
        let map = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        map.get(key)
            .filter(|(at, _)| (now - *at).num_seconds() < CACHE_SECONDS)
            .cloned()
    }

    fn put(&self, key: String, at: DateTime<Utc>, metrics: Vec<AnalyticsMetric>) {
        let mut map = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, (t, _)| (at - *t).num_seconds() < CACHE_SECONDS);
        map.insert(key, (at, metrics));
    }

    pub(crate) fn forget_channel(&self, channel_id: &str) {
        let mut map = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|k, _| !k.starts_with(&format!("{channel_id}:")));
    }
}

/// What a provider call came to, before it becomes an answer.
enum Outcome {
    Metrics(Vec<AnalyticsMetric>),
    Status(AnalyticsStatus, String),
}

/// `m` as a sentence: a capital first letter and a final full stop.
fn full_sentence(m: &str) -> String {
    let s = crate::error::sentence(m.trim());
    if s.ends_with(['.', '!', '?']) {
        s
    } else {
        format!("{s}.")
    }
}

/// What one statistics read is for.
#[derive(Debug, Clone, Copy)]
struct Read {
    /// Asked for again ("Check again", the refresh button): recorded
    /// permissions are checked with the platform too.
    refresh: bool,
    /// A post's statistics, not the channel's.
    post: bool,
}

fn day(d: DateTime<Utc>) -> String {
    d.format("%Y-%m-%d").to_string()
}

impl Posta {
    fn analytics_cache(&self) -> &Cache {
        &self.inner.analytics_cache
    }

    /// The hint for a provider's analytics sign-in choice.
    fn permission_hint(p: &dyn Provider) -> Option<PermissionHint> {
        let support = p.analytics()?;
        let key = support.option.clone()?;
        let label = p
            .oauth()
            .and_then(|s| s.optional_scopes.into_iter().find(|o| o.key == key))
            .map(|o| o.label)
            .unwrap_or_default();
        Some(PermissionHint {
            option: key,
            label,
            permissions: support.permissions,
        })
    }

    fn needs_permission_reason(
        p: &dyn Provider,
        missing: &[String],
        platform: Option<&str>,
    ) -> String {
        let name = p.info().name;
        let hint = Self::permission_hint(p);
        use crate::messages::Msg;
        let option = hint
            .as_ref()
            .filter(|h| !h.label.is_empty())
            .map(|h| h.label.clone());
        let permission = if missing.is_empty() {
            hint.map(|h| h.permissions.join(" and "))
                .unwrap_or_default()
        } else {
            missing.join(" and ")
        };
        let answer = platform.filter(|m| !m.is_empty()).map(str::to_string);
        // Platforms with no named statistics permission (Mastodon, a token
        // made without read access) get the first sentence.
        let platform = name;
        match (permission.is_empty(), option, answer) {
            (true, None, None) => Msg::StatsNotAllowed { platform },
            (true, None, Some(answer)) => Msg::StatsNotAllowedSaid { platform, answer },
            (true, Some(option), None) => Msg::StatsNotAllowedOption { platform, option },
            (true, Some(option), Some(answer)) => Msg::StatsNotAllowedOptionSaid {
                platform,
                option,
                answer,
            },
            (false, None, None) => Msg::StatsNeedPermission {
                permission,
                platform,
            },
            (false, None, Some(answer)) => Msg::StatsNeedPermissionSaid {
                permission,
                platform,
                answer,
            },
            (false, Some(option), None) => Msg::StatsNeedPermissionOption {
                permission,
                platform,
                option,
            },
            (false, Some(option), Some(answer)) => Msg::StatsNeedPermissionOptionSaid {
                permission,
                platform,
                option,
                answer,
            },
        }
        .to_string()
    }

    /// Calls `f` with fresh credentials, refreshing once on an expired
    /// token, and turns the failures into statuses.
    async fn run_analytics<F, Fut>(
        &self,
        p: &std::sync::Arc<dyn Provider>,
        channel_id: &str,
        read: Read,
        f: F,
    ) -> Result<Outcome>
    where
        F: Fn(crate::providers::ProviderContext, Secrets) -> Fut,
        Fut:
            std::future::Future<Output = std::result::Result<Vec<AnalyticsMetric>, AnalyticsError>>,
    {
        let name = p.info().name;
        let Some(secrets) = self.inner.secrets.get(channel_id)? else {
            return Ok(Outcome::Status(
                AnalyticsStatus::NeedsReconnect,
                format!(
                    "The sign-in for this {name} channel is missing. Reconnect it in Channels."
                ),
            ));
        };
        let needed = p.analytics().map(|s| s.permissions).unwrap_or_default();
        let mut missing = p.analytics_missing(&secrets, &needed);
        // "Check again": the list recorded at sign-in may be out of date (the
        // permission granted since, in another sign-in to the same app), so
        // the platform is asked again where it can be.
        if !missing.is_empty() && read.refresh {
            let ctx = self.provider_ctx(p.as_ref());
            match p.granted_now(&ctx, &secrets).await {
                Ok(Some(granted)) => {
                    let mut updated = secrets.clone();
                    updated.insert(
                        GRANTED_SCOPES.into(),
                        Value::Array(granted.into_iter().map(Value::String).collect()),
                    );
                    missing = p.analytics_missing(&updated, &needed);
                    if updated != secrets {
                        self.inner.secrets.set(channel_id, &updated)?;
                        self.changed();
                    }
                }
                Ok(None) => {}
                Err(e) => {
                    tracing::warn!(
                        "channel {channel_id}: could not ask for its permissions again: {e}"
                    );
                }
            }
        }
        if !missing.is_empty() {
            return Ok(Outcome::Status(
                AnalyticsStatus::NeedsPermission,
                Self::needs_permission_reason(p.as_ref(), &missing, None),
            ));
        }
        let mut secrets = match self.fresh_secrets(p, channel_id, secrets).await {
            Ok(s) => s,
            Err(e) => return self.analytics_failure(p.as_ref(), channel_id, read, e.into()),
        };
        let mut refreshed = false;
        loop {
            let ctx = self.provider_ctx(p.as_ref());
            match f(ctx, secrets.clone()).await {
                Ok(m) => return Ok(Outcome::Metrics(m)),
                Err(AnalyticsError::Provider(ProviderError::RefreshToken)) if !refreshed => {
                    refreshed = true;
                    secrets = match self.refreshed_secrets(p, channel_id, &secrets).await {
                        Ok(s) => s,
                        Err(e) => {
                            return self.analytics_failure(p.as_ref(), channel_id, read, e.into());
                        }
                    };
                }
                Err(e) => return self.analytics_failure(p.as_ref(), channel_id, read, e),
            }
        }
    }

    fn analytics_failure(
        &self,
        p: &dyn Provider,
        channel_id: &str,
        read: Read,
        e: AnalyticsError,
    ) -> Result<Outcome> {
        let name = p.info().name;
        Ok(match e {
            AnalyticsError::MissingPermission(m) => Outcome::Status(
                AnalyticsStatus::NeedsPermission,
                Self::needs_permission_reason(p, &[], Some(&m)),
            ),
            AnalyticsError::TryLater(m) => {
                Outcome::Status(AnalyticsStatus::TryLater, full_sentence(&m))
            }
            // A post: deleted or hidden on the platform. The channel: its
            // account is out of this sign-in's reach (unlinked from the Page,
            // access removed); a new sign-in is the way back, but posting is
            // left to find out for itself (the channel is not marked).
            AnalyticsError::Unreachable(m) if read.post => Outcome::Status(
                AnalyticsStatus::NotAvailable,
                crate::messages::Msg::StatsPostGone {
                    platform: name.clone(),
                    answer: m,
                }
                .to_string(),
            ),
            AnalyticsError::Unreachable(m) => Outcome::Status(
                AnalyticsStatus::NeedsReconnect,
                crate::messages::Msg::StatsAccountUnreachable {
                    platform: name.clone(),
                    answer: m,
                }
                .to_string(),
            ),
            AnalyticsError::NotAvailable(m) => {
                Outcome::Status(AnalyticsStatus::NotAvailable, full_sentence(&m))
            }
            AnalyticsError::Provider(ProviderError::Retryable(m)) => Outcome::Status(
                AnalyticsStatus::TryLater,
                crate::messages::Msg::AnalyticsUnreachable {
                    platform: name.clone(),
                    detail: m.into(),
                }
                .to_string(),
            ),
            AnalyticsError::Provider(ProviderError::RefreshToken) => {
                self.mark_reconnect(channel_id)?;
                Outcome::Status(
                    AnalyticsStatus::NeedsReconnect,
                    crate::messages::Msg::AnalyticsSignInExpired {
                        platform: name.clone(),
                    }
                    .to_string(),
                )
            }
            AnalyticsError::Provider(ProviderError::Disconnected(m)) => {
                self.mark_reconnect(channel_id)?;
                Outcome::Status(AnalyticsStatus::NeedsReconnect, full_sentence(&m))
            }
            AnalyticsError::Provider(e) => return Err(e.into()),
        })
    }

    /// The statistics of a channel over the last `days` days (one of
    /// `ProviderInfo.analytics.days`), as the platform reports them (Postiz
    /// `checkAnalytics`). A result is reused for an hour unless `refresh`.
    /// Platforms without analytics answer `notAvailable`.
    pub async fn channel_analytics(
        &self,
        channel_id: &str,
        days: u32,
        refresh: bool,
    ) -> Result<ChannelAnalytics> {
        let mut out = self.channel_analytics_of(channel_id, days, refresh).await?;
        out.reason_coded = crate::messages::recognise_opt(out.reason.as_deref());
        Ok(out)
    }

    async fn channel_analytics_of(
        &self,
        channel_id: &str,
        days: u32,
        refresh: bool,
    ) -> Result<ChannelAnalytics> {
        let ch = self.get_channel(channel_id).await?;
        let p = self.provider(&ch.provider)?;
        let now = self.now();
        let mut out = ChannelAnalytics {
            channel_id: ch.id.clone(),
            provider: ch.provider.clone(),
            days,
            status: AnalyticsStatus::Ok,
            reason: None,
            reason_coded: None,
            permission: None,
            metrics: Vec::new(),
            from: day(now - Duration::days(days as i64)),
            to: day(now),
            fetched_at: None,
            compares_previous: false,
        };
        let name = p.info().name;
        let Some(support) = p.analytics().filter(|s| !s.days.is_empty()) else {
            out.status = AnalyticsStatus::NotAvailable;
            out.reason = Some(p.analytics_unavailable().unwrap_or_else(|| {
                crate::messages::Msg::AnalyticsNotYet {
                    platform: name.clone(),
                }
                .to_string()
            }));
            return Ok(out);
        };
        if !support.days.contains(&days) {
            let list: Vec<String> = support.days.iter().map(u32::to_string).collect();
            return Err(crate::messages::Msg::AnalyticsDays {
                platform: name.clone(),
                days: list.join(", "),
            }
            .into());
        }
        out.compares_previous = support.previous_period;
        let key = format!("{}:{days}", ch.id);
        if !refresh && let Some((at, metrics)) = self.analytics_cache().get(&key, now) {
            out.metrics = metrics;
            out.fetched_at = Some(at);
            return Ok(out);
        }
        let current = self
            .run_analytics(
                &p,
                &ch.id,
                Read {
                    refresh,
                    post: false,
                },
                |ctx, s| {
                    let p = p.clone();
                    async move { p.channel_analytics(&ctx, &s, days, 0).await }
                },
            )
            .await?;
        let metrics = match current {
            Outcome::Metrics(m) => m,
            Outcome::Status(status, reason) => {
                out.status = status;
                out.reason = Some(reason);
                if status == AnalyticsStatus::NeedsPermission {
                    out.permission = Self::permission_hint(p.as_ref());
                }
                return Ok(out);
            }
        };
        // Postiz loads the period before only for the offered ranges and when
        // there is something to compare (integration.service.ts:948-963);
        // its failure leaves the comparison out.
        let previous = if support.previous_period && !metrics.is_empty() {
            match self
                .run_analytics(
                    &p,
                    &ch.id,
                    Read {
                        refresh: false,
                        post: false,
                    },
                    |ctx, s| {
                        let p = p.clone();
                        async move { p.channel_analytics(&ctx, &s, days, days).await }
                    },
                )
                .await
            {
                Ok(Outcome::Metrics(m)) => m,
                _ => Vec::new(),
            }
        } else {
            Vec::new()
        };
        let metrics = with_period_totals(metrics, &previous, days, now.date_naive());
        self.analytics_cache().put(key, now, metrics.clone());
        out.metrics = metrics;
        out.fetched_at = Some(now);
        Ok(out)
    }

    /// The statistics of one published post (Postiz `checkPostAnalytics`).
    /// Posts that are not published, replies and platforms without per-post
    /// statistics answer `notAvailable`. Reused for an hour unless `refresh`.
    pub async fn post_analytics(&self, post_id: &str, refresh: bool) -> Result<PostAnalytics> {
        let mut out = self.post_analytics_of(post_id, refresh).await?;
        out.reason_coded = crate::messages::recognise_opt(out.reason.as_deref());
        Ok(out)
    }

    async fn post_analytics_of(&self, post_id: &str, refresh: bool) -> Result<PostAnalytics> {
        let post = self.get_post(post_id).await?;
        let ch = self.get_channel(&post.channel_id).await?;
        let p = self.provider(&ch.provider)?;
        let name = p.info().name;
        let mut out = PostAnalytics {
            post_id: post.id.clone(),
            channel_id: ch.id.clone(),
            provider: ch.provider.clone(),
            status: AnalyticsStatus::NotAvailable,
            reason: None,
            reason_coded: None,
            permission: None,
            metrics: Vec::new(),
            fetched_at: None,
        };
        let not = |out: &mut PostAnalytics, why: String| {
            out.status = AnalyticsStatus::NotAvailable;
            out.reason = Some(why);
        };
        if !p.analytics().is_some_and(|s| s.posts) {
            let why = match p.analytics() {
                None => p.analytics_unavailable(),
                Some(_) => None,
            };
            not(
                &mut out,
                why.unwrap_or_else(|| {
                    crate::messages::Msg::PostAnalyticsNotYet {
                        platform: name.clone(),
                    }
                    .to_string()
                }),
            );
            return Ok(out);
        }
        if post.status != crate::types::PostStatus::Published {
            not(
                &mut out,
                crate::messages::Msg::StatsAfterPublish.to_string(),
            );
            return Ok(out);
        }
        if post.parent_id.is_some() {
            not(&mut out, crate::messages::Msg::StatsFirstPost.to_string());
            return Ok(out);
        }
        let Some(release) = self.stored_release(&post.id)? else {
            not(
                &mut out,
                crate::messages::Msg::StatsNoPostId {
                    platform: name.clone(),
                }
                .to_string(),
            );
            return Ok(out);
        };
        let key = format!("{}:post:{}", ch.id, post.id);
        let now = self.now();
        if !refresh && let Some((at, metrics)) = self.analytics_cache().get(&key, now) {
            out.status = AnalyticsStatus::Ok;
            out.metrics = metrics;
            out.fetched_at = Some(at);
            return Ok(out);
        }
        let outcome = self
            .run_analytics(
                &p,
                &ch.id,
                Read {
                    refresh,
                    post: true,
                },
                |ctx, s| {
                    let p = p.clone();
                    let release = release.clone();
                    async move { p.post_analytics(&ctx, &s, &release).await }
                },
            )
            .await?;
        match outcome {
            Outcome::Metrics(m) => {
                let m = with_period_totals(m, &[], 0, now.date_naive());
                self.analytics_cache().put(key, now, m.clone());
                out.status = AnalyticsStatus::Ok;
                out.metrics = m;
                out.fetched_at = Some(now);
            }
            Outcome::Status(status, reason) => {
                out.status = status;
                out.reason = Some(reason);
                if status == AnalyticsStatus::NeedsPermission {
                    out.permission = Self::permission_hint(p.as_ref());
                }
            }
        }
        Ok(out)
    }

    /// The platform's id for a published post (`release_id`, url, meta).
    fn stored_release(&self, post_id: &str) -> Result<Option<Release>> {
        self.db(|c| {
            let row: Option<(Option<String>, Option<String>, Option<String>)> = c
                .query_row(
                    "SELECT release_id, release_url, release_meta FROM posts WHERE id = ?1",
                    params![post_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            Ok(row.and_then(|(rid, url, meta)| {
                rid.filter(|r| !r.is_empty()).map(|rid| Release {
                    id: rid,
                    url: url.unwrap_or_default(),
                    meta: meta
                        .and_then(|m| serde_json::from_str(&m).ok())
                        .unwrap_or(Value::Null),
                })
            }))
        })
    }

    /// Forgets the kept statistics of a channel (after a reconnect, so a new
    /// permission shows at once).
    pub fn forget_analytics(&self, channel_id: &str) {
        self.analytics_cache().forget_channel(channel_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pts(v: &[f64]) -> Vec<AnalyticsPoint> {
        v.iter()
            .enumerate()
            .map(|(i, v)| AnalyticsPoint {
                date: format!("2026-01-{:02}", i + 1),
                value: *v,
            })
            .collect()
    }

    #[test]
    fn period_totals_follow_postiz() {
        let today = NaiveDate::from_ymd_opt(2026, 1, 31).unwrap();
        let cur = vec![
            AnalyticsMetric::new("Views", Aggregation::Sum, pts(&[1.0, 2.0, 3.0])),
            AnalyticsMetric::new("Reach", Aggregation::Average, pts(&[1.0, 2.0])),
            AnalyticsMetric::new("Followers", Aggregation::Latest, pts(&[10.0, 12.0])),
        ];
        let prev = vec![AnalyticsMetric::new(
            "Views",
            Aggregation::Sum,
            pts(&[1.0, 1.0, 1.0, 5.0]),
        )];
        let out = with_period_totals(cur, &prev, 7, today);
        assert_eq!(out[0].total, Some(6.0));
        // Same number of days compared: 1 + 1 + 1.
        assert_eq!(out[0].previous.as_ref().unwrap().total, 3.0);
        assert_eq!(out[0].previous.as_ref().unwrap().from, "2026-01-17");
        assert_eq!(out[0].previous.as_ref().unwrap().to, "2026-01-24");
        assert_eq!(out[1].total, Some(1.5));
        assert!(out[1].previous.is_none());
        assert_eq!(out[2].total, Some(12.0));
    }

    #[test]
    fn lacking_reads_the_granted_list() {
        let mut s = Secrets::new();
        let need = vec!["read_insights".to_string()];
        assert!(lacking_granted(&s, &need).is_empty());
        s.insert(
            GRANTED_SCOPES.into(),
            serde_json::json!(["pages_show_list"]),
        );
        assert_eq!(lacking_granted(&s, &need), need);
        s.insert(GRANTED_SCOPES.into(), serde_json::json!(["read_insights"]));
        assert!(lacking_granted(&s, &need).is_empty());
    }
}
