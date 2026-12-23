//! Browser sign-in for `oauth` providers, provider-agnostic:
//!
//! 1. `begin_connect(provider, app_fields)` checks the app credentials (the
//!    ones saved for the provider are reused), starts a loopback HTTP listener
//!    on 127.0.0.1 and returns the URL to open and a session id.
//! 2. `finish_connect(session_id)` waits for the browser's redirect (until the
//!    connect timeout or `cancel_connect`), checks `state`, exchanges the code,
//!    and creates the channel. `finish_connect_with_url` does the same with a
//!    redirected URL pasted by the user.
//! 3. Providers that need it answer `ChooseAccount`; `choose_accounts` then
//!    creates one channel per picked account.
//!
//! Also here: token refresh shared by the scheduler and tools (one refresh at
//! a time per channel; rotated tokens are saved at once).

use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use tokio::sync::{Notify, oneshot};

use crate::Posta;
use crate::error::{Error, Result};
use crate::messages::Msg;
use crate::oauth::{
    self, APP, AppCredentials, AuthorizeRequest, CallbackParams, OAuthSpec, RedirectStyle,
};
use crate::providers::{Provider, ProviderContext, ProviderError, Secrets};
use crate::types::{
    AccountOption, AppCredentialStatus, Channel, ConnectOutcome, ConnectStart, DeclinedOption,
    FieldKind, Fields, ScopeOption,
};

/// Default time to wait for the browser.
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// Refresh this long before the stored expiry.
pub const REFRESH_MARGIN_SECONDS: i64 = 5 * 60;

/// Waits between tries of saving a renewed sign-in.
const SECRET_SAVE_WAITS: [std::time::Duration; 2] = [
    std::time::Duration::from_millis(250),
    std::time::Duration::from_secs(1),
];

/// How long a refresh waits for another process refreshing the same channel.
pub const REFRESH_FILE_LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

pub(crate) struct Session {
    provider: String,
    spec: OAuthSpec,
    app: AppCredentials,
    state: String,
    verifier: Option<String>,
    redirect_uri: String,
    rx: Option<oneshot::Receiver<CallbackParams>>,
    server: Option<tokio::task::JoinHandle<()>>,
    cancel: Arc<Notify>,
    /// Set by `cancel_connect` before the session (and its listener) is
    /// dropped, so a waiting `finish_connect` reports the cancel whichever
    /// of the two it sees first.
    cancelled: Arc<std::sync::atomic::AtomicBool>,
    deadline: tokio::time::Instant,
    /// After sign-in, while the user picks accounts.
    signed_in: Option<Secrets>,
    accounts: Vec<AccountOption>,
    /// Where the app credentials are saved (`oauth-app:<provider>`, or per
    /// server for `begin_server_connect`).
    app_key: String,
    /// Started with `begin_server_connect`: a registration the server no
    /// longer knows is forgotten, so the next sign-in registers again.
    per_server: bool,
    /// The sign-in choices turned on (`begin_connect_with`), to report
    /// those the platform did not grant and to read a refused sign-in.
    options: Vec<ScopeOption>,
    /// After sign-in, while the user picks accounts: the choices that were
    /// not granted.
    declined: Vec<DeclinedOption>,
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(s) = self.server.take() {
            s.abort();
        }
    }
}

