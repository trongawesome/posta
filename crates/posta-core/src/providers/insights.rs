//! Shared code for reading statistics (analytics) from platforms: one
//! request without retries and its error classes, Postiz's `toBreakdown`,
//! and Instagram's insights, which both Instagram providers use (Postiz has
//! one implementation too: `instagram.provider.ts` `analytics` and
//! `postAnalytics`, which `instagram.standalone.provider.ts:321-347` calls
//! with `graph.instagram.com`).
//!
//! Postiz line numbers below are from
//! `reference/postiz-app/libraries/nestjs-libraries/src/integrations/social/`.

use chrono::{DateTime, Duration, Utc};
use serde_json::{Value, json};

use super::ProviderError;
use super::http::{Classified, Classifier, HttpClient, platform_message};
use super::instagram::TokenIn;
use crate::analytics::{
    Aggregation, AnalyticsBreakdown, AnalyticsError, AnalyticsMetric, AnalyticsPoint, BreakdownPart,
};

/// What a platform's error body means for statistics, before the
/// provider's publishing classifier is asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Permission,
    RateLimit,
    /// The sign-in can't reach the object asked about (it was deleted, or
    /// the account is no longer reachable with this sign-in).
    Unreachable,
}

/// Looks at an error body (and status) for the statistics-specific classes.
pub(crate) type Pre = fn(&str, u16) -> Option<Kind>;

/// Meta's Graph API errors (Facebook and both Instagram routes).
///
/// - Rate limits: HTTP 429, or error codes 4 (app), 17 (user), 32 (Page),
///   613 and 80001-80009 (business use case limits) from Meta's "Graph API
///   rate limiting" page.
/// - Permissions: codes 10 and 200-299 ("Permission denied" range in Meta's
///   error reference), or a message about a permission, except token errors
///   (code 190), which the provider classifier turns into a reconnect.
/// - Unreachable: code 100 subcode 33, "Unsupported get request. Object with
///   ID ... does not exist, cannot be loaded due to missing permissions, or
///   does not support this operation". Meta's catch-all for an object this
///   sign-in can't see (deleted, unlinked from the Page, access removed); it
///   names permissions without one missing, so it is not `Permission`.
pub(crate) fn meta_pre(body: &str, status: u16) -> Option<Kind> {
    let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let code = v["error"]["code"].as_i64().unwrap_or(-1);
    if status == 429 || matches!(code, 4 | 17 | 32 | 613 | 80001..=80009) {
        return Some(Kind::RateLimit);
    }
    if code == 190 {
        return None;
    }
    let message = v["error"]["message"]
        .as_str()
        .unwrap_or_default()
        .to_lowercase();
    let subcode = v["error"]["error_subcode"].as_i64().unwrap_or(-1);
    if code == 100 && (subcode == 33 || message.contains("does not exist, cannot be loaded")) {
        return Some(Kind::Unreachable);
    }
    if code == 10 || (200..300).contains(&code) || message.contains("permission") {
        return Some(Kind::Permission);
    }
    None
}

/// TikTok's API errors (`error.code`): `scope_not_authorized` and
/// `scope_permission_missed` are permissions, `rate_limit_exceeded` (or HTTP
/// 429) a rate limit. `access_token_invalid` is left to `tiktok::classify`
/// (a refresh).
pub(crate) fn tiktok_pre(body: &str, status: u16) -> Option<Kind> {
    if status == 429 || body.contains("rate_limit_exceeded") {
        return Some(Kind::RateLimit);
    }
    if body.contains("scope_not_authorized") || body.contains("scope_permission_missed") {
        return Some(Kind::Permission);
    }
    None
}

