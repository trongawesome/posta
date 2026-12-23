//! A provider that uploads in pieces and lets its platform hold a post until
//! its time, against a "server" kept in memory: it stores what it received,
//! can go offline, and can lose the answer to a request it carried out.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use posta_core::providers::{
    Abandoned, AccountDetails, Connected, HeldResult, HeldState, OutgoingPost, PendingCheck,
    Provider, ProviderContext, ProviderError, PublishResult, Release, Secrets, UploadProgress,
};
use posta_core::*;
use serde_json::{Value, json};

pub const PIECE: u64 = 8_388_608;
pub const TOTAL: u64 = 20_000_000;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Video {
    pub text: String,
    pub publish_at: Option<DateTime<Utc>>,
    pub public: bool,
}

impl Video {
    pub fn is_public(&self, now: DateTime<Utc>) -> bool {
        self.public || self.publish_at.is_some_and(|t| t <= now)
    }
}

#[derive(Debug, Default)]
pub struct Session {
    pub received: u64,
    pub video: Option<String>,
    /// Stopped for good.
    pub closed: bool,
    details: Video,
}

#[derive(Default)]
pub struct Server {
    pub offline: bool,
    /// The sign-in is refused.
    pub signed_out: bool,
    /// The next piece is stored, but its answer is lost.
    pub lose_answer: bool,
    /// Every piece takes this long (real time).
    pub slow: Option<Duration>,
    pub sessions: Vec<Session>,
    pub videos: BTreeMap<String, Video>,
    pub pieces: usize,
    /// Uploads that were stopped.
    pub abandoned: usize,
    /// Held videos that were removed.
    pub cancelled: usize,
    /// Changes to held videos that were asked for.
    pub changes: usize,
    /// The platform refuses the next change with this.
    pub refuse: Option<String>,
    /// The next change may or may not have happened.
    pub unclear: bool,
    /// Held posts can't be changed on this platform (Facebook, Mastodon).
    pub unmanaged: bool,
    /// What the platform says of a held post, instead of what it is.
    pub says: Option<HeldState>,
    /// How often it was asked.
    pub asked: usize,
    /// What the next checks of an upload answer, instead of what is true.
    pub check_says: Option<fn() -> Result<PendingCheck, ProviderError>>,
    /// A check, or stopping an upload, takes this long (real time).
    pub slow_check: Option<Duration>,
    pub slow_abandon: Option<Duration>,
}

impl Server {
    /// The person opened a video to everyone in the platform's own app.
    pub fn publish(&mut self, id: &str) {
        self.videos.get_mut(id).unwrap().public = true;
    }
}

#[derive(Clone, Default)]
pub struct UploadMock {
    pub server: Arc<Mutex<Server>>,
}

impl UploadMock {
    pub fn s(&self) -> std::sync::MutexGuard<'_, Server> {
        self.server.lock().unwrap()
    }
    pub fn opened(&self) -> usize {
        self.s().sessions.len()
    }

    fn reach(&self) -> Result<(), ProviderError> {
        let s = self.s();
        if s.signed_out {
            return Err(ProviderError::Disconnected("signed out".into()));
        }
        if s.offline {
            return Err(ProviderError::Retryable("no connection".into()));
        }
        Ok(())
    }

    fn release(id: &str) -> Release {
        Release {
            id: id.into(),
            url: format!("https://video.invalid/{id}"),
            meta: json!({}),
        }
    }
}

fn at_of(v: &Value) -> Option<DateTime<Utc>> {
    v["at"].as_str().and_then(|s| s.parse().ok())
}