/// Listens on a fixed port, trying again for a second while a replaced
/// sign-in's listener is being closed.
async fn bind_retrying(host: &str, port: u16) -> std::io::Result<tokio::net::TcpListener> {
    let mut tries = 0;
    loop {
        match oauth::bind(host, port).await {
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse && tries < 20 => {
                tries += 1;
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            r => return r,
        }
    }
}

fn app_key(provider: &str) -> String {
    format!("oauth-app:{provider}")
}

/// Where the registration on one server is kept: `oauth-app:<provider>:<host>`.
fn server_app_key(provider: &str, base: &str) -> String {
    let host = base.split("://").nth(1).unwrap_or(base);
    format!("oauth-app:{provider}:{}", host.trim_end_matches('/'))
}

impl Posta {
    /// The context a provider call gets.
    pub(crate) fn provider_ctx(&self, p: &dyn Provider) -> ProviderContext {
        ProviderContext::new(self.inner.http.clone())
            .with_now(self.now())
            .with_platform(&p.info().name)
            .with_media_host(self.media_host())
            .with_temp_dir(self.temp_dir())
    }

    /// How long `finish_connect` waits for the browser (default 10 minutes).
    pub fn set_connect_timeout(&self, d: Duration) {
        *self.inner.connect_timeout.lock().unwrap() = d;
    }

    /// Starts a browser sign-in. `app_fields` are the provider's `fields`
    /// (client id, client secret); empty values fall back to the ones saved
    /// from an earlier connection, so a second account does not ask again.
    pub async fn begin_connect(&self, provider: &str, app_fields: Fields) -> Result<ConnectStart> {
        self.begin_connect_with(provider, app_fields, &[]).await
    }

    /// [`Posta::begin_connect`] with sign-in choices: each key in `options`
    /// names one of the provider's `OAuthInfo.optionalScopes` and adds its
    /// permissions to the sign-in. Unknown keys are refused.
    pub async fn begin_connect_with(
        &self,
        provider: &str,
        app_fields: Fields,
        options: &[String],
    ) -> Result<ConnectStart> {
        self.begin_connect_inner(provider, Some(app_fields), options)
            .await
    }

    /// Starts a browser sign-in with Posta's own app for `provider`
    /// ("Connect with Posta", [`crate::broker`]): no developer app of the
    /// person's own. Needs Posta's app for that platform and a licence.
    pub async fn begin_posta_connect(
        &self,
        provider: &str,
        options: &[String],
    ) -> Result<ConnectStart> {
        self.begin_connect_inner(provider, None, options).await
    }

    /// `app_fields` `None`: Posta's own app.
    async fn begin_connect_inner(
        &self,
        provider: &str,
        app_fields: Option<Fields>,
        options: &[String],
    ) -> Result<ConnectStart> {
        let p = self.provider(provider)?;
        let info = p.info();
        let mut spec = p.oauth().ok_or_else(|| {
            Error::Invalid(if p.server_sign_in().is_some() {
                format!(
                    "{} signs in on your own server: give its address (begin_server_connect)",
                    info.name
                )
            } else {
                format!(
                    "{} connects with fields, not through the browser",
                    info.name
                )
            })
        })?;
        let mut chosen: Vec<ScopeOption> = Vec::new();
        for key in options {
            let opt = spec
                .optional_scopes
                .iter()
                .find(|o| &o.key == key)
                .cloned()
                .ok_or_else(|| {
                    Error::Invalid(format!("{} has no sign-in choice `{key}`", info.name))
                })?;
            for scope in &opt.scopes {
                if !spec.scopes.contains(scope) {
                    spec.scopes.push(scope.clone());
                }
            }
            if !chosen.iter().any(|o| o.key == opt.key) {
                chosen.push(opt);
            }
        }
        if spec.redirect.uses_sign_in_page() {
            let page = self
                .sign_in_page_url()
                .await?
                .ok_or_else(|| Error::SignInPageMissing(info.name.clone()))?;
            if let RedirectStyle::Bounce { url, .. } = &mut spec.redirect {
                *url = page;
            }
        }
        let Some(app_fields) = app_fields else {
            let fields = crate::broker::posta_app_fields(provider).ok_or_else(|| {
                Error::Invalid(format!(
                    "Connect with Posta is not available for {} yet",
                    info.name
                ))
            })?;
            if self.licence()?.is_none() {
                return Err(Error::Invalid(
                    crate::messages::Msg::BrokerLicenceNeeded.into(),
                ));
            }
            return self
                .start_session(
                    provider,
                    p.as_ref(),
                    spec,
                    AppCredentials { fields },
                    format!("oauth-app:posta:{provider}"),
                    false,
                    chosen,
                )
                .await;
        };
        let mut fields = match self.inner.secrets.get(&app_key(provider))? {
            Some(f) => f,
            // Nothing saved yet: the credentials saved for a provider that
            // signs in with the same developer app, if any.
            None => match p.shares_app_with() {
                Some(other) => self.inner.secrets.get(&app_key(other))?.unwrap_or_default(),
                None => Fields::new(),
            },
        };
        for (k, v) in app_fields {
            if v.as_str().is_some_and(|s| !s.trim().is_empty()) {
                fields.insert(k, v);
            }
        }
        for f in &info.fields {
            let filled = fields
                .get(&f.key)
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty());
            if f.required && !filled {
                return Err(Error::Invalid(format!(
                    "Enter the {} of your {} app",
                    f.label.to_lowercase(),
                    info.name
                )));
            }
        }
        let app = AppCredentials { fields };
        self.start_session(
            provider,
            p.as_ref(),
            spec,
            app,
            app_key(provider),
            false,
            chosen,
        )
        .await
    }

    /// Starts a browser sign-in on a server the person names (Mastodon and
    /// servers with the same API; `ProviderInfo.serverSignIn`). `server` is
    /// what they typed (`mastodon.social`); the provider checks it, refuses
    /// addresses on this computer or a private network, and registers Posta
    /// on the server unless a registration saved from an earlier sign-in
    /// there still fits. Registrations are kept in the secret store per
    /// server. Then as [`Posta::begin_connect`]: open `authUrl`, call
    /// `finish_connect`.
    pub async fn begin_server_connect(&self, provider: &str, server: &str) -> Result<ConnectStart> {
        let p = self.provider(provider)?;
        let info = p.info();
        if p.server_sign_in().is_none() {
            return Err(Error::Invalid(format!(
                "{} does not sign in on a server you name",
                info.name
            )));
        }
        let base = p.check_server(server).map_err(Error::Invalid)?;
        let key = server_app_key(provider, &base);
        let saved = self.inner.secrets.get(&key)?;
        let ctx = self.provider_ctx(p.as_ref());
        let prepared = p
            .prepare_server_sign_in(&ctx, &base, saved.as_ref())
            .await?;
        if saved.as_ref() != Some(&prepared.app.fields) {
            self.inner.secrets.set(&key, &prepared.app.fields)?;
        }
        self.start_session(
            provider,
            p.as_ref(),
            prepared.spec,
            prepared.app,
            key,
            true,
            Vec::new(),
        )
        .await
    }

    /// Listens for the browser and records the sign-in. `app_key` is where
    /// the app credentials are saved once the sign-in works; `options` are
    /// the sign-in choices turned on.
    #[allow(clippy::too_many_arguments)]
    async fn start_session(
        &self,
        provider: &str,
        p: &dyn Provider,
        spec: OAuthSpec,
        app: AppCredentials,
        app_key: String,
        per_server: bool,
        options: Vec<ScopeOption>,
    ) -> Result<ConnectStart> {
        // Before listening: sign-ins whose time ran out stop listening and
        // are forgotten (kept 10 minutes more only after the sign-in, while
        // accounts are picked). They used to be pruned after binding, so an
        // abandoned sign-in kept a fixed port (X's) for 10 more minutes.
        {
            let now = tokio::time::Instant::now();
            let mut sessions = self.inner.oauth_sessions.lock().unwrap();
            sessions.retain(|_, s| {
                s.deadline > now
                    || (s.signed_in.is_some() && s.deadline + Duration::from_secs(600) > now)
            });
            for s in sessions.values_mut() {
                if s.deadline <= now
                    && let Some(server) = s.server.take()
                {
                    server.abort();
                }
            }
        }

        let (listener, redirect_uri, state) = match &spec.redirect {
            RedirectStyle::LoopbackFixed { host, port, path } => {
                let l = bind_retrying(host, *port).await.map_err(|e| {
                    Error::Connect(format!(
                        "Posta could not listen on port {port} for the sign-in ({e}). Close the app using that port and try again"
                    ))
                })?;
                (
                    l,
                    format!("http://{host}:{port}{path}"),
                    oauth::random_hex(16),
                )
            }
            RedirectStyle::LoopbackAny { host, path } => {
                let l = oauth::bind(host, 0).await?;
                let port = l.local_addr()?.port();
                (
                    l,
                    format!("http://{host}:{port}{path}"),
                    oauth::random_hex(16),
                )
            }
            RedirectStyle::Bounce { url, .. } => {
                let l = oauth::bind("127.0.0.1", 0).await?;
                let port = l.local_addr()?.port();
                (l, url.clone(), format!("{}.{port}", oauth::random_hex(16)))
            }
        };
        let verifier = (spec.pkce != oauth::Pkce::None).then(oauth::new_verifier);
        let challenge = verifier
            .as_deref()
            .and_then(|v| oauth::code_challenge(spec.pkce, v));
        let mut spec = spec;
        spec.extra_auth_params.extend(p.app_auth_params(&app));
        let auth_url = p.authorize_url(
            &spec,
            &AuthorizeRequest {
                client_id: app.client_id().to_string(),
                redirect_uri: redirect_uri.clone(),
                state: state.clone(),
                code_challenge: challenge,
                scope: spec.scopes.join(&spec.scope_separator),
            },
        );
        let (tx, rx) = oneshot::channel();
        let server = oauth::serve(
            listener,
            spec.redirect_path().to_string(),
            state.clone(),
            tx,
        );
        let session_id = uuid::Uuid::new_v4().to_string();
        let timeout = *self.inner.connect_timeout.lock().unwrap();
        let now = tokio::time::Instant::now();
        // The callback listener stops at the deadline even if nobody asks
        // for the result (a closed window, an abandoned command).
        {
            let stop = server.abort_handle();
            let deadline = now + timeout;
            tokio::spawn(async move {
                tokio::time::sleep_until(deadline).await;
                stop.abort();
            });
        }
        let mut sessions = self.inner.oauth_sessions.lock().unwrap();
        sessions.insert(
            session_id.clone(),
            Session {
                provider: provider.into(),
                spec,
                app,
                state,
                verifier,
                redirect_uri: redirect_uri.clone(),
                rx: Some(rx),
                server: Some(server),
                cancel: Arc::new(Notify::new()),
                cancelled: Arc::default(),
                deadline: now + timeout,
                signed_in: None,
                accounts: Vec::new(),
                app_key,
                per_server,
                options,
                declined: Vec::new(),
            },
        );
        Ok(ConnectStart {
            session_id,
            auth_url,
            redirect_uri,
        })
    }

    /// Waits for the browser to come back, then creates the channel (or asks
    /// which accounts to add).
    pub async fn finish_connect(&self, session_id: &str) -> Result<ConnectOutcome> {
        let (rx, cancel, cancelled, deadline) = {
            let mut sessions = self.inner.oauth_sessions.lock().unwrap();
            let s = sessions
                .get_mut(session_id)
                .ok_or_else(|| Error::NotFound("this sign-in session".into()))?;
            let rx = s
                .rx
                .take()
                .ok_or_else(|| Error::Invalid("this sign-in is already being finished".into()))?;
            (rx, s.cancel.clone(), s.cancelled.clone(), s.deadline)
        };
        let cancelled_err = || Error::Connect(Msg::SignInCancelled.to_string());
        let timed_out = || Error::Connect(Msg::SignInTimedOut.to_string());
        // A cancel drops the listener too (the answer channel closes) and a
        // deadline stops it: the closed channel is reported as what closed it.
        let params = tokio::select! {
            biased;
            _ = cancel.notified() => Err(cancelled_err()),
            r = rx => r.map_err(|_| {
                if cancelled.load(std::sync::atomic::Ordering::SeqCst) {
                    cancelled_err()
                } else if tokio::time::Instant::now() >= deadline {
                    timed_out()
                } else {
                    Error::Connect("the sign-in listener stopped".into())
                }
            }),
            _ = tokio::time::sleep_until(deadline) => Err(timed_out()),
        };
        match params {
            Ok(p) => self.complete_connect(session_id, p).await,
            Err(e) => {
                self.inner.oauth_sessions.lock().unwrap().remove(session_id);
                Err(e)
            }
        }
    }

    /// Finishes with the full address the browser was redirected to, for
    /// when the redirect could not reach Posta (another device, a bounce page
    /// that shows the address).
    pub async fn finish_connect_with_url(
        &self,
        session_id: &str,
        redirected_url: &str,
    ) -> Result<ConnectOutcome> {
        let params = CallbackParams::from_url(redirected_url.trim());
        {
            let mut sessions = self.inner.oauth_sessions.lock().unwrap();
            let s = sessions
                .get_mut(session_id)
                .ok_or_else(|| Error::NotFound("this sign-in session".into()))?;
            if params.get("state") != Some(s.state.as_str()) {
                return Err(Error::Connect(
                    "that address is not from this sign-in (the state does not match)".into(),
                ));
            }
            if let Some(srv) = s.server.take() {
                srv.abort();
            }
            s.rx = None;
        }
        self.complete_connect(session_id, params).await
    }

    /// Stops a sign-in in progress; a waiting `finish_connect` returns an
    /// error.
    pub async fn cancel_connect(&self, session_id: &str) -> Result<()> {
        let s = self.inner.oauth_sessions.lock().unwrap().remove(session_id);
        match s {
            Some(s) => {
                s.cancelled.store(true, std::sync::atomic::Ordering::SeqCst);
                s.cancel.notify_one();
                Ok(())
            }
            None => Err(Error::NotFound("this sign-in session".into())),
        }
    }

    async fn complete_connect(
        &self,
        session_id: &str,
        params: CallbackParams,
    ) -> Result<ConnectOutcome> {
        let result = self.complete_inner(session_id, params).await;
        let keep = matches!(result, Ok(ConnectOutcome::ChooseAccount { .. }));
        if !keep {
            self.inner.oauth_sessions.lock().unwrap().remove(session_id);
        }
        result
    }

    async fn complete_inner(
        &self,
        session_id: &str,
        params: CallbackParams,
    ) -> Result<ConnectOutcome> {
        let (provider, spec, app, verifier, redirect_uri, key, per_server, options) = {
            let sessions = self.inner.oauth_sessions.lock().unwrap();
            let s = sessions
                .get(session_id)
                .ok_or_else(|| Error::NotFound("this sign-in session".into()))?;
            if params.get("state") != Some(s.state.as_str()) {
                return Err(Error::Connect("the sign-in state does not match".into()));
            }
            (
                s.provider.clone(),
                s.spec.clone(),
                s.app.clone(),
                s.verifier.clone(),
                s.redirect_uri.clone(),
                s.app_key.clone(),
                s.per_server,
                s.options.clone(),
            )
        };
        if let Some(err) = params.get("error") {
            return Err(callback_error(
                err,
                params.get("error_description"),
                &options,
            ));
        }
        let code = params
            .get("code")
            .ok_or_else(|| Error::Connect("the platform sent no sign-in code".into()))?;
        let p = self.provider(&provider)?;
        let ctx = self.provider_ctx(p.as_ref());
        let tokens = match p
            .exchange_code(&ctx, &spec, &app, code, verifier.as_deref(), &redirect_uri)
            .await
        {
            Ok(t) => t,
            // The server no longer knows Posta's registration (deleted
            // there): forget it, so the next sign-in registers again.
            Err(e @ ProviderError::Disconnected(_)) if per_server => {
                let _ = self.inner.secrets.delete(&key);
                return Err(e.into());
            }
            Err(e) => return Err(e.into()),
        };
        let mut connected = p.oauth_connect(&ctx, &app, tokens).await?;
        connected
            .secrets
            .entry(APP)
            .or_insert_with(|| Value::Object(app.fields.clone()));
        self.inner.secrets.set(&key, &app.fields)?;
        let declined = declined_options(p.as_ref(), &options, &connected.secrets);

        if p.needs_account_selection() {
            let accounts = p.list_accounts(&ctx, &connected.secrets).await?;
            if accounts.is_empty() {
                return Err(Error::Connect(format!(
                    "this {} sign-in has no accounts Posta can post to",
                    p.info().name
                )));
            }
            let mut sessions = self.inner.oauth_sessions.lock().unwrap();
            if let Some(s) = sessions.get_mut(session_id) {
                s.signed_in = Some(connected.secrets);
                s.accounts = accounts.clone();
                s.declined = declined.clone();
                s.deadline = tokio::time::Instant::now() + DEFAULT_CONNECT_TIMEOUT;
            }
            return Ok(ConnectOutcome::ChooseAccount {
                session_id: session_id.into(),
                accounts,
                declined,
            });
        }
        let channel = self.save_connected(&provider, connected).await?;
        Ok(ConnectOutcome::Connected { channel, declined })
    }

    /// After `ChooseAccount`: adds one channel per picked account id.
    pub async fn choose_accounts(
        &self,
        session_id: &str,
        account_ids: Vec<String>,
    ) -> Result<Vec<Channel>> {
        if account_ids.is_empty() {
            return Err(Error::Invalid("pick at least one account".into()));
        }
        let (provider, secrets, accounts, app) = {
            let sessions = self.inner.oauth_sessions.lock().unwrap();
            let s = sessions
                .get(session_id)
                .ok_or_else(|| Error::NotFound("this sign-in session".into()))?;
            let secrets = s
                .signed_in
                .clone()
                .ok_or_else(|| Error::Invalid("this sign-in has not finished yet".into()))?;
            (
                s.provider.clone(),
                secrets,
                s.accounts.clone(),
                s.app.clone(),
            )
        };
        let p = self.provider(&provider)?;
        let ctx = self.provider_ctx(p.as_ref());
        let mut out = Vec::new();
        for id in &account_ids {
            if !accounts.iter().any(|a| &a.id == id) {
                return Err(Error::Invalid(format!(
                    "account {id} is not one of the choices"
                )));
            }
            let mut c = p.select_account(&ctx, &secrets, id).await?;
            c.secrets
                .entry(APP)
                .or_insert_with(|| Value::Object(app.fields.clone()));
            out.push(self.save_connected(&provider, c).await?);
        }
        self.inner.oauth_sessions.lock().unwrap().remove(session_id);
        Ok(out)
    }

    /// The sign-in choices (`OAuthInfo.optionalScopes` keys) whose
    /// permissions the channel was granted at its last sign-in, for a
    /// reconnect to start with them turned on. What was only asked for does
    /// not count; a provider that does not record what was granted, or a
    /// channel connected before Posta recorded it, gives none.
    pub async fn granted_options(&self, channel_id: &str) -> Result<Vec<String>> {
        let ch = self.get_channel(channel_id).await?;
        let p = self.provider(&ch.provider)?;
        let Some(spec) = p.oauth() else {
            return Ok(Vec::new());
        };
        let Some(secrets) = self.inner.secrets.get(channel_id)? else {
            return Ok(Vec::new());
        };
        let Some(granted) = p.granted_scopes(&secrets) else {
            return Ok(Vec::new());
        };
        Ok(spec
            .optional_scopes
            .iter()
            .filter(|o| o.scopes.iter().all(|s| granted.contains(s)))
            .map(|o| o.key.clone())
            .collect())
    }

    /// Whether app credentials are saved for `provider`. Password fields are
    /// never returned.
    pub async fn oauth_app(&self, provider: &str) -> Result<AppCredentialStatus> {
        let p = self.provider(provider)?;
        let saved = self.inner.secrets.get(&app_key(provider))?;
        // Nothing saved for this provider: the one it shares an app with.
        let mut shared_from = None;
        let source = match &saved {
            Some(s) => Some(s.clone()),
            None => match p.shares_app_with() {
                Some(other) => {
                    let s = self.inner.secrets.get(&app_key(other))?;
                    if s.is_some() {
                        shared_from = Some(
                            self.provider(other)
                                .map(|o| o.info().name)
                                .unwrap_or_else(|_| other.to_string()),
                        );
                    }
                    s
                }
                None => None,
            },
        };
        let mut fields = Fields::new();
        if let Some(s) = &source {
            for f in p.info().fields {
                if f.kind != FieldKind::Password
                    && let Some(v) = s.get(&f.key)
                {
                    fields.insert(f.key, v.clone());
                }
            }
        }
        Ok(AppCredentialStatus {
            provider: provider.into(),
            configured: saved.is_some(),
            fields,
            shared_from,
        })
    }

    /// Forgets the saved app credentials of `provider` (existing channels
    /// keep working: each keeps the credentials it was created with).
    pub async fn clear_oauth_app(&self, provider: &str) -> Result<()> {
        self.inner.secrets.delete(&app_key(provider))
    }

    // ------------------------------------------------------------ refresh

    pub(crate) fn refresh_lock(&self, channel_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.inner
            .refresh_locks
            .lock()
            .unwrap()
            .entry(channel_id.to_string())
            .or_default()
            .clone()
    }

    /// An OS lock on `<data>/locks/refresh-<channel>.lock`, held while one
    /// process refreshes the channel's sign-in. Waits up to
    /// [`REFRESH_FILE_LOCK_WAIT`]; `None` (refresh anyway, logged) when the
    /// file system has no locks or the wait ran out.
    pub(crate) async fn refresh_file_lock(&self, channel_id: &str) -> Option<std::fs::File> {
        let dir = self.data_dir().join("locks");
        let name: String = channel_id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let open = || {
            std::fs::create_dir_all(&dir)?;
            std::fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(dir.join(format!("refresh-{name}.lock")))
        };
        let file = match open() {
            Ok(f) => f,
            Err(e) => {
                tracing::warn!("refresh of {channel_id}: no lock file ({e})");
                return None;
            }
        };
        let deadline = std::time::Instant::now() + REFRESH_FILE_LOCK_WAIT;
        loop {
            match file.try_lock() {
                Ok(()) => return Some(file),
                Err(std::fs::TryLockError::WouldBlock) if std::time::Instant::now() < deadline => {
                    tokio::time::sleep(std::time::Duration::from_millis(25)).await;
                }
                Err(e) => {
                    tracing::warn!("refresh of {channel_id}: refreshing without the lock ({e})");
                    return None;
                }
            }
        }
    }

    /// New credentials after `used` was refused. Only one refresh runs per
    /// channel; a caller that waited gets the credentials the other one
    /// saved instead of refreshing again (refresh tokens rotate).
    pub(crate) async fn refreshed_secrets(
        &self,
        p: &Arc<dyn Provider>,
        channel_id: &str,
        used: &Secrets,
    ) -> std::result::Result<Secrets, ProviderError> {
        let lock = self.refresh_lock(channel_id);
        let _g = lock.lock().await;
        // And one per channel across processes (the app, `posta`, the MCP
        // server): the other one's new tokens are read below.
        let _file = self.refresh_file_lock(channel_id).await;
        // The relay holds this sign-in (a platform whose refresh tokens are
        // used once): it comes back, with the tokens the relay renewed,
        // before this computer refreshes (`relay::sync`).
        if self
            .relay_has_lease(channel_id)
            .map_err(|e| ProviderError::Retryable(e.to_string()))?
        {
            self.relay_reclaim_lease(channel_id)
                .await
                .map_err(ProviderError::Retryable)?;
        }
        let stored = || -> std::result::Result<Option<Secrets>, ProviderError> {
            self.inner
                .secrets
                .get(channel_id)
                .map_err(|e| ProviderError::Retryable(format!("could not read the sign-in: {e}")))
        };
        if let Some(cur) = stored()?
            && &cur != used
        {
            return Ok(cur);
        }
        let ctx = self.provider_ctx(p.as_ref());
        let new = match p.refresh_with(&ctx, used).await {
            Ok(new) => new,
            // A refused refresh token (`invalid_grant`) may have been
            // rotated by a process that did not take the lock (an older
            // version, a file system without locks): its saved tokens win.
            Err(e @ ProviderError::Disconnected(_)) => {
                return match stored()? {
                    Some(cur) if &cur != used => Ok(cur),
                    _ => Err(e),
                };
            }
            Err(e) => return Err(e),
        };
        // The platform may have retired the old refresh token already, so
        // the new sign-in is worth a few tries (a keychain that is briefly
        // locked or busy). If it still can't be saved, nothing is sent with
        // it: the error says so and the channel may need reconnecting.
        let mut tries = 0;
        loop {
            match self.inner.secrets.set(channel_id, &new) {
                Ok(()) => break,
                Err(e) if tries < SECRET_SAVE_WAITS.len() => {
                    tracing::warn!(
                        "channel {channel_id}: saving the new sign-in failed ({e}); trying again"
                    );
                    tokio::time::sleep(SECRET_SAVE_WAITS[tries]).await;
                    tries += 1;
                }
                Err(e) => {
                    tracing::error!(
                        "channel {channel_id}: the renewed sign-in could NOT be saved: {e}. \
                         The old one may no longer work; reconnect the channel if posts fail."
                    );
                    return Err(ProviderError::Retryable(format!(
                        "could not save the new sign-in: {e}"
                    )));
                }
            }
        }
        self.changed();
        Ok(new)
    }

    /// Refreshes ahead of time when the stored token expires within five
    /// minutes (`expiresAt`).
    pub(crate) async fn fresh_secrets(
        &self,
        p: &Arc<dyn Provider>,
        channel_id: &str,
        secrets: Secrets,
    ) -> std::result::Result<Secrets, ProviderError> {
        match oauth::expires_at(&secrets) {
            Some(at) if at.timestamp() - REFRESH_MARGIN_SECONDS <= self.now().timestamp() => {
                self.refreshed_secrets(p, channel_id, &secrets).await
            }
            _ => Ok(secrets),
        }
    }

    /// Renews the sign-in of channels nothing uses, on platforms that would
    /// end it (`Provider::renew_idle`). One that is refused marks the channel
    /// for reconnecting; other trouble waits for the next time.
    pub async fn renew_idle_sign_ins(&self) {
        let channels = match self.channels().await {
            Ok(c) => c,
            Err(e) => return tracing::warn!("sign-ins: {e}"),
        };
        for ch in channels.into_iter().filter(|c| !c.needs_reconnect) {
            let Ok(p) = self.provider(&ch.provider) else {
                continue;
            };
            let Some(left) = p.renew_idle() else { continue };
            let Ok(Some(secrets)) = self.inner.secrets.get(&ch.id) else {
                continue;
            };
            // The relay renews what it holds: taken back only once expired.
            let left = match self.relay_has_lease(&ch.id) {
                Ok(false) => left,
                _ => chrono::Duration::zero(),
            };
            if oauth::expires_at(&secrets).is_none_or(|at| at - left > self.now()) {
                continue;
            }
            match self.refreshed_secrets(&p, &ch.id, &secrets).await {
                Err(ProviderError::Disconnected(_)) => {
                    let _ = self.mark_reconnect(&ch.id);
                }
                Err(e) => tracing::warn!("channel {}: the sign-in wasn't renewed: {e}", ch.id),
                Ok(_) => {}
            }
        }
    }

    /// Calls one of the provider's tools for a channel (Postiz integration
    /// functions), refreshing the sign-in if needed.
    pub async fn run_provider_tool(
        &self,
        channel_id: &str,
        tool: &str,
        args: Value,
    ) -> Result<Value> {
        let ch = self.get_channel(channel_id).await?;
        let p = self.provider(&ch.provider)?;
        if !p.tools().iter().any(|t| t.name == tool) {
            return Err(Error::Invalid(format!(
                "{} has no tool `{tool}`",
                p.info().name
            )));
        }
        let secrets = self.inner.secrets.get(channel_id)?.ok_or_else(|| {
            Error::Invalid("the channel's sign-in is missing; reconnect it".into())
        })?;
        let mut secrets = self.fresh_secrets(&p, channel_id, secrets).await?;
        let ctx = self.provider_ctx(p.as_ref());
        let mut refreshed = false;
        loop {
            match p.run_tool(&ctx, &secrets, tool, &args).await {
                Err(ProviderError::RefreshToken) if !refreshed => {
                    refreshed = true;
                    secrets = self.refreshed_secrets(&p, channel_id, &secrets).await?;
                }
                Err(ProviderError::Disconnected(m)) => {
                    self.mark_reconnect(channel_id)?;
                    return Err(ProviderError::Disconnected(m).into());
                }
                r => return Ok(r?),
            }
        }
    }

    pub(crate) fn mark_reconnect(&self, channel_id: &str) -> Result<()> {
        self.db(|c| {
            c.execute(
                "UPDATE channels SET needs_reconnect = 1 WHERE id = ?1",
                rusqlite::params![channel_id],
            )?;
            Ok(())
        })?;
        self.changed();
        Ok(())
    }
}