/// Turns an error answer into an [`AnalyticsError`]: the statistics classes
/// first (`pre`), then the provider's own classifier, as publishing does.
pub(crate) fn error_of(
    platform: &str,
    pre: Pre,
    classify: Classifier,
    body: &str,
    status: u16,
) -> AnalyticsError {
    match pre(body, status) {
        Some(Kind::RateLimit) => {
            return AnalyticsError::TryLater(format!(
                "{platform} is limiting how often Posta can read statistics. Try again in a few minutes"
            ));
        }
        Some(Kind::Permission) => {
            return AnalyticsError::MissingPermission(platform_message(body));
        }
        Some(Kind::Unreachable) => {
            return AnalyticsError::Unreachable(platform_message(body));
        }
        None => {}
    }
    match classify(if body.is_empty() { "{}" } else { body }, status) {
        Some(Classified::Disconnect(m)) => ProviderError::Disconnected(m).into(),
        Some(Classified::RefreshToken(_)) => ProviderError::RefreshToken.into(),
        Some(Classified::Retry(m) | Classified::Unclear(m)) => AnalyticsError::TryLater(m),
        Some(Classified::BadBody(m)) => ProviderError::BadBody(m).into(),
        None if status == 401 => ProviderError::RefreshToken.into(),
        None if status >= 500 => AnalyticsError::TryLater(format!(
            "{platform} had a temporary problem (HTTP {status}). Try again in a few minutes"
        )),
        None => ProviderError::BadBody(format!(
            "{platform} refused the statistics request: {}",
            platform_message(body)
        ))
        .into(),
    }
}

/// One read: no retries; a non-2xx answer becomes an [`AnalyticsError`].
pub(crate) async fn read<F>(
    http: &HttpClient,
    platform: &str,
    pre: Pre,
    classify: Classifier,
    build: F,
) -> Result<Value, AnalyticsError>
where
    F: FnOnce(&reqwest::Client) -> reqwest::RequestBuilder,
{
    let resp = http.send_once(build).await?;
    let text = resp.text();
    if !(200..300).contains(&resp.status) {
        return Err(error_of(platform, pre, classify, &text, resp.status));
    }
    serde_json::from_str(&text).map_err(|e| {
        ProviderError::BadBody(format!("unexpected statistics answer from {platform}: {e}")).into()
    })
}

/// A request whose failure (other than access and rate limits) leaves the
/// metric out, as Postiz's `.catch(() => [])` does.
pub(crate) fn soft(r: Result<Value, AnalyticsError>) -> Result<Value, AnalyticsError> {
    match r {
        Ok(v) => Ok(v),
        Err(AnalyticsError::Provider(ProviderError::BadBody(_))) => Ok(json!({ "data": [] })),
        Err(e) => Err(e),
    }
}

/// `YYYY-MM-DD`.
pub(crate) fn ymd(d: DateTime<Utc>) -> String {
    d.format("%Y-%m-%d").to_string()
}

/// The day of a Graph `end_time` (`2026-12-09T08:00:00+0000`), as Postiz's
/// `dayjs(v.end_time).format('YYYY-MM-DD')` (in UTC here).
pub(crate) fn end_day(v: &Value) -> String {
    v["end_time"]
        .as_str()
        .map(|s| s.chars().take(10).collect())
        .unwrap_or_default()
}

/// A number from a JSON value; objects (Meta's paid/organic splits) are
/// summed, as Postiz's `sumValue` (facebook.provider.ts:1277-1286).
pub(crate) fn number(v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        Value::String(s) => s.parse().unwrap_or(0.0),
        Value::Object(o) => o.values().map(number).sum(),
        _ => 0.0,
    }
}