#[async_trait]
impl Provider for UploadMock {
    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            id: "upload-mock".into(),
            name: "Upload mock".into(),
            auth_kind: AuthKind::Fields,
            fields: vec![FieldSpec::new("name", "Name", FieldKind::Text, None)],
            max_length: 500,
            supports_media: true,
            ..Default::default()
        }
    }
    fn text_length(&self, text: &str) -> usize {
        text.chars().count()
    }
    async fn connect(&self, fields: &Fields) -> Result<Connected, ProviderError> {
        let name = fields["name"].as_str().unwrap_or("x").to_string();
        Ok(Connected {
            account: AccountDetails {
                external_id: format!("upload:{name}"),
                name,
                username: None,
                avatar_url: None,
            },
            secrets: Secrets::new(),
        })
    }

    fn platform_scheduling(&self) -> Option<PlatformScheduling> {
        Some(PlatformScheduling {
            min_lead_minutes: 15,
            max_lead_minutes: 365 * 24 * 60,
        })
    }
    fn platform_scheduling_for(&self, settings: &Value) -> Option<PlatformScheduling> {
        (settings["privacy"] != "private")
            .then(|| self.platform_scheduling())
            .flatten()
    }

    fn pending_check_after(&self, _: &Value) -> Option<Duration> {
        Some(Duration::from_secs(1))
    }

    fn upload_progress(&self, p: &Value) -> Option<UploadProgress> {
        Some(UploadProgress {
            sent: p["sent"].as_u64().unwrap_or(0),
            total: TOTAL,
            may_exist: p["last"] == true,
        })
    }

    async fn publish_with(
        &self,
        ctx: &ProviderContext,
        _: &Secrets,
        post: &OutgoingPost,
    ) -> Result<PublishResult, ProviderError> {
        Ok(PublishResult::Pending(json!({
            "text": post.content,
            "at": ctx.scheduled_for(),
            "sent": 0,
            "last": false,
        })))
    }

    async fn check_status(
        &self,
        _: &ProviderContext,
        _: &Secrets,
        p: &Value,
    ) -> Result<PendingCheck, ProviderError> {
        self.reach()?;
        let slow = self.s().slow_check;
        if let Some(d) = slow {
            tokio::time::sleep(d).await;
        }
        if let Some(says) = self.s().check_says {
            return says();
        }
        let mut p = p.clone();
        let Some(k) = p["session"].as_u64() else {
            return Ok(PendingCheck::Ready(p));
        };
        let s = self.s();
        let session = &s.sessions[k as usize];
        if let Some(id) = &session.video {
            return Ok(PendingCheck::Completed(Self::release(id)));
        }
        p["sent"] = json!(session.received);
        p["last"] = json!(TOTAL - session.received <= PIECE);
        Ok(PendingCheck::Ready(p))
    }

    /// One piece a call.
    async fn finalize(
        &self,
        ctx: &ProviderContext,
        _: &Secrets,
        p: &Value,
    ) -> Result<PendingCheck, ProviderError> {
        self.reach()?;
        let mut p = p.clone();
        let Some(k) = p["session"].as_u64() else {
            let mut s = self.s();
            s.sessions.push(Session {
                details: Video {
                    text: p["text"].as_str().unwrap_or_default().into(),
                    publish_at: at_of(&p),
                    public: false,
                },
                ..Default::default()
            });
            p["session"] = json!(s.sessions.len() - 1);
            return Ok(PendingCheck::Pending(p));
        };
        let slow = self.s().slow;
        if let Some(d) = slow {
            tokio::time::sleep(d).await;
            if ctx.stop_requested() {
                return Ok(PendingCheck::Pending(p));
            }
        }
        let mut s = self.s();
        s.pieces += 1;
        let n = s.sessions.iter().filter(|x| x.video.is_some()).count();
        let session = &mut s.sessions[k as usize];
        assert!(!session.closed, "a piece was sent to a stopped upload");
        session.received = (session.received + PIECE).min(TOTAL);
        p["sent"] = json!(session.received);
        if session.received == TOTAL {
            let id = format!("v{n}");
            session.video = Some(id.clone());
            let mut v = session.details.clone();
            v.public = v.publish_at.is_none();
            s.videos.insert(id, v);
        }
        if std::mem::take(&mut s.lose_answer) {
            return Err(ProviderError::Retryable("the answer was lost".into()));
        }
        Ok(PendingCheck::Pending(p))
    }

    async fn abandon_upload(
        &self,
        _: &ProviderContext,
        _: &Secrets,
        p: &Value,
    ) -> Result<Abandoned, ProviderError> {
        self.reach()?;
        let slow = self.s().slow_abandon;
        if let Some(d) = slow {
            tokio::time::sleep(d).await;
        }
        let mut s = self.s();
        if let Some(k) = p["session"].as_u64() {
            let session = &mut s.sessions[k as usize];
            session.closed = true;
            if let Some(id) = session.video.clone() {
                if s.videos[&id].public {
                    return Ok(Abandoned::AlreadyPublic(Self::release(&id)));
                }
                s.videos.remove(&id);
            }
        }
        s.abandoned += 1;
        Ok(Abandoned::Nothing)
    }

    fn manages_held(&self) -> bool {
        !self.s().unmanaged
    }

    async fn change_held(
        &self,
        ctx: &ProviderContext,
        _: &Secrets,
        release: &Release,
        _: &OutgoingPost,
        post: &OutgoingPost,
        publish_at: Option<DateTime<Utc>>,
    ) -> Result<HeldResult, ProviderError> {
        self.reach()?;
        let mut s = self.s();
        s.changes += 1;
        if let Some(m) = s.refuse.take() {
            return Err(ProviderError::BadBody(m));
        }
        if std::mem::take(&mut s.unclear) {
            return Err(ProviderError::Unknown("no answer".into()));
        }
        let Some(v) = s.videos.get_mut(&release.id) else {
            return Err(ProviderError::BadBody("the video is gone".into()));
        };
        if v.is_public(ctx.now()) {
            return Ok(HeldResult::AlreadyPublic(release.clone()));
        }
        v.text = post.content.clone();
        v.publish_at = publish_at;
        v.public = publish_at.is_none();
        Ok(HeldResult::Done(release.clone()))
    }

    async fn held_state(
        &self,
        ctx: &ProviderContext,
        _: &Secrets,
        release: &Release,
    ) -> Result<HeldState, ProviderError> {
        self.s().asked += 1;
        self.reach()?;
        let s = self.s();
        if let Some(x) = &s.says {
            return Ok(x.clone());
        }
        Ok(match s.videos.get(&release.id) {
            None => HeldState::Gone,
            Some(v) if v.is_public(ctx.now()) => HeldState::Public {
                release: release.clone(),
                at: v.publish_at,
            },
            Some(v) => v.publish_at.map_or(HeldState::Unscheduled, HeldState::Held),
        })
    }

    async fn cancel_held(
        &self,
        ctx: &ProviderContext,
        _: &Secrets,
        release: &Release,
    ) -> Result<HeldResult, ProviderError> {
        self.reach()?;
        let mut s = self.s();
        match s.videos.get(&release.id) {
            Some(v) if v.is_public(ctx.now()) => {
                return Ok(HeldResult::AlreadyPublic(release.clone()));
            }
            Some(_) => {
                s.videos.remove(&release.id);
                s.cancelled += 1;
            }
            None => {}
        }
        Ok(HeldResult::Done(release.clone()))
    }
}