/// What a sign-in that came back with `error=...` reports. When choices
/// were turned on and the platform's words are about permissions
/// (`invalid_scope`, "Invalid Scopes: ..."), the app most likely lacks one
/// of their permissions: `sign_in_scope_refused`, naming the ones the
/// platform named (or all of the choices' permissions). Facebook's own
/// "Permissions error" for a person who said no is still a decline.
pub fn callback_error(error: &str, description: Option<&str>, chosen: &[ScopeOption]) -> Error {
    let detail = description.unwrap_or(error);
    let d = detail.to_lowercase();
    let e = error.to_lowercase();
    let declined = e == "access_denied";
    let about_scopes =
        e.contains("scope") || d.contains("scope") || (!declined && d.contains("permission"));
    if about_scopes && !chosen.is_empty() {
        let all: Vec<&String> = chosen.iter().flat_map(|o| o.scopes.iter()).collect();
        let named: Vec<&String> = all
            .iter()
            .copied()
            .filter(|s| d.contains(&s.to_lowercase()))
            .collect();
        let list = if named.is_empty() { all } else { named };
        let permission = list
            .iter()
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join(" and ");
        let app = chosen
            .iter()
            .find(|o| list.iter().any(|s| o.scopes.contains(s)))
            .map(app_words)
            .unwrap_or_else(|| "developer app".into());
        return Error::Connect(Msg::SignInScopeRefused { app, permission }.to_string());
    }
    Error::Connect(if declined {
        "the sign-in was declined in the browser".into()
    } else {
        format!("the platform did not sign you in: {detail}")
    })
}

