//! Messages the core writes for people, with stable codes.
//!
//! Every sentence the app may want to show in another language is a [`Msg`]:
//! a variant with a stable [`Msg::code`], its parameters as fields and its
//! English text as a template (`"{platform} posts can be at most {max}
//! characters"`). The English stays the message everywhere it was before
//! (errors, `posts.error`, the CLI and MCP output, logs), so nothing that
//! reads text changes; the app gets the code and parameters next to it as a
//! [`Coded`] (`{code, params}`) and shows its own catalogue's text
//! (`coreMsg.<code>` in `apps/desktop/src/i18n/locales/*.json`).
//!
//! How the code travels: texts already stored (a post's error, a plug's
//! activity, the scheduler problem file) and errors are plain English, so
//! [`recognise`] reads a text back into its code and parameters with the
//! same templates that wrote it. That works for rows written before codes
//! existed, and the frontend never matches on text itself.
//!
//! Parameters: text (`String`, shown as it is: names, paths, a platform's
//! own words), numbers, and [`Detail`]: a text that may itself be a coded
//! message ("Attempt 2 of 3 failed, will retry: <detail>"); recognised
//! details are nested `{code, params}` objects, anything else (a platform's
//! error text) stays as it was, after the translated lead-in.
//!
//! To add a message: add a variant below with a new code, build the text
//! with it (`Msg::X { .. }.to_string()`), add `coreMsg.<code>` to `en.json`
//! and the other catalogues, and run
//! `POSTA_WRITE_MESSAGES=1 cargo test -p posta-core messages` to refresh
//! `apps/desktop/tests/core-messages.json` (the list the app's tests compare
//! with `en.json`). Never change a shipped code; change its English only
//! with the catalogues.

use std::fmt;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// A message's code and parameters, as the app receives them next to the
/// English text. A parameter is a string, a number, or a nested `Coded`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Coded {
    pub code: String,
    #[serde(default)]
    pub params: Map<String, Value>,
}

impl Coded {
    fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

/// How a parameter is carried.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamKind {
    /// Shown as it is.
    Text,
    /// A whole number, written in the reader's language.
    Number,
    /// A text that may be another coded message.
    Detail,
}

/// A field type of a [`Msg`] variant.
pub trait Param: fmt::Display {
    const KIND: ParamKind;
}

impl Param for String {
    const KIND: ParamKind = ParamKind::Text;
}
macro_rules! number_param {
    ($($t:ty),*) => { $(impl Param for $t { const KIND: ParamKind = ParamKind::Number; })* };
}
number_param!(u32, u64, usize, i64);

/// A text that may itself be a coded message (an error under a lead-in).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detail(pub String);

impl Param for Detail {
    const KIND: ParamKind = ParamKind::Detail;
}
impl fmt::Display for Detail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl From<String> for Detail {
    fn from(s: String) -> Self {
        Detail(s)
    }
}
impl From<&str> for Detail {
    fn from(s: &str) -> Self {
        Detail(s.to_string())
    }
}
impl From<&String> for Detail {
    fn from(s: &String) -> Self {
        Detail(s.clone())
    }
}

/// One message's code, English template and parameter kinds.
#[derive(Debug, Clone, Copy)]
pub struct Template {
    pub code: &'static str,
    pub english: &'static str,
    pub params: &'static [(&'static str, ParamKind)],
}

macro_rules! messages {
    ($(
        $(#[$doc:meta])*
        $variant:ident $({ $($field:ident : $ty:ty),* $(,)? })? = $code:literal => $english:literal;
    )*) => {
        /// Every coded message (see the module documentation).
        #[derive(Debug, Clone, PartialEq)]
        pub enum Msg {
            $( $(#[$doc])* $variant $({ $($field: $ty),* })?, )*
        }

        impl Msg {
            /// The stable code (`coreMsg.<code>` in the app's catalogues).
            pub fn code(&self) -> &'static str {
                match self { $( Msg::$variant { .. } => $code, )* }
            }

            /// The English template, with `{field}` placeholders.
            pub fn template(&self) -> &'static str {
                match self { $( Msg::$variant { .. } => $english, )* }
            }

            #[allow(unused_variables)]
            fn fields(&self) -> Vec<(&'static str, String)> {
                match self {
                    $( Msg::$variant $({ $($field),* })? => vec![$($( (stringify!($field), $field.to_string()) ),*)?], )*
                }
            }
        }

        /// Every message: code, English template, parameter kinds.
        pub const TEMPLATES: &[Template] = &[
            $( Template {
                code: $code,
                english: $english,
                params: &[$($( (stringify!($field), <$ty as Param>::KIND) ),*)?],
            }, )*
        ];
    };
}

impl fmt::Display for Msg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&fill(self.template(), &self.fields()))
    }
}

impl Msg {
    /// The code and parameters, as [`recognise`] would read them from the
    /// English text.
    pub fn coded(&self) -> Coded {
        let t = template(self.code()).expect("every variant is in TEMPLATES");
        let mut params = Map::new();
        for (name, text) in self.fields() {
            let kind = t
                .params
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, k)| *k)
                .unwrap_or(ParamKind::Text);
            params.insert(
                name.to_string(),
                param_value(kind, &text).unwrap_or(Value::String(text)),
            );
        }
        Coded {
            code: self.code().to_string(),
            params,
        }
    }
}

impl From<Msg> for String {
    fn from(m: Msg) -> String {
        m.to_string()
    }
}

impl From<Msg> for crate::Error {
    /// A coded message as an `invalid` error (its English is the message).
    fn from(m: Msg) -> crate::Error {
        crate::Error::Invalid(m.to_string())
    }
}

fn fill(template: &str, fields: &[(&'static str, String)]) -> String {
    let mut out = String::with_capacity(template.len() + 32);
    for part in parts(template) {
        match part {
            Part::Lit(s) => out.push_str(s),
            Part::Param(name) => match fields.iter().find(|(n, _)| *n == name) {
                Some((_, v)) => out.push_str(v),
                None => {
                    out.push('{');
                    out.push_str(name);
                    out.push('}');
                }
            },
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Part<'a> {
    Lit(&'a str),
    Param(&'a str),
}

/// A template as literal text and `{name}` placeholders.
fn parts(template: &str) -> Vec<Part<'_>> {
    let mut out = Vec::new();
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        let Some(len) = rest[open..].find('}') else {
            break;
        };
        let name = &rest[open + 1..open + len];
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            out.push(Part::Lit(&rest[..open + 1]));
            rest = &rest[open + 1..];
            continue;
        }
        if open > 0 {
            out.push(Part::Lit(&rest[..open]));
        }
        out.push(Part::Param(name));
        rest = &rest[open + len + 1..];
    }
    if !rest.is_empty() {
        out.push(Part::Lit(rest));
    }
    out
}

/// The placeholders of a template, in order.
pub fn placeholders(template: &str) -> Vec<&str> {
    parts(template)
        .into_iter()
        .filter_map(|p| match p {
            Part::Param(n) => Some(n),
            Part::Lit(_) => None,
        })
        .collect()
}

/// The template of `code`.
pub fn template(code: &str) -> Option<&'static Template> {
    TEMPLATES.iter().find(|t| t.code == code)
}

fn param_value(kind: ParamKind, text: &str) -> Option<Value> {
    param_scored(kind, text).map(|(v, _)| v)
}

/// A parameter's value, and how much of it was recognised template text.
fn param_scored(kind: ParamKind, text: &str) -> Option<(Value, usize)> {
    match kind {
        ParamKind::Text => Some((Value::String(text.to_string()), 0)),
        ParamKind::Number => text.parse::<i64>().ok().map(|n| (Value::from(n), 0)),
        ParamKind::Detail => Some(match recognise_scored(text) {
            Some((c, score)) => (c.to_value(), score),
            None => (Value::String(text.to_string()), 0),
        }),
    }
}

fn literal_len(p: &[Part]) -> usize {
    p.iter()
        .map(|x| match x {
            Part::Lit(s) => s.len(),
            Part::Param(_) => 0,
        })
        .sum()
}

/// Templates with their parts, most literal text first.
fn by_specificity() -> &'static [(&'static Template, Vec<Part<'static>>)] {
    static SORTED: OnceLock<Vec<(&'static Template, Vec<Part<'static>>)>> = OnceLock::new();
    SORTED.get_or_init(|| {
        let mut v: Vec<_> = TEMPLATES.iter().map(|t| (t, parts(t.english))).collect();
        v.sort_by_key(|(_, p)| std::cmp::Reverse(literal_len(p)));
        v
    })
}

/// Reads a text the core wrote back into its code and parameters, with the
/// templates that wrote it. `None` for any other text (a platform's own
/// words, a message without a code). A text whose first letter was made a
/// capital (errors are written as sentences) is recognised too.
///
/// When several templates fit, the reading that explains the most of the
/// text as template words wins, counting nested details: "X: X posts can be
/// at most 280 characters ..." is a platform problem around a length
/// problem, not a length problem for a platform called "X: X".
pub fn recognise(text: &str) -> Option<Coded> {
    recognise_scored(text).map(|(c, _)| c)
}

fn recognise_scored(text: &str) -> Option<(Coded, usize)> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let mut best: Option<(Coded, usize)> = None;
    'templates: for (t, p) in by_specificity() {
        let Some(caps) = match_parts(p, t.params, text, true) else {
            continue;
        };
        let mut score = literal_len(p);
        let mut params = Map::new();
        for (name, value) in caps {
            let Some((v, s)) = param_scored(kind_of(t.params, name), value) else {
                continue 'templates;
            };
            score += s;
            params.insert(name.to_string(), v);
        }
        if best.as_ref().is_none_or(|(_, b)| score > *b) {
            best = Some((
                Coded {
                    code: t.code.to_string(),
                    params,
                },
                score,
            ));
        }
    }
    best
}

/// [`recognise`] for an optional text.
pub fn recognise_opt(text: Option<&str>) -> Option<Coded> {
    text.and_then(recognise)
}

fn kind_of(params: &[(&str, ParamKind)], name: &str) -> ParamKind {
    params
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, k)| *k)
        .unwrap_or(ParamKind::Text)
}