pub struct UEnv {
    pub posta: Posta,
    pub mock: UploadMock,
    pub clock: MockClock,
    pub dir: tempfile::TempDir,
    pub channel: String,
}

pub fn open(dir: &std::path::Path, clock: &MockClock, mock: &UploadMock) -> Posta {
    let mut registry = ProviderRegistry::new();
    registry.register(Arc::new(mock.clone()));
    Posta::open_with(
        dir,
        PostaOptions {
            clock: Arc::new(clock.clone()),
            secrets: Box::new(FileSecretStore::new(dir.join("secrets.json"))),
            registry,
            config: SchedulerConfig::default(),
        },
    )
    .unwrap()
}

impl UEnv {
    pub async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let clock = MockClock::new(super::t0());
        let mock = UploadMock::default();
        let posta = open(dir.path(), &clock, &mock);
        let mut f = Fields::new();
        f.insert("name".into(), json!("a"));
        let channel = posta.add_channel("upload-mock", f).await.unwrap().id;
        Self {
            posta,
            mock,
            clock,
            dir,
            channel,
        }
    }

    pub fn now(&self) -> DateTime<Utc> {
        self.clock.now()
    }

    /// A post due `minutes` from now, or one to send now.
    pub async fn create(&self, text: &str, minutes: Option<i64>) -> Post {
        self.posta
            .create_post(NewPost {
                channel_ids: vec![self.channel.clone()],
                content: text.into(),
                publish_at: minutes.map(|m| self.now() + chrono::Duration::minutes(m)),
                mode: if minutes.is_some() {
                    PostMode::Schedule
                } else {
                    PostMode::Now
                },
                ..Default::default()
            })
            .await
            .unwrap()
            .remove(0)
    }

    pub async fn post(&self, id: &str) -> Post {
        self.posta.get_post(id).await.unwrap()
    }

    /// One turn of the scheduler.
    pub async fn tick(&self) {
        self.posta.tick().await.unwrap();
    }

    /// `n` turns, `secs` apart.
    pub async fn turns(&self, n: usize, secs: i64) {
        for _ in 0..n {
            self.clock.advance(chrono::Duration::seconds(secs));
            self.tick().await;
        }
    }

    /// Lets `minutes` pass, a turn every half minute.
    pub async fn minutes(&self, minutes: i64) {
        self.turns(minutes as usize * 2, 30).await;
    }

    /// Time passes with no scheduler running.
    pub fn closed_for(&self, minutes: i64) {
        self.clock.advance(chrono::Duration::minutes(minutes));
    }
}