/// The chosen sign-in choices whose permissions the platform did not grant,
/// from what the provider recorded (`Provider::granted_scopes`). Nothing
/// recorded: none (the platform decides later).
pub fn declined_options(
    p: &dyn Provider,
    chosen: &[ScopeOption],
    secrets: &Secrets,
) -> Vec<DeclinedOption> {
    let Some(granted) = p.granted_scopes(secrets) else {
        return Vec::new();
    };
    chosen
        .iter()
        .filter_map(|o| {
            let missing: Vec<String> = o
                .scopes
                .iter()
                .filter(|s| !granted.contains(s))
                .cloned()
                .collect();
            if missing.is_empty() {
                return None;
            }
            let msg = Msg::OptionNotGranted {
                option: o.label.clone(),
                permission: missing.join(" and "),
                app: app_words(o),
            };
            Some(DeclinedOption {
                key: o.key.clone(),
                label: o.label.clone(),
                permissions: missing,
                message: msg.to_string(),
                message_coded: Some(msg.coded()),
            })
        })
        .collect()
}

/// Where a choice's permissions are added (`Meta app`), or `developer app`.
fn app_words(o: &ScopeOption) -> String {
    if o.app.trim().is_empty() {
        "developer app".into()
    } else {
        o.app.clone()
    }
}

/// `{"id": ..., "name": ...}`-style helper for providers listing accounts.
pub fn account(id: &str, name: &str) -> AccountOption {
    AccountOption {
        id: id.into(),
        name: name.into(),
        username: None,
        avatar_url: None,
    }
}
