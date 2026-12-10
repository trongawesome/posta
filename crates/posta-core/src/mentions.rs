//! Mention search (addition 0.6), ported from Postiz's
//! `POST /integrations/mentions` (integrations.controller.ts:332-382):
//! accounts found before on the platform whose name or handle contains the
//! query (the `mentions` table), then what the provider's `mention` returns
//! now, without duplicates; what the provider found is kept for next time.
//!
//! Differences from Postiz, each to keep a person's typing responsive:
//! the result is capped at [`MAX_MENTION_RESULTS`] (Postiz: 100 cached plus
//! the live answer), a query shorter than [`MIN_MENTION_QUERY`] characters
//! returns nothing without asking the platform (Postiz's editor does the
//! same check), and a platform failure comes back as a plain sentence in
//! `MentionSearch.message` next to the cached accounts (Postiz logs it and
//! returns the cached ones).

use rusqlite::params;

use crate::providers::ProviderError;
use crate::types::{MentionCandidate, MentionSearch};
use crate::{Error, Posta, Result};

/// Most accounts one search returns.
pub const MAX_MENTION_RESULTS: usize = 10;
/// Fewest characters (after a leading `@`) a query needs before anything is
/// searched (Postiz `mention.component.tsx`: `query.length < 2`).
pub const MIN_MENTION_QUERY: usize = 2;

/// The query as searched: trimmed, without one leading `@`.
pub fn clean_query(query: &str) -> &str {
    let q = query.trim();
    q.strip_prefix('@').unwrap_or(q).trim()
}

impl Posta {
    /// Accounts to mention on `channel_id`'s platform that match `query`.
    /// Fails only when the channel or its platform's search doesn't exist;
    /// trouble reaching the platform is reported in `message`.
    pub async fn search_mentions(&self, channel_id: &str, query: &str) -> Result<MentionSearch> {
        let ch = self.get_channel(channel_id).await?;
        let p = self.provider(&ch.provider)?;
        let name = p.info().name;
        if !p.searches_mentions() {
            return Err(Error::Invalid(p.mention_hint().unwrap_or_else(|| {
                format!("Posta can't search {name} accounts to mention")
            })));
        }
        let q = clean_query(query);
        if q.chars().count() < MIN_MENTION_QUERY {
            return Ok(MentionSearch::default());
        }
        let platform = ch.provider.clone();
        let cached = self.cached_mentions(&platform, q)?;

        let live = self.live_mentions(&p, channel_id, q).await;
        let (found, message) = match live {
            Ok(found) => (found, None),
            Err(ProviderError::Disconnected(m)) => {
                self.mark_reconnect(channel_id)?;
                let m = full_sentence(&m);
                let m = if m.to_lowercase().contains("reconnect") {
                    m
                } else {
                    format!("{m} Reconnect the channel in Channels to search again.")
                };
                (Vec::new(), Some(m))
            }
            Err(ProviderError::RefreshToken) => (
                Vec::new(),
                Some(format!(
                    "The {name} sign-in for this channel has expired. Reconnect it in Channels to search again."
                )),
            ),
            Err(
                ProviderError::BadBody(m)
                | ProviderError::Retryable(m)
                | ProviderError::Unknown(m)
                | ProviderError::MediaHostRequired(m),
            ) => (Vec::new(), Some(full_sentence(&friendly(&name, &m)))),
        };
        if !found.is_empty() {
            self.remember_mentions(&platform, &found)?;
        }

        let mut items: Vec<MentionCandidate> = Vec::new();
        for c in cached.into_iter().chain(found) {
            if c.id.is_empty() || c.label.is_empty() || items.iter().any(|x| x.id == c.id) {
                continue;
            }
            items.push(c);
            if items.len() == MAX_MENTION_RESULTS {
                break;
            }
        }
        Ok(MentionSearch { items, message })
    }

    /// The provider's search with the stored sign-in, renewed once if the
    /// platform says it expired.
    async fn live_mentions(
        &self,
        p: &std::sync::Arc<dyn crate::providers::Provider>,
        channel_id: &str,
        q: &str,
    ) -> std::result::Result<Vec<MentionCandidate>, ProviderError> {
        let secrets = self
            .inner
            .secrets
            .get(channel_id)
            .map_err(|e| ProviderError::Retryable(format!("could not read the sign-in: {e}")))?
            .ok_or_else(|| {
                ProviderError::Disconnected("the channel's sign-in is missing".into())
            })?;
        // A renewal that fails for any reason but a passing one means the
        // channel needs reconnecting, as for publishing
        // (`scheduler::refresh_failure`).
        let renewal_failed = |e: ProviderError| match e {
            ProviderError::Retryable(m) => ProviderError::Retryable(m),
            _ => ProviderError::Disconnected("the sign-in expired and couldn't be renewed".into()),
        };
        let mut secrets = self
            .fresh_secrets(p, channel_id, secrets)
            .await
            .map_err(renewal_failed)?;
        let ctx = self.provider_ctx(p.as_ref());
        let mut refreshed = false;
        loop {
            match p.search_mentions(&ctx, &secrets, q).await {
                Err(ProviderError::RefreshToken) if !refreshed => {
                    refreshed = true;
                    secrets = self
                        .refreshed_secrets(p, channel_id, &secrets)
                        .await
                        .map_err(renewal_failed)?;
                }
                r => return r,
            }
        }
    }

    /// Accounts found before on `platform` whose label or id contains `q`,
    /// ignoring case, by label.
    fn cached_mentions(&self, platform: &str, q: &str) -> Result<Vec<MentionCandidate>> {
        let like = format!(
            "%{}%",
            q.to_lowercase()
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_")
        );
        self.db(|c| {
            let mut st = c.prepare(
                "SELECT id, label, handle, avatar_url FROM mention_cache
                 WHERE platform = ?1
                   AND (lower(label) LIKE ?2 ESCAPE '\\' OR lower(id) LIKE ?2 ESCAPE '\\')
                 ORDER BY label COLLATE NOCASE LIMIT ?3",
            )?;
            let rows = st
                .query_map(params![platform, like, MAX_MENTION_RESULTS as i64], |r| {
                    Ok(MentionCandidate {
                        id: r.get(0)?,
                        label: r.get(1)?,
                        handle: r.get(2)?,
                        avatar_url: r.get(3)?,
                    })
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// Keeps what a search found (newest details win).
    fn remember_mentions(&self, platform: &str, found: &[MentionCandidate]) -> Result<()> {
        let now = crate::db::ts(self.now());
        self.db(|c| {
            for m in found
                .iter()
                .filter(|m| !m.id.is_empty() && !m.label.is_empty())
            {
                c.execute(
                    "INSERT INTO mention_cache (platform, id, label, handle, avatar_url, found_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                     ON CONFLICT (platform, id) DO UPDATE SET
                       label = excluded.label, handle = excluded.handle,
                       avatar_url = excluded.avatar_url, found_at = excluded.found_at",
                    params![platform, m.id, m.label, m.handle, m.avatar_url, now],
                )?;
            }
            Ok(())
        })
    }
}

/// `m` capitalized and ending with a full stop.
fn full_sentence(m: &str) -> String {
    let s = crate::error::sentence(m.trim());
    if s.ends_with(['.', '!', '?']) {
        s
    } else {
        format!("{s}.")
    }
}

/// A transport failure in words a person reads while typing.
fn friendly(platform: &str, m: &str) -> String {
    if m.starts_with("could not reach the platform") {
        format!("Couldn't reach {platform}. Check the internet connection and try again")
    } else {
        m.to_string()
    }
}