/// lodash `upperFirst(lowerCase(key))`: words split on `_`, `-`, spaces
/// and lower-to-upper case changes, lower case, first letter capital.
pub(crate) fn sentence_case(key: &str) -> String {
    let mut words: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut prev_lower = false;
    for c in key.chars() {
        if c == '_' || c == '-' || c.is_whitespace() {
            if !cur.is_empty() {
                words.push(std::mem::take(&mut cur));
            }
            prev_lower = false;
            continue;
        }
        if c.is_uppercase() && prev_lower && !cur.is_empty() {
            words.push(std::mem::take(&mut cur));
        }
        prev_lower = c.is_lowercase() || c.is_ascii_digit();
        cur.extend(c.to_lowercase());
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    let s = words.join(" ");
    crate::error::sentence(&s)
}

/// Postiz `toBreakdown` (social.abstract.ts:265-315): a `{key: count}` split
/// as one breakdown. Keys are renamed with `names` (looked up in lower case)
/// or sentence cased; the named parts come first, in `names` order and 0
/// when missing, then the rest in the platform's order. Past 6 parts the
/// smallest fold into "Other". Nothing above 0 gives no breakdown.
pub(crate) fn to_breakdown(
    label: &str,
    values: &[(String, f64)],
    names: &[(&str, &str)],
) -> Vec<AnalyticsBreakdown> {
    let mut parts: Vec<(String, f64)> = Vec::new();
    let mut add = |name: String, v: f64| match parts.iter_mut().find(|(n, _)| *n == name) {
        Some(p) => p.1 += v,
        None => parts.push((name, v)),
    };
    for (_, name) in names {
        add((*name).to_string(), 0.0);
    }
    for (key, v) in values {
        let lower = key.to_lowercase();
        let name = names
            .iter()
            .find(|(k, _)| *k == lower)
            .map(|(_, n)| (*n).to_string())
            .unwrap_or_else(|| sentence_case(key));
        add(name, *v);
    }
    if !parts.iter().any(|(_, v)| *v > 0.0) {
        return Vec::new();
    }
    if parts.len() > 6 {
        let mut ranked: Vec<&(String, f64)> = parts.iter().filter(|(n, _)| n != "Other").collect();
        ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        let keep: Vec<String> = ranked.iter().take(5).map(|(n, _)| n.clone()).collect();
        let other: f64 = parts
            .iter()
            .filter(|(n, _)| !keep.contains(n))
            .map(|(_, v)| v)
            .sum();
        parts.retain(|(n, _)| keep.contains(n));
        parts.push(("Other".into(), other));
    }
    vec![AnalyticsBreakdown {
        label: label.into(),
        values: parts
            .into_iter()
            .map(|(label, value)| BreakdownPart { label, value })
            .collect(),
    }]
}

/// `{key: number}` from a JSON object.
pub(crate) fn pairs(v: &Value) -> Vec<(String, f64)> {
    v.as_object()
        .map(|o| o.iter().map(|(k, v)| (k.clone(), number(v))).collect())
        .unwrap_or_default()
}

// ------------------------------------------------------------- Instagram

/// Instagram's insights calls for one account, on either host:
/// graph.instagram.com with a Bearer token (Instagram Login) or
/// graph.facebook.com with the Page token in the query (Facebook Login).
pub(crate) struct IgInsights<'a> {
    pub http: &'a HttpClient,
    /// `https://<host>/<version>`.
    pub base: String,
    pub token: String,
    pub token_in: TokenIn,
    pub classify: Classifier,
    /// The Instagram professional account id.
    pub ig_user: String,
}

/// Postiz `setTitle` (instagram.provider.ts:1252-1303).
fn ig_title(name: &str) -> String {
    match name {
        "likes" => "Likes",
        "followers" => "Followers",
        "reach" => "Reach",
        "follower_count" => "Follower Count",
        "views" => "Views",
        "comments" => "Comments",
        "shares" => "Shares",
        "saves" => "Saves",
        "replies" => "Replies",
        "reposts" => "Reposts",
        "total_interactions" => "Interactions",
        "accounts_engaged" => "Accounts Engaged",
        _ => "",
    }
    .into()
}