/// Whether `value` can stand for a parameter of `kind`.
fn fits(kind: ParamKind, value: &str) -> bool {
    match kind {
        ParamKind::Number => value.parse::<i64>().is_ok(),
        ParamKind::Text | ParamKind::Detail => !value.is_empty(),
    }
}

/// Matches `text` against template parts; captures are non-empty, numbers
/// are numbers and a placeholder used twice has the same value both times.
/// The first letter of the text may differ in case from the template's.
fn match_parts<'t>(
    parts: &[Part<'static>],
    kinds: &[(&'static str, ParamKind)],
    text: &'t str,
    first: bool,
) -> Option<Vec<(&'static str, &'t str)>> {
    let (head, rest) = match parts.split_first() {
        None => return text.is_empty().then(Vec::new),
        Some(x) => x,
    };
    match head {
        Part::Lit(lit) => {
            let got = text.get(..lit.len())?;
            let same = if first {
                eq_first_letter_any_case(got, lit)
            } else {
                got == *lit
            };
            if !same {
                return None;
            }
            match_parts(rest, kinds, &text[lit.len()..], false)
        }
        Part::Param(name) => {
            let kind = kind_of(kinds, name);
            let take = |value: &'t str, more: Vec<(&'static str, &'t str)>| {
                if !fits(kind, value) || more.iter().any(|(n, v)| n == name && *v != value) {
                    return None;
                }
                let mut out = vec![(*name, value)];
                out.extend(more);
                Some(out)
            };
            match rest.first() {
                // A placeholder at the end takes the rest.
                None => take(text, Vec::new()),
                Some(Part::Lit(next)) => {
                    // The shortest value that lets the rest match.
                    let mut from = 0;
                    while let Some(i) = text[from..].find(next) {
                        let at = from + i;
                        if at > 0
                            && let Some(more) = match_parts(rest, kinds, &text[at..], false)
                            && let Some(out) = take(&text[..at], more)
                        {
                            return Some(out);
                        }
                        from = at + text[at..].chars().next().map_or(1, char::len_utf8);
                    }
                    None
                }
                // Two placeholders in a row can't be told apart.
                Some(Part::Param(_)) => None,
            }
        }
    }
}

fn eq_first_letter_any_case(a: &str, b: &str) -> bool {
    let mut ac = a.chars();
    let mut bc = b.chars();
    match (ac.next(), bc.next()) {
        (Some(x), Some(y)) => x.to_lowercase().eq(y.to_lowercase()) && ac.as_str() == bc.as_str(),
        (None, None) => true,
        _ => false,
    }
}

/// The list the app's tests compare with `en.json`: code -> English
/// template, sorted by code.
pub fn catalogue_json() -> String {
    let mut list: Vec<&Template> = TEMPLATES.iter().collect();
    list.sort_by_key(|t| t.code);
    let mut map = Map::new();
    for t in list {
        map.insert(t.code.to_string(), Value::String(t.english.to_string()));
    }
    let mut s = serde_json::to_string_pretty(&Value::Object(map)).unwrap_or_default();
    s.push('\n');
    s
}

messages! {
    // ------------------------------------------------------------ general
    /// A platform name and a problem with the post for it (validation).
    PlatformProblem { platform: String, detail: Detail } = "platform_problem" => "{platform}: {detail}";
    /// The data is from a newer Posta (`Error::NewerData`).
    NewerData = "newer_version" => "This data was last opened by a newer version of Posta. Update Posta to continue.";

    // ------------------------------------------------------------ provider errors (their Display)
    ProviderTemporary { detail: Detail } = "provider_temporary" => "Temporary failure: {detail}";
    ProviderDisconnected { detail: Detail } = "provider_disconnected" => "Channel disconnected: {detail}";
    ProviderUnknown { detail: Detail } = "provider_unknown" => "Unknown outcome: {detail}";
    ProviderSignInExpired = "sign_in_expired" => "The sign-in for this channel has expired";

    // ------------------------------------------------------------ requests to a platform (providers/http.rs)
    ResponseUnreadable { error: String } = "response_unreadable" => "could not read the response: {error}";
    AcceptedResponseUnreadable { error: String } = "accepted_response_unreadable" => "the platform accepted the request but the response could not be read: {error}";
    /// A publish answered with a 5xx: never sent again.
    ServerErrorUnknown { status: u32, answer: String } = "server_error_unknown" => "the platform answered HTTP {status} ({answer}), so it is not known whether it went out";
    RetriesExhausted { detail: Detail, status: u32, answer: String } = "retries_exhausted" => "{detail} (HTTP {status}: {answer})";
    /// A publish answered with words the provider can't read as yes or no.
    UnclearAnswer { answer: String, status: u32 } = "unclear_answer" => "{answer} (HTTP {status}), so it is not known whether it went out";
    /// A rate-limited publish is not sent again.
    RateLimitedPublish { detail: Detail } = "rate_limited_publish" => "{detail}. Nothing was published; try again later";
    TooManyRequests { status: u32 } = "too_many_requests" => "The platform refused it because too many requests were sent (HTTP {status})";
    RateLimitedOrServerError { status: u32 } = "rate_limited_or_server_error" => "Rate limited or server error (HTTP {status})";
    PlatformHttpError { status: u32, answer: String } = "platform_http_error" => "HTTP {status}: {answer}";
    UnexpectedResponse { error: String } = "unexpected_response" => "unexpected response from the platform: {error}";
    AcceptedUnexpectedResponse { error: String } = "accepted_unexpected_response" => "the platform accepted the post but returned an unexpected response: {error}";
    InvalidRequest { error: String } = "invalid_request" => "invalid request: {error}";
    PlatformUnreachable { error: String } = "platform_unreachable" => "could not reach the platform: {error}";
    /// A channel connected with Posta's app, without a licence (or with one
    /// the broker refused).
    BrokerLicenceNeeded = "broker_licence_needed" => "Connect with Posta needs an active licence. Add yours in Settings";
    BrokerRefused { answer: String } = "broker_refused" => "Posta's sign-in service refused the request: {answer}";
    BrokerUnreachable { error: String } = "broker_unreachable" => "could not reach Posta's sign-in service: {error}";
    /// A channel connected with Posta's app stays on this computer: the
    /// person's own relay can't renew its sign-in.
    RelayPostaApp { platform: String } = "relay_posta_app" => "{platform} channels connected with Posta's app are sent from this computer for now";
    ConnectionFailedSending { error: String } = "connection_failed_sending" => "the connection failed while sending the post: {error}";
    SearchRateLimited { platform: String } = "search_rate_limited" => "{platform} is limiting searches right now. Wait a minute, then type again";
    SearchRefused { platform: String, answer: String } = "search_refused" => "{platform} refused the search: {answer}";
    SearchTrouble { platform: String, status: u32 } = "search_trouble" => "{platform} is having trouble right now (HTTP {status}). Try again in a moment";
    SearchFailed { platform: String, answer: String } = "search_failed" => "{platform} could not search: {answer}";

    // ------------------------------------------------------------ sending posts (scheduler.rs)
    /// Posta can't tell whether the post went out.
    NeedsReview { channel: String, detail: Detail } = "needs_review" => "This post was sent to {channel}, but Posta couldn't confirm it was published. Check the account before posting again, to avoid a duplicate. ({detail})";
    StoppedWhileSending = "stopped_while_sending" => "Posta stopped while sending it";
    ThreadEarlierNeedsReview = "thread_earlier_needs_review" => "Not sent: an earlier post in this thread needs review";
    ThreadEarlierFailed = "thread_earlier_failed" => "Not sent: an earlier post in this thread failed";
    PlatformNotInBuild = "platform_not_in_build" => "this channel's platform is not available in this build";
    NoAnswerInTime = "no_answer_in_time" => "the platform did not answer in time";
    InternalErrorSending = "internal_error_sending" => "internal error while sending";
    SignInNotRenewed = "sign_in_not_renewed" => "The sign-in expired and could not be renewed; reconnect the channel";
    SignInNotRenewedBecause { detail: Detail } = "sign_in_not_renewed_because" => "The sign-in expired and could not be renewed; reconnect the channel ({detail})";
    PrepareFailed { detail: Detail } = "prepare_failed" => "could not prepare the post: {detail}";
    MediaFileMissing { path: String } = "media_file_missing" => "A media file of this post is missing ({path})";
    ReplyParentNoAddress = "reply_parent_no_address" => "The post this replies to has no platform address";
    ChannelDisabled = "channel_disabled" => "The channel is disabled";
    ChannelNeedsReconnect = "channel_needs_reconnect" => "The channel needs to be reconnected before it can post";
    SignInMissing = "sign_in_missing" => "The channel's sign-in is missing; reconnect it";
    SignInMissingChecking = "sign_in_missing_checking" => "the channel's sign-in is missing";
    SignInUnreadable { detail: Detail } = "sign_in_unreadable" => "could not read the sign-in: {detail}";
    PostUnreadable { detail: Detail } = "post_unreadable" => "could not read the post: {detail}";
    StillProcessing { count: i64 } = "still_processing" => "the platform was still processing it after {count} status checks";
    SignInExpiredChecking = "sign_in_expired_checking" => "the sign-in expired while checking the post";
    SignInExpiredCheckingBecause { detail: Detail } = "sign_in_expired_checking_because" => "the sign-in expired while checking the post ({detail})";
    DisconnectedChecking { detail: Detail } = "disconnected_checking" => "the channel was disconnected while checking ({detail})";
    CheckNoAnswer = "check_no_answer" => "the status check did not answer in time";
    InternalErrorChecking = "internal_error_checking" => "internal error while checking";
    ChecksKeptFailing { detail: Detail } = "checks_kept_failing" => "the status checks kept failing: {detail}";
    AttemptFailedWillRetry { attempt: i64, max: i64, detail: Detail } = "attempt_failed_will_retry" => "Attempt {attempt} of {max} failed, will retry: {detail}";
    GaveUp { detail: Detail, count: i64 } = "gave_up" => "{detail} (gave up after {count} attempts)";

    // ------------------------------------------------------------ why a workspace is not sending
    /// The banner: "Posts in <workspace> are not being sent: <reason>".
    NotSending { workspace: String, reason: Detail } = "not_sending" => "Posts in {workspace} are not being sent: {reason}";
    SchedulerLockLost = "scheduler_lock_lost" => "The scheduler stopped because its lock file (scheduler.lock) was removed, which would let a second scheduler send the same posts. Restart Posta (or `posta daemon`) to send again.";
    SchedulerBusy = "scheduler_busy" => "Posta's scheduler is already running for this workspace (in the Posta app or another `posta daemon`). Only one may send its posts.";
    NoFileLocks { path: String, error: String } = "no_file_locks" => "Could not lock {path} ({error}); the folder may be on a drive that does not support file locks";
    DataNotOpened { detail: Detail } = "data_not_opened" => "its data could not be opened ({detail})";

    // ------------------------------------------------------------ workspace folders
    NotAWorkspaceFolder { path: String } = "not_a_workspace_folder" => "The folder {path} is inside Posta's workspaces folder but is not a workspace Posta made. Move it elsewhere to use it.";
    MarkerMissing { path: String, quoted: String, name: String } = "marker_missing" => "The workspace folder {path} has no workspace.json file, so Posta won't open or delete it (its saved keys could be mixed up with another workspace's). If this folder is the workspace {quoted}, repair it with `posta workspaces repair {name}`.";
    MarkerUnreadable { path: String, quoted: String, name: String } = "marker_unreadable" => "The workspace folder {path} has a workspace.json file Posta can't read, so Posta won't open or delete it (its saved keys could be mixed up with another workspace's). If this folder is the workspace {quoted}, repair it with `posta workspaces repair {name}`.";
    MarkerDamaged { path: String, quoted: String, name: String } = "marker_damaged" => "The workspace folder {path} has a damaged workspace.json file, so Posta won't open or delete it (its saved keys could be mixed up with another workspace's). If this folder is the workspace {quoted}, repair it with `posta workspaces repair {name}`.";
    MarkerOtherWorkspace { path: String, quoted: String, name: String } = "marker_other_workspace" => "The workspace folder {path} has a workspace.json file naming another workspace, so Posta won't open or delete it (its saved keys could be mixed up with another workspace's). If this folder is the workspace {quoted}, repair it with `posta workspaces repair {name}`.";
    WorkspaceNameMissing = "workspace_name_missing" => "Give the workspace a name.";
    WorkspaceNameTooLong { max: usize } = "workspace_name_too_long" => "Keep the workspace name under {max} characters.";
    WorkspaceOneEmoji = "workspace_one_emoji" => "Use a single emoji.";
    WorkspaceNameTaken { name: String } = "workspace_name_taken" => "There is already a workspace called {name}. Pick another name.";
    DefaultCantBeDeleted = "default_cant_be_deleted" => "The Default workspace can't be deleted.";
    WorkspaceRunningElsewhere { name: String } = "workspace_running_elsewhere" => "Posta is running for the {name} workspace (the app or `posta daemon`). Quit it or delete the workspace from the app.";
    WorkspaceSendingOne { name: String } = "workspace_sending_one" => "A post is being sent in the {name} workspace right now. Try again when it is done.";
    WorkspaceSendingMany { count: usize, name: String } = "workspace_sending_many" => "{count} posts are being sent in the {name} workspace right now. Try again when they are done.";

    // ------------------------------------------------------------ importing media (media.rs)
    MediaTooLargeImage { size: u64, max: u64 } = "media_too_large_image" => "this file is too large ({size} MB); Posta takes images up to {max} MB";
    MediaTooLargeVideo { size: u64, max: u64 } = "media_too_large_video" => "this file is too large ({size} MB); Posta takes videos up to {max} MB";
    MediaUnsupportedType { mime: String } = "media_unsupported_type" => "unsupported file type {mime}; allowed: JPEG, PNG, GIF, WebP, MP4";
    MediaNotAFile { path: String } = "media_not_a_file" => "{path} is not a regular file; pick an image or video file";
    MediaUnreadable { path: String, error: String } = "media_unreadable" => "could not read {path}: {error}";
    ImageUnreadable { error: String } = "image_unreadable" => "could not read the image: {error}";

    // ------------------------------------------------------------ plugs (plugs.rs): checks and activity
    PlugChoicesUnreadable { error: String } = "plug_choices_unreadable" => "the choices for other accounts can't be read ({error})";
    OthersCantRepost { platform: String } = "others_cant_repost" => "other accounts can't repost on {platform} in Posta";
    OthersCantReply { platform: String } = "others_cant_reply" => "other accounts can't reply on {platform} in Posta";
    OthersCantComment { platform: String } = "others_cant_comment" => "other accounts can't comment on {platform} in Posta";
    PlugChooseAccount = "plug_choose_account" => "choose at least one account to act on the post";
    PlugDelayTooLong = "plug_delay_too_long" => "the delay can be at most 7 days";
    PlugWriteText = "plug_write_text" => "write the text to post";
    PostaCantRepost { platform: String } = "posta_cant_repost" => "Posta can't repost automatically on {platform}";
    PostaCantReply { platform: String } = "posta_cant_reply" => "Posta can't reply automatically on {platform}";
    PostaCantComment { platform: String } = "posta_cant_comment" => "Posta can't comment automatically on {platform}";
    PlugLikesRange = "plug_likes_range" => "the number of likes must be between 1 and 10,000,000";
    RuleTurnedOff = "rule_turned_off" => "The rule was turned off";
    RuleRemoved = "rule_removed" => "The rule was removed";
    PostNotPublished = "post_not_published" => "The post was not published";
    PlugStoppedWhileSending = "plug_stopped_while_sending" => "Posta stopped while sending this. Check the account: it may have gone out";
    PostNoLongerPublished = "post_no_longer_published" => "The post is no longer published";
    PlugPostUnreadable { detail: Detail } = "plug_post_unreadable" => "Posta could not read the post ({detail})";
    LikesUnreadable { reason: Detail } = "likes_unreadable" => "The likes could not be read: {reason}";
    NoStatistics = "no_statistics" => "The platform gave no statistics for this post";
    NoLikeCount = "no_like_count" => "The platform gave no like count for this post";
    LikesBelowThreshold { likes: u64, needed: u32, count: u32 } = "likes_below_threshold" => "The post had {likes} of {needed} likes after {count} checks";
    RuleNoText = "rule_no_text" => "The rule has no text to reply with";
    NoCommentText = "no_comment_text" => "There is no text to comment with";
    PlugTryFailed { attempt: u32, max: u32, detail: Detail } = "plug_try_failed" => "Try {attempt} of {max} did not go through, trying again: {detail}";
    PostNoAddress = "post_no_address" => "The post has no address on the platform";
    ActorRemoved = "actor_removed" => "The account that should act was removed from Posta";
    ActorOtherPlatform = "actor_other_platform" => "The account that should act is on another platform";
    ChannelTurnedOff { channel: String } = "channel_turned_off" => "{channel} is turned off in Posta";
    ChannelReconnectFirst { channel: String } = "channel_reconnect_first" => "{channel} needs to be reconnected first";
    PlatformNotInThisBuild = "platform_not_in_this_build" => "This platform is not available in this build";
    ChannelSignInMissing { channel: String } = "channel_sign_in_missing" => "The sign-in of {channel} is missing; reconnect it";
    ChannelSignInNotRenewed { channel: String, detail: Detail } = "channel_sign_in_not_renewed" => "The sign-in of {channel} expired and could not be renewed; reconnect it ({detail})";
    ChannelSignInExpired { channel: String } = "channel_sign_in_expired" => "The sign-in of {channel} expired; reconnect it";
    PlugNoAnswer = "plug_no_answer" => "The platform did not answer in time. Check the account: it may have gone out";
    PlugUnconfirmed { detail: Detail } = "plug_unconfirmed" => "Posta could not confirm it went out. Check the account before doing it by hand ({detail})";
    ReplyStillProcessing = "reply_still_processing" => "the platform was still processing the reply";
    OwnPost = "own_post" => "An account can't act on its own post this way";

    // ------------------------------------------------------------ comment replies (comment_replies.rs)
    RepliesNotOnPlatform { platform: String } = "replies_not_on_platform" => "Posta can't reply to comments on {platform}";
    ReplyRuleNeedsKeyword = "reply_rule_needs_keyword" => "add at least one keyword";
    ReplyRuleTooManyKeywords { max: usize } = "reply_rule_too_many_keywords" => "a rule can have at most {max} keywords";
    ReplyKeywordTooLong { max: usize } = "reply_keyword_too_long" => "a keyword can be at most {max} characters";
    ReplyRuleNeedsText = "reply_rule_needs_text" => "write the reply";
    ReplyTextTooLong { max: usize, count: usize } = "reply_text_too_long" => "a reply can be at most {max} characters (this one has {count})";
    ReplyRulesFull { max: usize } = "reply_rules_full" => "a channel can have at most {max} reply rules";
    ReplyRuleOtherChannel = "reply_rule_other_channel" => "this rule belongs to another channel";
    RepliesNeedPermission { channel: String, permission: String } = "replies_need_permission" => "{channel} was connected without permission to manage comments ({permission}). Reconnect it with the comments choice ticked";
    RepliesPermissionRefused { platform: String, detail: Detail } = "replies_permission_refused" => "{platform} did not let Posta read or answer comments. Reconnect the channel with the comments choice ticked ({detail})";
    RepliesRateLimited { platform: String, minutes: i64 } = "replies_rate_limited" => "{platform} asked Posta to slow down. Posta tries again in {minutes} minutes";
    RepliesBlocked { platform: String, hours: i64, detail: Detail } = "replies_blocked" => "{platform} limited this account's activity, so Posta stopped replying for {hours} hours ({detail})";
    RepliesReadFailed { detail: Detail } = "replies_read_failed" => "Posta could not read the comments and tries again later ({detail})";
    ReplyCommentGone { platform: String, detail: Detail } = "reply_comment_gone" => "{platform} would not take a reply to this comment; it may have been deleted or hidden ({detail})";
    ReplyRefused { platform: String, detail: Detail } = "reply_refused" => "{platform} refused the reply ({detail})";
    ReplyTooOld { hours: i64 } = "reply_too_old" => "The comment is more than {hours} hours old, so Posta did not reply";
    RepliesHourCap { max: u32 } = "replies_hour_cap" => "Waiting: Posta sends at most {max} replies an hour from one account";
    RepliesDayCap { max: u32 } = "replies_day_cap" => "Waiting: Posta sends at most {max} replies a day from one account";
    ReplyWaitsForAccount = "reply_waits_for_account" => "Waiting until the account can reply again";
    // ------------------------------------------------------------ comment replies at the relay (relay/replies.rs)
    ReplyAtRelay = "reply_at_relay" => "Your relay sends this reply";
    RepliesAtRelay = "replies_at_relay" => "Your relay answers this channel's comments, also while this computer is off";
    RepliesRelayHanding = "replies_relay_handing" => "Handing this channel's comment replies to your relay; Posta tries again at the next sync";
    RepliesRelayTakingBack = "replies_relay_taking_back" => "Taking this channel's comment replies back from your relay; Posta tries again at the next sync";
    RepliesRelayNeedsUpdate = "replies_relay_needs_update" => "your relay is older than this Posta and can't answer comments yet. Choose \"Update relay\" in Settings first";
    RepliesRelayNotOnPlatform { platform: String } = "replies_relay_not_on_platform" => "your relay can't answer comments on {platform}";
    RepliesRelayNeedsRule = "replies_relay_needs_rule" => "turn on a rule first: the relay answers with this channel's rules";
    RepliesRelayUnreachable = "replies_relay_unreachable" => "your relay answers this channel's comments and Posta couldn't reach it, so nothing changed. Check the internet connection and try again";
    RepliesRelayBusy = "replies_relay_busy" => "your relay is answering this channel's comments right now; try again in a minute";
    RepliesRelayRefused { detail: Detail } = "replies_relay_refused" => "your relay did not take this channel's comment replies ({detail})";

    // ------------------------------------------------------------ checking a post (composer)
    PickChannel = "pick_channel" => "pick at least one channel";
    NeedsPublishAt = "needs_publish_at" => "a scheduled post needs publishAt";
    PublishAtPast = "publish_at_past" => "publishAt is in the past";
    UploadNoProgress = "upload_no_progress" => "the upload made no progress for 30 minutes. Check the internet connection and try again";
    UploadUnsettled = "upload_unsettled" => "the upload was almost done when the connection was lost, so the video may be there";
    UploadNotStopped { detail: Detail } = "upload_not_stopped" => "nothing was changed: the upload is almost done and Posta couldn't check it ({detail}). Try again when it is finished";
    UploadEnded = "upload_ended" => "nothing was changed: the upload ended just now. Look at the post first, it says how";
    AlreadyPublic = "already_public" => "the post is already public, so it can't be changed or deleted from Posta";
    HeldChangeFailed { platform: String, detail: Detail } = "held_change_failed" => "nothing was changed: {platform} holds this post and the change could not be made there ({detail})";
    HeldChangeUnclear { platform: String } = "held_change_unclear" => "{platform} did not say whether it made the change, so nothing was saved in Posta. Look at the post on {platform}, then save again";
    HeldUnscheduled { platform: String } = "held_unscheduled" => "this post is on {platform} but no longer scheduled there, so it did not go out. Publish it on {platform}, or send it again from here";
    HeldGone { platform: String } = "held_gone" => "this post was deleted on {platform}, so it did not go out";
    PostBeingSent = "post_being_sent" => "the post is being sent right now";
    AlreadyScheduledOnPlatform = "already_scheduled_on_platform" => "this post is already scheduled on the platform. Change it there, or delete it there and here and create a new one";
    NoRepeats { platform: String } = "no_repeats" => "{platform} posts can't repeat: every repeat would upload the same video again";
    NoThreads { platform: String } = "no_threads" => "{platform} does not support threads";
    NoMedia { platform: String } = "no_media" => "{platform} does not support media";
    PostsTooLong { platform: String, max: usize, count: usize } = "posts_too_long" => "{platform} posts can be at most {max} characters (this one has {count})";
    RepliesTooLong { platform: String, max: usize, count: usize } = "replies_too_long" => "{platform} thread replies can be at most {max} characters (this one has {count})";
    PostsTooLongHint { platform: String, max: usize, count: usize, hint: Detail } = "posts_too_long_hint" => "{platform} posts can be at most {max} characters (this one has {count}). {hint}";
    RepliesTooLongHint { platform: String, max: usize, count: usize, hint: Detail } = "replies_too_long_hint" => "{platform} thread replies can be at most {max} characters (this one has {count}). {hint}";
    FieldRequired { field: String } = "field_required" => "{field} is required";
    FieldNumber { field: String } = "field_number" => "{field} must be a number";
    FieldOnOff { field: String } = "field_on_off" => "{field} must be on or off";
    FieldUnknownChoice { field: String, choice: String } = "field_unknown_choice" => "{field} has an unknown choice `{choice}`";
    FieldTooLong { field: String, max: usize } = "field_too_long" => "{field} can be at most {max} characters";
    PostEmpty = "post_empty" => "the post is empty";
    AltTooLong { max: usize } = "alt_too_long" => "alt text can be at most {max} characters";
    RepliesNeedCommentPermission = "replies_need_comment_permission" => "thread replies are posted as comments, and this channel was connected without permission to comment. Reconnect it in Channels with \"Comments: post and reply\" turned on, or remove the replies";
    // X
    XLengthHint = "x_length_hint" => "X counts links as 23 and some characters as 2. If your account has X Premium, turn on \"Verified account\" to allow up to 4,000";
    XEmpty = "x_empty" => "add some text or media: X does not accept an empty post";
    XFileType { mime: String } = "x_file_type" => "X does not accept {mime} files; use JPEG, PNG, GIF, WebP, MP4 or MOV";
    XPicturesOrVideo = "x_pictures_or_video" => "X posts can have up to 4 pictures or one video, not both";
    XTooManyPictures = "x_too_many_pictures" => "X posts can have at most 4 pictures";
    XCommunityUrl = "x_community_url" => "Invalid X community URL. It should be in the format: https://x.com/i/communities/1493446837214187523";
    // YouTube
    YoutubeNoEdit = "youtube_no_edit" => "Posta can't change a video after it is published; change it in YouTube Studio";
    YoutubeNeedsVideo = "youtube_needs_video" => "a YouTube post is one MP4 video";
    YoutubeTitleCharacters = "youtube_title_characters" => "the title can't contain < or > (YouTube doesn't allow them)";
    YoutubeTextCharacters = "youtube_text_characters" => "the description can't contain < or > (YouTube doesn't allow them)";
    YoutubeTagsTooLong { count: usize } = "youtube_tags_too_long" => "YouTube takes at most 500 characters of tags in total (these are {count})";
    YoutubeCoverType = "youtube_cover_type" => "the thumbnail must be a JPEG or PNG picture";
    YoutubeNoChannel = "youtube_no_channel" => "this Google account has no YouTube channel. Create a channel at youtube.com first, then connect again";
    YoutubeApiOff = "youtube_api_off" => "YouTube Data API v3 is turned off in your Google project. Turn it on in the Google Cloud console, wait a few minutes and try again";
    YoutubeSignInEnded = "youtube_sign_in_ended" => "the YouTube sign-in has ended; reconnect the channel. If this happens every 7 days, your Google app is still in \"Testing\": publish it in the Google Cloud console";
    YoutubeDailyLimit = "youtube_daily_limit" => "your Google project has used up YouTube's daily limit. It resets at midnight Pacific time; send the post again after that";
    YoutubeChannelLimit = "youtube_channel_limit" => "this channel has uploaded as many videos as YouTube allows for now. Try again in 24 hours";
    YoutubeFileChanged { file: String } = "youtube_file_changed" => "the video file {file} changed during the upload, so Posta stopped. Add the video again";
    YoutubeFileGone { file: String } = "youtube_file_gone" => "the video file {file} can't be read any more. Add the video again";
    YoutubeUnreadable = "youtube_unreadable" => "YouTube can't read this video file. Export it again as MP4 (H.264 and AAC) and add it again";
    YoutubeBrokeOff = "youtube_broke_off" => "YouTube says the upload was cut off. Send the post again";
    YoutubeDuplicate = "youtube_duplicate" => "YouTube rejected this video: the same video is already on YouTube";
    YoutubeTooLong = "youtube_too_long" => "YouTube rejected this video because it is too long. Videos over 15 minutes need a channel verified by phone: youtube.com/verify";
    YoutubeCopyright = "youtube_copyright" => "YouTube rejected this video because of a copyright or trademark claim. YouTube Studio has the details";
    YoutubeRules = "youtube_rules" => "YouTube rejected this video because it breaks YouTube's rules. YouTube Studio has the details";
    YoutubeAccountClosed = "youtube_account_closed" => "YouTube rejected this video because the channel is closed or suspended";
    YoutubeRejected { reason: String } = "youtube_rejected" => "YouTube did not accept this video ({reason}). YouTube Studio may have the details";
    YoutubeThumbnailRefused { detail: Detail } = "youtube_thumbnail_refused" => "the video is on YouTube, but its thumbnail could not be set ({detail}). Set it in YouTube Studio. Custom thumbnails need a channel verified by phone: youtube.com/verify";
    YoutubeSessionGone = "youtube_session_gone" => "YouTube no longer knows this upload, and its last part had been sent, so the video may be on YouTube";
    // Pinterest
    PinterestNeedsMedia = "pinterest_needs_media" => "add a picture or a video: a pin needs one";
    PinterestPicturesOrVideo = "pinterest_pictures_or_video" => "a pin is 1 to 5 pictures or one video, not both";
    PinterestOneVideo = "pinterest_one_video" => "a pin can have only one video";
    PinterestTooManyPictures { max: usize, count: usize } = "pinterest_too_many_pictures" => "a pin can have at most {max} pictures (this one has {count})";
    PinterestNoGif = "pinterest_no_gif" => "Pinterest doesn't take GIF pictures from apps; use JPEG, PNG or WebP";
    PinterestSizes { first: String, n: usize, other: String } = "pinterest_sizes" => "all pictures of a pin must have the same size: picture 1 is {first}, picture {n} is {other}";
    PinterestLink = "pinterest_link" => "the link must be a web address that starts with https:// or http://";
    PinterestBoardNumber = "pinterest_board_number" => "the board must be the number of one of your boards, not its name; choose it from the list of boards";
    PinterestNoTestVideo = "pinterest_no_test_video" => "Pinterest's test area takes pictures only, no video. For video, Pinterest has to give your app Standard access";
    PinterestTrialApp = "pinterest_trial_app" => "Pinterest hasn't given this app Standard access yet, so it can't post public pins. Until it does, connect Pinterest again with \"My app has Trial access\"";
    PinterestBoardGone = "pinterest_board_gone" => "the board is no longer there on Pinterest; choose another one";
    PinterestBoardNotAllowed = "pinterest_board_not_allowed" => "this Pinterest account may not add pins to this board; choose one of your own boards";
    PinterestLinkBlocked = "pinterest_link_blocked" => "Pinterest blocked the link of this pin because it may lead to spam. Check the link, or ask Pinterest about your website";
    PinterestNotProcessed = "pinterest_not_processed" => "Pinterest could not process the video. Try another file: MP4 with H.264 video works best";
    PinterestFileRefused { detail: Detail } = "pinterest_file_refused" => "Pinterest did not take the video file: {detail}";
    PinterestMaybePosted = "pinterest_maybe_posted" => "Posta was stopped while the pin was being created, so it may be on Pinterest already";
    PinterestNeedsBusiness = "pinterest_needs_business" => "Pinterest doesn't let this app read the account's boards. New apps can need a business account for that: switch your Pinterest account to a business account (it is free), then try again";
    // TikTok
    TiktokNoThreads = "tiktok_no_threads" => "TikTok does not support threads";
    TiktokNeedsMedia = "tiktok_needs_media" => "add a video or at least one photo: a TikTok post needs media";
    TiktokVideoOrPhotos = "tiktok_video_or_photos" => "a TikTok post is one video, or one or more photos, not both";
    TiktokTooManyPhotos { max: usize, count: usize } = "tiktok_too_many_photos" => "a TikTok photo post can have at most {max} photos (this one has {count})";
    TiktokPhotoType { n: usize, mime: String } = "tiktok_photo_type" => "photo {n} is {mime}; TikTok takes JPEG, PNG (sent as JPEG) or WebP";
    TiktokPhotoTooBig { n: usize, width: u32, height: u32, max: u32 } = "tiktok_photo_too_big" => "photo {n} is {width}x{height}; TikTok allows at most {max} px on the shorter side";
    TiktokTitleTooLong = "tiktok_title_too_long" => "the title can be at most 90 characters";
    TiktokChooseAudience = "tiktok_choose_audience" => "choose who can see this post: TikTok has no default, you pick it for every post (or send it to your TikTok inbox as a draft)";
    TiktokDisclosure = "tiktok_disclosure" => "you turned on content disclosure: choose \"Your brand\", \"Branded content\", or both";
    TiktokBrandedPrivate = "tiktok_branded_private" => "branded content can't be private: choose another audience than \"Only me\", or turn off \"Branded content\"";
    // LinkedIn
    LinkedinCommentsText = "linkedin_comments_text" => "Comments can only contain text.";
    LinkedinCarousel = "linkedin_carousel" => "Carousel can only be created with 2 or more images and no videos.";
    LinkedinOneVideo = "linkedin_one_video" => "Can have maximum 1 media when selecting a video.";
    LinkedinTooManyImages { max: usize, count: usize } = "linkedin_too_many_images" => "LinkedIn posts can have at most {max} images (this one has {count})";
    // Facebook
    FacebookStoryNoReplies = "facebook_story_no_replies" => "a Facebook story can't have thread replies; remove them, or post it as a Post";
    FacebookStoryNeedsMedia = "facebook_story_needs_media" => "a Facebook story needs at least one photo or video";
    FacebookVideoMp4 = "facebook_video_mp4" => "Facebook videos must be MP4 files";
    FacebookCommentNoVideo = "facebook_comment_no_video" => "Facebook comments can't contain a video";
    FacebookCommentOnePhoto = "facebook_comment_one_photo" => "a Facebook comment can have at most one photo";
    FacebookVideoOrPhotos = "facebook_video_or_photos" => "a Facebook post can have one video, or photos, but not both";
    FacebookLinkScheme = "facebook_link_scheme" => "the link must start with http:// or https://";
    FacebookPhotoType { mime: String } = "facebook_photo_type" => "Facebook accepts JPEG, PNG, GIF, BMP and TIFF photos, not {mime}";
    FacebookPhotoTooBig = "facebook_photo_too_big" => "Facebook photos can be at most 10 MB";
    // Instagram
    InstagramCommentText = "instagram_comment_text" => "the first comment can only be text; move the photos or videos to the post";
    InstagramCommentEmpty = "instagram_comment_empty" => "the comment is empty";
    InstagramNeedsMedia = "instagram_needs_media" => "Instagram posts need at least one photo or video";
    InstagramTooManyItems { max: usize, count: usize } = "instagram_too_many_items" => "Instagram takes at most {max} photos or videos in one post (this one has {count})";
    InstagramTooManyCollaborators { max: usize } = "instagram_too_many_collaborators" => "Instagram takes at most {max} collaborators";
    InstagramTrialReelOneVideo = "instagram_trial_reel_one_video" => "a Trial Reel can only have one video";
    InstagramTrialReelVideo = "instagram_trial_reel_video" => "a Trial Reel must be a video";
    InstagramFileType { mime: String } = "instagram_file_type" => "Instagram takes photos (JPEG, or PNG, GIF and WebP converted to JPEG) and MP4 videos, not {mime}";
    InstagramCommentPermission { permission: String } = "instagram_comment_permission" => "first comments need the {permission} permission, which this channel was connected without. Add it to your Meta app's Instagram use case, then reconnect the channel in Channels with \"Comments: post and reply\" turned on, or remove the replies";
    // Threads, Bluesky, Mastodon
    ThreadsNeedsText = "threads_needs_text" => "a Threads post without photos or videos needs text";
    VideoTooLarge { platform: String, max: u64, size: u64 } = "video_too_large" => "{platform} takes videos of up to {max} MB (this one is {size} MB). Export a smaller file";
    VideoTooLong { platform: String, max: u64, length: String } = "video_too_long" => "{platform} takes videos of up to {max} min here (this one is {length}). Use a shorter one";
    ThreadsTooManyItems { max: usize, count: usize } = "threads_too_many_items" => "Threads takes at most {max} photos or videos in one post (this one has {count})";
    ThreadsFileType { mime: String } = "threads_file_type" => "Threads takes JPEG and PNG photos and MP4 or MOV videos, not {mime}";
    ThreadsTooManyLinks { max: usize, count: usize } = "threads_too_many_links" => "Threads allows at most {max} links in one post (this one has {count})";
    BlueskyTooManyImages { max: usize } = "bluesky_too_many_images" => "Bluesky allows at most {max} images per post";
    BlueskyNoVideo = "bluesky_no_video" => "Posta can't send video to Bluesky yet";
    MastodonTooManyMedia { max: usize } = "mastodon_too_many_media" => "Mastodon allows at most {max} attachments per post";

    // ------------------------------------------------------------ why statistics are not shown (analytics.rs)
    AnalyticsUnreachable { platform: String, detail: Detail } = "analytics_unreachable" => "Posta could not reach {platform} ({detail}). Try again in a few minutes.";
    AnalyticsSignInExpired { platform: String } = "analytics_sign_in_expired" => "The {platform} sign-in has expired. Reconnect the channel in Channels.";
    AnalyticsNotYet { platform: String } = "analytics_not_yet" => "Posta can't read statistics from {platform} yet. They are planned for a later version.";
    PostAnalyticsNotYet { platform: String } = "post_analytics_not_yet" => "Posta can't read post statistics from {platform} yet. They are planned for a later version.";
    AnalyticsDays { platform: String, days: String } = "analytics_days" => "{platform} statistics are available for the last {days} days";
    StatsAfterPublish = "stats_after_publish" => "Statistics appear once the post is published.";
    StatsFirstPost = "stats_first_post" => "Statistics are shown for the first post of a thread.";
    StatsNoPostId { platform: String } = "stats_no_post_id" => "Posta has no {platform} id for this post, so it can't ask for its statistics.";
    StatsNotAllowed { platform: String } = "stats_not_allowed" => "{platform} did not allow Posta to read statistics for this channel. Check the permissions of your {platform} app or access token, then reconnect the channel in Channels.";
    StatsNotAllowedOption { platform: String, option: String } = "stats_not_allowed_option" => "{platform} did not allow Posta to read statistics for this channel. Check the permissions of your {platform} app or access token, then reconnect the channel in Channels with \"{option}\" turned on.";
    StatsNeedPermission { permission: String, platform: String } = "stats_need_permission" => "Statistics need the {permission} permission, which this channel was connected without. Add it to your {platform} developer app, then reconnect the channel in Channels.";
    StatsNeedPermissionOption { permission: String, platform: String, option: String } = "stats_need_permission_option" => "Statistics need the {permission} permission, which this channel was connected without. Add it to your {platform} developer app, then reconnect the channel in Channels with \"{option}\" turned on.";
    // The same, followed by the platform's own words.
    StatsNotAllowedSaid { platform: String, answer: String } = "stats_not_allowed_said" => "{platform} did not allow Posta to read statistics for this channel. Check the permissions of your {platform} app or access token, then reconnect the channel in Channels. {platform} said: {answer}";
    StatsNotAllowedOptionSaid { platform: String, option: String, answer: String } = "stats_not_allowed_option_said" => "{platform} did not allow Posta to read statistics for this channel. Check the permissions of your {platform} app or access token, then reconnect the channel in Channels with \"{option}\" turned on. {platform} said: {answer}";
    StatsNeedPermissionSaid { permission: String, platform: String, answer: String } = "stats_need_permission_said" => "Statistics need the {permission} permission, which this channel was connected without. Add it to your {platform} developer app, then reconnect the channel in Channels. {platform} said: {answer}";
    StatsNeedPermissionOptionSaid { permission: String, platform: String, option: String, answer: String } = "stats_need_permission_option_said" => "Statistics need the {permission} permission, which this channel was connected without. Add it to your {platform} developer app, then reconnect the channel in Channels with \"{option}\" turned on. {platform} said: {answer}";
    StatsAccountUnreachable { platform: String, answer: String } = "stats_account_unreachable" => "{platform} can't reach this account with the channel's sign-in any more. The account may have been unlinked or removed, or Posta's access to it taken away. Reconnect the channel in Channels. {platform} said: {answer}";
    StatsPostGone { platform: String, answer: String } = "stats_post_gone" => "{platform} can't find this post any more. It may have been deleted or hidden. {platform} said: {answer}";
    // ------------------------------------------------------------ posts on the platform (live edits, listing)
    BlueskyNoEdit = "bluesky_no_edit" => "Bluesky doesn't let anyone change a post after it is published; delete it and post again instead";
    FacebookEditPostsOnly = "facebook_edit_posts_only" => "Facebook lets apps change the text of a Page post only; stories, videos and reels can't be changed";
    InstagramNoEdit = "instagram_no_edit" => "Instagram doesn't let apps change a caption after the post is published; change it in the Instagram app";
    LinkedinNoPostList = "linkedin_no_post_list" => "LinkedIn lets only apps it has approved read your posts, so Posta can't list them. Open the post on LinkedIn and copy its address instead";
    LinkedinEditPostsOnly = "linkedin_edit_posts_only" => "Posta can change only a LinkedIn post this way, not a comment";

    // ------------------------------------------------------------ notifications (notices.rs)
    NoticePublished { channel: String } = "notice_published" => "Posted to {channel}";
    NoticeLive { platform: String } = "notice_live" => "Your post is live on {platform}";
    NoticeLiveQuote { platform: String, preview: String } = "notice_live_quote" => "Your post is live on {platform}: “{preview}”";
    NoticePublishedMany { count: usize } = "notice_published_many" => "{count} posts published";
    NoticePublishedManyBody { names: Detail } = "notice_published_many_body" => "Posted to {names}.";
    NoticeFailed { channel: String } = "notice_failed" => "Couldn’t post to {channel}";
    NoticeFailedOpen = "notice_failed_open" => "Open the post to see what went wrong.";
    NoticeFailedMany { count: usize } = "notice_failed_many" => "{count} posts couldn’t be sent";
    NoticeFailedManyBody { names: Detail } = "notice_failed_many_body" => "To {names}. Open Posta to see what went wrong.";
    NoticeAttention { channel: String } = "notice_attention" => "A post to {channel} needs you";
    NoticeAttentionOpen = "notice_attention_open" => "Open the post to decide what to do.";
    NoticeAttentionMany { count: usize } = "notice_attention_many" => "{count} posts need you";
    NoticeAttentionManyBody { names: Detail } = "notice_attention_many_body" => "To {names}. Open Posta to send them or keep them as drafts.";
    NoticeReconnect { channel: String } = "notice_reconnect" => "Reconnect {channel}";
    NoticeReconnectBody { platform: String } = "notice_reconnect_body" => "Posta is no longer signed in to {platform}. Posts to it can’t go out until you reconnect it.";
    NoticeReconnectMany { count: usize } = "notice_reconnect_many" => "{count} channels need reconnecting";
    NoticeReconnectManyBody { names: Detail } = "notice_reconnect_many_body" => "Posta is no longer signed in to {names}. Posts to them can’t go out until you reconnect them.";
    /// "A, B and C": the last two names of a short list.
    NamesAnd { first: String, last: String } = "names_and" => "{first} and {last}";
    /// "A, B, C and 2 more".
    NamesMore { names: String, count: usize } = "names_more" => "{names} and {count} more";
    /// A notification's title with its workspace, when there are several.
    WorkspaceNotice { workspace: String, title: Detail } = "workspace_notice" => "{workspace} · {title}";

    // ------------------------------------------------------------ settings tests: feeds, webhooks, email, links, storage
    FeedUnreadable { detail: Detail } = "feed_unreadable" => "Posta could not read this feed. {detail}";
    FeedNoChannels = "feed_no_channels" => "This feed has no channels left to post to. Pick channels, and new items will be posted again.";
    FeedSavedAsDraft { detail: Detail } = "feed_saved_as_draft" => "Saved as a draft because it could not be scheduled: {detail}";
    FeedItemSavedAsDraft { title: String, detail: Detail } = "feed_item_saved_as_draft" => "“{title}” was saved as a draft: {detail}";
    WebhookStatus { status: u32 } = "webhook_status" => "The address answered with status {status}.";
    DeliveryLogUnreadable = "delivery_log_unreadable" => "The delivery log could not be read.";
    SetUpEmailFirst = "set_up_email_first" => "Set up email first.";
    NoShortener = "no_shortener" => "no link shortener is set up. Choose one in Settings, Links";
    ShortenerAccepted { service: String } = "shortener_accepted" => "{service} accepted the key";
    NoShortenerNow = "no_shortener_now" => "No link shortener is set up now";
    BucketEnterName = "bucket_enter_name" => "Enter the bucket name";
    BucketEnterKeyId = "bucket_enter_key_id" => "Enter the access key ID";
    BucketEnterSecret = "bucket_enter_secret" => "Enter the secret access key";
    NoBucket = "no_bucket" => "no storage bucket is set up";
    BucketFetchFailed { host: String, error: String } = "bucket_fetch_failed" => "The file was uploaded but could not be fetched from {host}: {error}";
    BucketRedirects { status: u32 } = "bucket_redirects" => "The file's address redirects (HTTP {status}); platforms need a direct link";
    BucketNotPublic { status: u32 } = "bucket_not_public" => "The file was uploaded but its address answered HTTP {status}. If you set a public URL, check that the bucket is public at that address";
    BucketWrongFile = "bucket_wrong_file" => "The file's address did not return the uploaded file";
    BucketWrongType { content_type: String } = "bucket_wrong_type" => "The file's address served it as `{content_type}` instead of text/plain";
    BucketDeleteFailed { detail: Detail } = "bucket_delete_failed" => "Upload and download work, but deleting failed: {detail}";
    BucketWrongSecret = "bucket_wrong_secret" => "the storage bucket rejected the secret access key";
    BucketRefused { code: String } = "bucket_refused" => "the storage bucket refused access ({code}); check the keys and their permissions";
    BucketNotFound = "bucket_not_found" => "the storage bucket was not found; check its name and endpoint";
    BucketHttp { status: u32, code: String } = "bucket_http" => "the storage bucket answered HTTP {status} {code}";
    // ------------------------------------------------------------ Posta Relay
    RelayPlatformNotYet { platform: String } = "relay_platform_not_yet" => "your relay can't send {platform} posts yet";
    RelayMediaNotYet { platform: String } = "relay_media_not_yet" => "your relay can't send {platform} posts with pictures or video yet";
    RelayRepliesNotYet { platform: String } = "relay_replies_not_yet" => "your relay can't send {platform} threads yet";
    RelayMediaNeedsR2 = "relay_media_needs_r2" => "your relay sends pictures and video only from an R2 media bucket in the same Cloudflare account, bound to it when it was set up or updated, so this post needs your computer on";
    RelayMediaNeedsUpdate = "relay_media_needs_update" => "your relay needs an update to send pictures and video (Settings, Relay, Update relay)";
    RelayNeedsUpdate { platform: String } = "relay_needs_update" => "your relay needs an update to send {platform} posts (Settings, Relay, Update relay)";
    RelayLinkedinCarousel = "relay_linkedin_carousel" => "your relay can't turn pictures into LinkedIn's PDF carousel yet, so a carousel post needs your computer on";
    /// Not written since 0.26 (the relay uploads LinkedIn pictures and
    /// video); kept so notes stored earlier are read.
    RelayLinkedinMedia = "relay_linkedin_media" => "your relay sends LinkedIn text posts but not pictures, video or documents yet (LinkedIn has to finish an upload before the post, which Posta waits for on your computer), so this post needs your computer on";
    RelayLinkedinLink = "relay_linkedin_link" => "your relay can't make LinkedIn's link preview (Posta reads the linked page when it sends the post), so a LinkedIn post with a link needs your computer on";
    RelayMediaUploadFailed { detail: Detail } = "relay_media_upload_failed" => "the media could not be put in your bucket for the relay ({detail}), so this post stays on this computer";
    RelayMediaTooBig { platform: String, limit: String } = "relay_media_too_big" => "a file is larger than your relay can send to {platform} ({limit}), so this post needs your computer on";
    RelayVideoNotYet { platform: String } = "relay_video_not_yet" => "your relay sends pictures to {platform} but not video or animated GIFs yet, so this post needs your computer on";
    /// Not written since 0.26 (the relay sends stories with several
    /// items); kept so notes stored earlier are read.
    RelayStoriesOne = "relay_stories_one" => "your relay sends an Instagram story with one picture or video; a story with several needs your computer on";
    /// Not written since 0.26 (the relay sends the chosen cover picture);
    /// kept so notes stored earlier are read.
    RelayCoverImage = "relay_cover_image" => "your relay can't send a video with a chosen cover picture (a chosen frame works), so this post needs your computer on";
    /// Not written since 0.21 (TikTok videos go to the relay; photo posts
    /// say `relay_tiktok_photos`); kept so notes stored earlier are read.
    RelayTikTok = "relay_tiktok" =>"your relay can't upload to TikTok yet (TikTok fetches videos only from a domain verified with TikTok, which the relay's address is not), so TikTok posts need your computer on";
    RelayTikTokPhotos = "relay_tiktok_photos" => "your relay sends TikTok photo posts only when your storage bucket has a public address on your own domain, verified with TikTok (an r2.dev address can't be), so this post needs your computer on. TikTok videos can go to the relay";
    /// No longer given since 0.25 (LinkedIn text posts go to the relay); kept so stored notes still read.
    RelayLinkedIn = "relay_linkedin" => "your relay can't send LinkedIn posts yet (LinkedIn names a new post only in a response header your relay can't read yet), so LinkedIn posts need your computer on";
    RelayHeldByPlatform { platform: String } = "relay_held_by_platform" => "{platform} holds this post itself until its time";
    RelaySignInRunsOut { platform: String } = "relay_sign_in_runs_out" => "the {platform} sign-in runs out before this post's time; Posta hands it to your relay once the sign-in is renewed";
    RelayTooSoon = "relay_too_soon" => "it goes out too soon to hand it to your relay";
    RelayNotSetUp = "relay_not_set_up" => "no relay is set up";
    RelayAutoOff = "relay_auto_off" => "\"Use the relay when possible\" is turned off";
    RelayUnreachableChange = "relay_unreachable_change" => "your relay holds this post and Posta couldn't reach it. Check the internet connection and try again";
    RelayStartedChange = "relay_started_change" => "your relay has started sending this post, so it can't be changed now";
    RelayUnclear { detail: Detail } = "relay_unclear" => "your relay sent it but couldn't confirm it was published ({detail})";
    RelayPartlyPublished { published: u64, total: u64, detail: Detail } = "relay_partly_published" => "your relay published {published} of the {total} stories, then couldn't confirm the next one ({detail}); the rest were not sent";
    RelayLostPost = "relay_lost_post" => "your relay no longer knows this post, and its time has passed";
    RelayLeaseUnreachable = "relay_lease_unreachable" => "your relay renews this account's sign-in and Posta couldn't reach it; try again in a moment";
    RelayLeaseBusy = "relay_lease_busy" => "your relay is sending a post for this account right now; try again in a minute";
    RelayRefused { detail: Detail } = "relay_refused" => "your relay did not take this post ({detail})";
    RelayLate = "relay_late" => "your relay could not send it on time, so it is back on this computer";
    RelaySelfTestFailed { detail: Detail } = "relay_self_test_failed" => "your relay is deployed but did not pass its test ({detail}). Try \"Check relay\" in a minute";
    CloudflareTokenRejected = "cloudflare_token_rejected" => "Cloudflare did not accept this token. Copy it again from the Cloudflare page, or create a new one with the link";
    CloudflareNeedsPermission { detail: Detail } = "cloudflare_needs_permission" => "this Cloudflare token is missing a permission Posta needs ({detail}). Create a new one with the link, which fills them in";
    CloudflareManyAccounts { names: String } = "cloudflare_many_accounts" => "this token can use several Cloudflare accounts; choose one: {names}";
    CloudflareFailed { detail: Detail } = "cloudflare_failed" => "Cloudflare refused a step of the setup ({detail})";
    RelayStillRunning { count: usize } = "relay_still_running" => "{count} posts are being sent by your relay right now. Try removing it again in a few minutes";
    RelayForgotten = "relay_forgotten" => "your relay held it and was forgotten before it reported back; if that relay is still running, it may have sent it or may still send it";
    RelayForgottenBack = "relay_forgotten_back" => "your relay was forgotten, so this post is sent from this computer; if that relay is still running somewhere, it may send it too";
    RelayForgottenReply = "relay_forgotten_reply" => "your relay was forgotten before it reported this reply";
    // ------------------------------------------------------------ browser sign-in (connect.rs)
    SignInCancelled = "sign_in_cancelled" => "the sign-in was cancelled";
    SignInTimedOut = "sign_in_timed_out" => "the sign-in timed out. Start again, or paste the address the browser ended on";
    /// The platform came back with an error about permissions while the
    /// sign-in asked for optional ones: the developer app lacks them.
    /// `app`: where the permission is added (`Meta app`).
    SignInScopeRefused { app: String, permission: String } = "sign_in_scope_refused" => "the sign-in was refused because your {app} doesn't have {permission} yet. Add it there first, or connect again without that choice";
    /// Signed in, but an optional permission was not granted: connected
    /// without the choice that needs it.
    OptionNotGranted { option: String, permission: String, app: String } = "option_not_granted" => "Connected without “{option}”: {permission} was not granted at sign-in. To turn it on later, add {permission} to your {app}, then reconnect the channel in Channels with that choice ticked.";
    LinkedinNoStats = "linkedin_no_stats" => "LinkedIn shares statistics only with apps it has approved for its Community Management API, after a review. Posta connects your personal profile with LinkedIn's self-serve products (Share on LinkedIn and Sign in with LinkedIn), which can publish posts but can't read follower counts or post statistics. Open your post on LinkedIn to see its numbers.";

    // ------------------------------------------------------------ AI on this computer (ai_local.rs, ai_apple.rs)
    AiLocalNotRunning { app: String } = "ai_local_not_running" => "Posta couldn’t reach {app} on this computer. Open {app} and check that its local server is on, then try again.";
    AiLocalModelMissing { app: String, model: String } = "ai_local_model_missing" => "{app} doesn’t have the model “{model}”. Download it in {app}, or pick an installed model in Settings → AI.";
    AiLocalNotLoaded { app: String, model: String } = "ai_local_not_loaded" => "{app} hasn’t loaded the model “{model}”. Load it in {app} (or wait until it has finished loading), then try again.";
    AiLocalOutOfMemory { app: String, model: String } = "ai_local_out_of_memory" => "This computer doesn’t have enough free memory for {app} to run “{model}”. Close other apps, or pick a smaller model in Settings → AI.";
    AiLocalTimeout { app: String } = "ai_local_timeout" => "{app} took too long to answer. Models on this computer can be slow: try a smaller model or a shorter text.";
    AiLocalNeedsKey { app: String } = "ai_local_needs_key" => "{app} asks for an API key. Turn its key off in {app}, or set it up as “Another service” in Settings → AI with its key.";
    AiLocalFailed { app: String, answer: String } = "ai_local_failed" => "{app} couldn’t write this: {answer}";
    AiLocalNotLoopback = "ai_local_not_loopback" => "A model on this computer needs an address on this computer, such as http://127.0.0.1:11434/v1. For a service elsewhere, choose “Another service” in Settings → AI";
    AiLocalNoModel = "ai_local_no_model" => "Pick a model in Settings → AI to use the model on this computer.";
    AiLocalWorks { model: String, app: String } = "ai_local_works" => "It works: {model} answered in {app}, on this computer.";
    AiAppleNotMac = "ai_apple_not_mac" => "Apple Intelligence is only available on a Mac.";
    AiAppleNotInBuild = "ai_apple_not_in_build" => "This copy of Posta was built without Apple Intelligence.";
    AiAppleOsTooOld = "ai_apple_os_too_old" => "Apple Intelligence in Posta needs macOS 26 or later.";
    AiAppleNotEligible = "ai_apple_not_eligible" => "This Mac doesn’t support Apple Intelligence.";
    AiAppleTurnedOff = "ai_apple_turned_off" => "Apple Intelligence is turned off. Turn it on in System Settings → Apple Intelligence & Siri.";
    AiAppleNotReady = "ai_apple_not_ready" => "Apple Intelligence is still getting ready on this Mac (its model may be downloading). Try again later.";
    AiAppleUnknown = "ai_apple_unknown" => "Posta couldn’t check Apple Intelligence on this Mac.";
    AiAppleTooLong = "ai_apple_too_long" => "This text is too long for Apple Intelligence, which reads only a few pages at a time. Use a shorter text, or another AI service in Settings → AI.";
    AiAppleUnsupportedLanguage = "ai_apple_unsupported_language" => "Apple Intelligence doesn’t support this language yet. Use another AI service in Settings → AI for it.";
    AiAppleRefused = "ai_apple_refused" => "Apple Intelligence declined to write this. Try different wording.";
    AiAppleBusy = "ai_apple_busy" => "Apple Intelligence is busy. Try again in a moment.";
    AiAppleTimeout = "ai_apple_timeout" => "Apple Intelligence took too long to answer. Try a shorter text.";
    AiAppleFailed { error: String } = "ai_apple_failed" => "Apple Intelligence couldn’t write this: {error}";
    AiAppleWorks = "ai_apple_works" => "It works: Apple Intelligence answered on this Mac.";
    // Signed-in AI tools on this computer (`ai_cli`): Claude Code, Codex, Gemini CLI.
    AiToolNotFound { tool: String } = "ai_tool_not_found" => "Posta couldn’t find {tool} on this computer. Install it and sign in, then press Rescan in Settings → AI.";
    AiToolNotSignedIn { tool: String } = "ai_tool_not_signed_in" => "{tool} isn’t signed in. Open a terminal, run {tool} and sign in, then try again.";
    AiToolLimit { tool: String } = "ai_tool_limit" => "{tool} says your plan’s usage limit is reached. Wait until it resets, or choose another AI in Settings → AI.";
    AiToolTimeout { tool: String } = "ai_tool_timeout" => "{tool} took too long to answer (4 minutes). Try again, or try a shorter text.";
    AiToolUnreadable { tool: String } = "ai_tool_unreadable" => "Posta couldn’t read {tool}’s answer. Updating {tool} may fix this.";
    AiToolFailed { tool: String, error: String } = "ai_tool_failed" => "{tool} answered with an error: {error}";
    AiToolWorks { tool: String } = "ai_tool_works" => "It works: {tool} answered with your own sign-in.";

    // ------------------------------------------------------------ adding Posta to an assistant (assistant_setup.rs)
    McpMoveApp = "mcp_move_app" => "Move Posta to your Applications folder first, then open it from there.";
    McpNotIncluded = "mcp_not_included" => "This build of Posta doesn’t include the MCP server.";
    McpAppImage = "mcp_app_image" => "Posta can’t add itself from an AppImage. Set the assistant up by hand.";
    McpServerBroken { error: String } = "mcp_server_broken" => "Posta’s MCP server didn’t start, so nothing was changed: {error}";
    McpToolNotFound { tool: String } = "mcp_tool_not_found" => "Posta couldn’t find {tool} on this computer.";
    McpNotOurs { tool: String, command: String } = "mcp_not_ours" => "{tool} already has a server named posta that isn’t this app’s: {command}";
    McpCannotKeep { tool: String } = "mcp_cannot_keep" => "Posta can’t keep a copy of the posta entry {tool} has now, so it won’t replace it. Change it in {tool} by hand.";
    McpUnreadable { tool: String, error: String } = "mcp_unreadable" => "Posta couldn’t read the setup {tool} has now, so nothing was changed: {error}";
    McpFailed { tool: String, error: String } = "mcp_failed" => "{tool} didn’t make the change: {error}";
    McpEntryLost { tool: String, command: String, error: String } = "mcp_entry_lost" => "{tool} didn’t make the change, and the old posta entry could not be put back. It started {command}. {tool} said: {error}";

    // ------------------------------------------------------------ the posta command in a terminal (terminal_command.rs)
    CommandNotIncluded = "command_not_included" => "This build of Posta doesn’t include the posta command.";
    CommandAppImage = "command_app_image" => "An AppImage can’t add the posta command. Use the posta program from the separate command-line download.";
    CommandBroken { error: String } = "command_broken" => "The posta command didn’t start, so nothing was changed: {error}";
    CommandNotOurs { path: String } = "command_not_ours" => "There is already a command named posta that isn’t this app’s, so nothing was changed: {path}";
    CommandHidden { path: String } = "command_hidden" => "Another command named posta comes first, and Posta leaves it alone: {path}";
    CommandPackaged { path: String } = "command_packaged" => "The posta command was installed together with Posta, and goes when you uninstall it: {path}";
    CommandNoPassword = "command_no_password" => "No password was given, so nothing was changed.";
    CommandNeedsAdmin { place: String } = "command_needs_admin" => "Only an administrator can change {place}, so nothing was changed.";
    CommandFailed { error: String } = "command_failed" => "The posta command could not be changed: {error}";
    CommandAsksToAdd { place: String } = "command_asks_to_add" => "Posta wants to add the posta command to {place}.";
    CommandAsksToRemove { place: String } = "command_asks_to_remove" => "Posta wants to remove the posta command from {place}.";
}

impl Msg {
    /// "Other accounts can't <repost|reply|comment> on <platform> in Posta".
    pub fn others_cant(kind: crate::plugs::PlugKind, platform: impl AsRef<str>) -> Msg {
        use crate::plugs::PlugKind;
        let platform = platform.as_ref().to_string();
        match kind {
            PlugKind::Repost => Msg::OthersCantRepost { platform },
            PlugKind::Reply => Msg::OthersCantReply { platform },
            PlugKind::Comment => Msg::OthersCantComment { platform },
        }
    }

    /// "Posta can't <repost|reply|comment> automatically on <platform>".
    pub fn posta_cant(kind: crate::plugs::PlugKind, platform: impl AsRef<str>) -> Msg {
        use crate::plugs::PlugKind;
        let platform = platform.as_ref().to_string();
        match kind {
            PlugKind::Repost => Msg::PostaCantRepost { platform },
            PlugKind::Reply => Msg::PostaCantReply { platform },
            PlugKind::Comment => Msg::PostaCantComment { platform },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(kind: ParamKind, name: &str) -> String {
        match kind {
            ParamKind::Number => "7".into(),
            ParamKind::Text | ParamKind::Detail => format!("<{name}>"),
        }
    }

    #[test]
    fn codes_are_unique_and_well_formed() {
        let mut seen = std::collections::HashSet::new();
        for t in TEMPLATES {
            assert!(seen.insert(t.code), "code {} twice", t.code);
            assert!(
                t.code
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'),
                "code {}",
                t.code
            );
            let mut names: Vec<&str> = placeholders(t.english);
            let mut fields: Vec<&str> = t.params.iter().map(|(n, _)| *n).collect();
            names.sort();
            names.dedup();
            fields.sort();
            assert_eq!(names, fields, "{}: placeholders and fields", t.code);
        }
    }

    #[test]
    fn every_template_reads_back_into_its_code() {
        for t in TEMPLATES {
            let fields: Vec<(&'static str, String)> =
                t.params.iter().map(|(n, k)| (*n, sample(*k, n))).collect();
            let text = fill(t.english, &fields);
            let got =
                recognise(&text).unwrap_or_else(|| panic!("{} not recognised: {text}", t.code));
            assert_eq!(got.code, t.code, "{text}");
            for (n, k) in t.params {
                let want = match k {
                    ParamKind::Number => Value::from(7),
                    _ => Value::String(format!("<{n}>")),
                };
                assert_eq!(got.params.get(*n), Some(&want), "{}: {n}", t.code);
            }
            // As a sentence (errors capitalise the first letter).
            let s = crate::error::sentence(&text);
            assert_eq!(
                recognise(&s).map(|c| c.code),
                Some(t.code.to_string()),
                "{s}"
            );
        }
    }

    #[test]
    fn details_nest_and_other_text_stays() {
        let inner = Msg::NewerData.to_string();
        let outer = Msg::PlatformProblem {
            platform: "X".into(),
            detail: inner.as_str().into(),
        };
        let c = recognise(&outer.to_string()).unwrap();
        assert_eq!(c, outer.coded());
        assert_eq!(c.code, "platform_problem");
        assert_eq!(c.params["detail"]["code"], "newer_version");
        let plain = recognise("X: the platform said no").unwrap();
        assert_eq!(plain.params["detail"], "the platform said no");
        assert_eq!(recognise("Something the core never wrote"), None);
    }

    /// Texts written outside the enum (constants, error attributes) are the
    /// enum's English.
    #[test]
    fn constants_and_error_texts_are_the_templates() {
        use crate::providers::ProviderError;
        assert_eq!(crate::error::NEWER_DATA_MESSAGE, Msg::NewerData.to_string());
        assert_eq!(
            crate::Error::NewerData.to_string(),
            Msg::NewerData.to_string()
        );
        assert_eq!(
            crate::workspace::SCHEDULER_LOCK_LOST,
            Msg::SchedulerLockLost.to_string()
        );
        assert_eq!(
            crate::workspace::SCHEDULER_BUSY,
            Msg::SchedulerBusy.to_string()
        );
        let code = |e: ProviderError| recognise(&e.to_string()).map(|c| c.code);
        assert_eq!(
            code(ProviderError::RefreshToken).as_deref(),
            Some("sign_in_expired")
        );
        assert_eq!(
            code(ProviderError::Retryable("x".into())).as_deref(),
            Some("provider_temporary")
        );
        assert_eq!(
            code(ProviderError::Disconnected("x".into())).as_deref(),
            Some("provider_disconnected")
        );
        assert_eq!(
            code(ProviderError::Unknown("x".into())).as_deref(),
            Some("provider_unknown")
        );
    }

    /// Whole sentences as the core writes them, nested, with numbers and the
    /// platform's own words kept.
    #[test]
    fn real_sentences_are_read_back() {
        let hint = Msg::XLengthHint.to_string();
        let long = Msg::PostsTooLongHint {
            platform: "X".into(),
            max: 280,
            count: 312,
            hint: hint.as_str().into(),
        };
        let text = crate::error::sentence(
            &Msg::PlatformProblem {
                platform: "X".into(),
                detail: long.to_string().into(),
            }
            .to_string(),
        );
        let c = recognise(&text).unwrap();
        assert_eq!(c.code, "platform_problem");
        assert_eq!(c.params["detail"]["code"], "posts_too_long_hint");
        assert_eq!(c.params["detail"]["params"]["count"], 312);
        assert_eq!(
            c.params["detail"]["params"]["hint"]["code"],
            "x_length_hint"
        );

        // A rate limit refused by the platform: its words stay as they were.
        let text = Msg::RateLimitedPublish {
            detail: "Too Many Requests".into(),
        }
        .to_string();
        assert_eq!(
            text,
            "Too Many Requests. Nothing was published; try again later"
        );
        let c = recognise(&text).unwrap();
        assert_eq!(c.code, "rate_limited_publish");
        assert_eq!(c.params["detail"], "Too Many Requests");

        // A retry that gave up, around a lead-in that has its own number.
        let inner = Msg::RateLimitedOrServerError { status: 429 }.to_string();
        let text = Msg::RetriesExhausted {
            detail: inner.as_str().into(),
            status: 429,
            answer: "slow down".into(),
        }
        .to_string();
        let c = recognise(&text).unwrap();
        assert_eq!(c.code, "retries_exhausted");
        assert_eq!(c.params["detail"]["code"], "rate_limited_or_server_error");
        assert_eq!(c.params["answer"], "slow down");

        // Unsure whether it went out, inside the needs-review sentence.
        let text = crate::scheduler::needs_review_message(
            "Shop (X)",
            &Msg::ServerErrorUnknown {
                status: 502,
                answer: "Bad Gateway".into(),
            }
            .to_string(),
        );
        let c = recognise(&text).unwrap();
        assert_eq!(c.code, "needs_review");
        assert_eq!(c.params["channel"], "Shop (X)");
        assert_eq!(c.params["detail"]["code"], "server_error_unknown");

        // Statistics reasons with the platform's words after them.
        let text = Msg::StatsNeedPermissionSaid {
            permission: "read_insights".into(),
            platform: "Facebook Page".into(),
            answer: "(#10) Not enough permission. Try again.".into(),
        }
        .to_string();
        let c = recognise(&text).unwrap();
        assert_eq!(c.code, "stats_need_permission_said");
        assert_eq!(c.params["platform"], "Facebook Page");
    }

    /// `apps/desktop/tests/core-messages.json` is the list above; the app's
    /// tests check `en.json` against it.
    #[test]
    fn the_apps_list_of_codes_is_current() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../apps/desktop/tests/core-messages.json");
        let want = catalogue_json();
        if std::env::var_os("POSTA_WRITE_MESSAGES").is_some() {
            std::fs::write(&path, &want).unwrap();
        }
        let have = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(
            have.replace("\r\n", "\n") == want,
            "{} is out of date: run POSTA_WRITE_MESSAGES=1 cargo test -p posta-core messages",
            path.display()
        );
    }
}