/// Postiz `breakdownValues` (instagram.provider.ts:1461-1470): the first
/// breakdown's `{dimension value: count}`.
fn breakdown_values(metric: &Value) -> Vec<(String, f64)> {
    metric["total_value"]["breakdowns"][0]["results"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|r| {
                    (
                        r["dimension_values"][0]
                            .as_str()
                            .unwrap_or_default()
                            .to_string(),
                        number(&r["value"]),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

fn data(v: &Value) -> Vec<Value> {
    v["data"].as_array().cloned().unwrap_or_default()
}

impl IgInsights<'_> {
    async fn get(&self, path: &str, query: &[(&str, String)]) -> Result<Value, AnalyticsError> {
        let url = format!("{}/{path}", self.base);
        let token = self.token.clone();
        let token_in = self.token_in;
        read(self.http, "Instagram", meta_pre, self.classify, |c| {
            let r = c.get(&url).query(query);
            match token_in {
                TokenIn::Bearer => r.bearer_auth(&token),
                TokenIn::Query => r.query(&[("access_token", token.as_str())]),
            }
        })
        .await
    }

    fn user(&self) -> Result<&str, AnalyticsError> {
        if self.ig_user.is_empty() {
            Err(ProviderError::Disconnected(
                "the stored Instagram sign-in has no account; reconnect the channel".into(),
            )
            .into())
        } else {
            Ok(&self.ig_user)
        }
    }

    /// Postiz `analytics` (instagram.provider.ts:1310-1459). The window ends
    /// at the start of the day `offset` days ago and is `days` long.
    pub(crate) async fn account(
        &self,
        now: DateTime<Utc>,
        days: u32,
        offset: u32,
    ) -> Result<Vec<AnalyticsMetric>, AnalyticsError> {
        let user = self.user()?.to_string();
        let path = format!("{user}/insights");
        let end = now - Duration::days(offset as i64);
        let until = end
            .date_naive()
            .and_hms_opt(0, 0, 0)
            .map(|d| d.and_utc().timestamp())
            .unwrap_or_default()
            .to_string();
        let since = (end - Duration::days(days as i64)).timestamp().to_string();
        let end_date = ymd(end);
        let q = |extra: &[(&'static str, &str)]| -> Vec<(&'static str, String)> {
            let mut v: Vec<(&'static str, String)> = vec![
                ("period", "day".into()),
                ("since", since.clone()),
                ("until", until.clone()),
            ];
            v.extend(extra.iter().map(|(k, val)| (*k, (*val).to_string())));
            v
        };

        // 1326-1328: daily series.
        let series = self
            .get(&path, &q(&[("metric", "follower_count,reach")]))
            .await?;
        // 1330-1335: period totals.
        let totals = self
            .get(
                &path,
                &q(&[
                    ("metric_type", "total_value"),
                    ("metric", "likes,views,comments,shares,saves,replies"),
                ]),
            )
            .await?;
        // 1337-1345: newer metrics, which never fail the answer.
        let more = self
            .get(
                &path,
                &q(&[
                    ("metric_type", "total_value"),
                    ("metric", "accounts_engaged,reposts,total_interactions"),
                ]),
            )
            .await
            .unwrap_or(Value::Null);

        let mut out: Vec<AnalyticsMetric> = Vec::new();
        for d in data(&series) {
            let name = d["name"].as_str().unwrap_or_default();
            let points = d["values"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .map(|v| AnalyticsPoint {
                            date: end_day(v),
                            value: number(&v["value"]),
                        })
                        .collect()
                })
                .unwrap_or_default();
            // 1381-1382: reach counts unique accounts per day.
            let agg = if name == "reach" {
                Aggregation::Average
            } else {
                Aggregation::Sum
            };
            out.push(AnalyticsMetric::new(&ig_title(name), agg, points));
        }
        for d in data(&totals).into_iter().chain(data(&more)) {
            let name = d["name"].as_str().unwrap_or_default();
            out.push(AnalyticsMetric::single(
                &ig_title(name),
                Aggregation::Sum,
                &end_date,
                number(&d["total_value"]["value"]),
            ));
        }

        // 1347-1374: each split asked on its own, never failing the answer.
        let split = |metrics: &'static str, by: &'static str| {
            let q = q(&[
                ("metric_type", "total_value"),
                ("metric", metrics),
                ("breakdown", by),
            ]);
            let path = path.clone();
            async move {
                self.get(&path, &q)
                    .await
                    .map(|v| data(&v))
                    .unwrap_or_default()
            }
        };
        let (by_type, reach_by_follow, views_by_follow) = tokio::join!(
            split(
                "views,reach,total_interactions,likes,comments,shares,saves",
                "media_product_type"
            ),
            split("reach", "follow_type"),
            split("views", "follower_type"),
        );
        // 1398-1456: each split goes inside the card of its metric; the
        // content type split creates a card its plain request didn't return.
        let mut add = |list: Vec<Value>, label: &str, names: &[(&str, &str)], create: bool| {
            for d in list {
                let title = ig_title(d["name"].as_str().unwrap_or_default());
                let b = to_breakdown(label, &breakdown_values(&d), names);
                let idx = match out.iter().position(|m| m.label == title) {
                    Some(i) => Some(i),
                    None if create => {
                        out.push(AnalyticsMetric::single(
                            &title,
                            Aggregation::Sum,
                            &end_date,
                            number(&d["total_value"]["value"]),
                        ));
                        Some(out.len() - 1)
                    }
                    None => None,
                };
                if let Some(i) = idx {
                    out[i].breakdowns.extend(b);
                }
            }
        };
        add(
            by_type,
            "Content type",
            &[
                ("post", "Posts"),
                ("carousel_container", "Carousels"),
                ("reel", "Reels"),
                ("reels", "Reels"),
                ("story", "Stories"),
                ("ad", "Ads"),
            ],
            true,
        );
        let followers = [("follower", "Followers"), ("non_follower", "Non-followers")];
        add(reach_by_follow, "Audience", &followers, false);
        add(views_by_follow, "Audience", &followers, false);
        out.retain(|m| !m.label.is_empty());
        Ok(out)
    }

    /// Postiz `postAnalytics` (instagram.provider.ts:1529-1735).
    pub(crate) async fn media(
        &self,
        now: DateTime<Utc>,
        media_id: &str,
    ) -> Result<Vec<AnalyticsMetric>, AnalyticsError> {
        let today = ymd(now);
        let kind = self
            .get(media_id, &[("fields", "media_product_type".into())])
            .await?;
        let kind = kind["media_product_type"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let path = format!("{media_id}/insights");
        let load = |metrics: &str, breakdown: Option<&str>| {
            let mut q = vec![("metric", metrics.to_string())];
            if let Some(b) = breakdown {
                q.push(("breakdown", b.to_string()));
            }
            let path = path.clone();
            async move { self.get(&path, &q).await }
        };
        // 1559-1575: each media type supports different metrics.
        let base = "views,reach,saved,likes,comments,shares";
        let extra = match kind.as_str() {
            "REELS" => {
                "reposts,total_interactions,ig_reels_avg_watch_time,ig_reels_video_view_total_time,reels_skip_rate"
            }
            "STORY" => "replies,total_interactions,follows,profile_visits,navigation",
            _ => "reposts,total_interactions,follows,profile_visits",
        };
        // 1577-1608: the metric each type splits by action.
        type Split = (
            &'static str,
            &'static str,
            &'static str,
            &'static [(&'static str, &'static str)],
        );
        let split: Option<Split> = match kind.as_str() {
            "STORY" => Some((
                "navigation",
                "story_navigation_action_type",
                "Story Navigation",
                &[
                    ("tap_forward", "Tap forward"),
                    ("tap_back", "Tap back"),
                    ("tap_exit", "Exit"),
                    ("swipe_forward", "Swipe forward"),
                ],
            )),
            "REELS" => None,
            _ => Some((
                "profile_activity",
                "action_type",
                "Profile Activity",
                &[
                    ("bio_link_clicked", "Bio link"),
                    ("call", "Call"),
                    ("email", "Email"),
                    ("text", "Text"),
                    ("direction", "Directions"),
                    ("other", "Other"),
                ],
            )),
        };
        // 1610-1616: a story that rejects the base set gets a smaller one.
        let mut base_data = data(&soft(load(base, None).await)?);
        if base_data.is_empty() && kind == "STORY" {
            base_data = data(&soft(load("views,reach,shares", None).await)?);
        }
        let extra_data = load(extra, None)
            .await
            .map(|v| data(&v))
            .unwrap_or_default();
        let split_data = match split {
            Some((metric, by, _, _)) => load(metric, Some(by))
                .await
                .map(|v| data(&v))
                .unwrap_or_default(),
            None => Vec::new(),
        };

        let mut out: Vec<AnalyticsMetric> = Vec::new();
        for m in base_data.into_iter().chain(extra_data) {
            let value = if m["values"].is_array() {
                m["values"][0]["value"].clone()
            } else {
                m["total_value"]["value"].clone()
            };
            if value.is_null() {
                continue;
            }
            let mut total = number(&value);
            let mut percent = false;
            // 1640-1695.
            let label = match m["name"].as_str().unwrap_or_default() {
                "views" => "Views",
                "reach" => "Reach",
                "engagement" => "Engagement",
                "saved" => "Saves",
                "likes" => "Likes",
                "comments" => "Comments",
                "shares" => "Shares",
                "reposts" => "Reposts",
                "total_interactions" => "Interactions",
                "follows" => "Follows",
                "profile_visits" => "Profile Visits",
                "replies" => "Replies",
                "navigation" => "Story Navigation",
                "ig_reels_avg_watch_time" => {
                    total = (total / 1000.0).round();
                    "Average Seconds Watched"
                }
                "ig_reels_video_view_total_time" => {
                    total = (total / 60000.0).round();
                    "Minutes Watched"
                }
                "reels_skip_rate" => {
                    percent = true;
                    "Skip Rate"
                }
                _ => "",
            };
            if label.is_empty() {
                continue;
            }
            let mut metric = AnalyticsMetric::single(label, Aggregation::Sum, &today, total);
            metric.percent = percent;
            out.push(metric);
        }
        // 1709-1728: the split goes inside its metric's card, created when
        // the metric is only asked with the breakdown.
        if let Some((_, _, label, names)) = split {
            for m in split_data {
                let b = to_breakdown("Action", &breakdown_values(&m), names);
                if b.is_empty() {
                    continue;
                }
                match out.iter_mut().find(|c| c.label == label) {
                    Some(card) => card.breakdowns.extend(b),
                    None => {
                        let mut card = AnalyticsMetric::single(
                            label,
                            Aggregation::Sum,
                            &today,
                            number(&m["total_value"]["value"]),
                        );
                        card.breakdowns = b;
                        out.push(card);
                    }
                }
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breakdown_follows_postiz() {
        let b = to_breakdown(
            "Reaction",
            &[
                ("like".into(), 3.0),
                ("love".into(), 1.0),
                ("weird_one".into(), 2.0),
            ],
            &[("like", "Like"), ("love", "Love"), ("wow", "Wow")],
        );
        let labels: Vec<&str> = b[0].values.iter().map(|p| p.label.as_str()).collect();
        assert_eq!(labels, ["Like", "Love", "Wow", "Weird one"]);
        assert!(to_breakdown("X", &[("a".into(), 0.0)], &[]).is_empty());
        let many: Vec<(String, f64)> = (1..=8).map(|i| (format!("k{i}"), i as f64)).collect();
        let b = to_breakdown("X", &many, &[]);
        assert_eq!(b[0].values.len(), 6);
        assert_eq!(b[0].values[5].label, "Other");
        assert_eq!(b[0].values[5].value, 1.0 + 2.0 + 3.0);
    }

    #[test]
    fn sentence_case_like_lodash() {
        assert_eq!(sentence_case("bio_link_clicked"), "Bio link clicked");
        assert_eq!(sentence_case("link clicks"), "Link clicks");
        assert_eq!(sentence_case("photoView"), "Photo view");
    }

    #[test]
    fn meta_classes() {
        assert_eq!(
            meta_pre(
                r#"{"error":{"code":10,"message":"(#10) Application does not have permission for this action"}}"#,
                400
            ),
            Some(Kind::Permission)
        );
        assert_eq!(
            meta_pre(r#"{"error":{"code":4}}"#, 400),
            Some(Kind::RateLimit)
        );
        assert_eq!(
            meta_pre(
                r#"{"error":{"code":190,"message":"Error validating access token: permission"}}"#,
                400
            ),
            None
        );
        assert_eq!(meta_pre("{}", 429), Some(Kind::RateLimit));
        // Meta's catch-all names permissions, but none is missing.
        assert_eq!(
            meta_pre(
                r#"{"error":{"code":100,"error_subcode":33,"message":"Unsupported get request. Object with ID '17841401281463454' does not exist, cannot be loaded due to missing permissions, or does not support this operation."}}"#,
                400
            ),
            Some(Kind::Unreachable)
        );
        assert_eq!(
            meta_pre(
                r#"{"error":{"code":100,"message":"(#100) This endpoint requires the 'read_insights' permission"}}"#,
                400
            ),
            Some(Kind::Permission)
        );
    }
}
