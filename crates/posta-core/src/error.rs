//! Error types for the core library.
//!
//! Every message is a sentence a person can read in the app: it starts with a
//! capital letter and names what to do where that helps. [`Error::code`]
//! gives a stable machine-readable kind for fronts that want to react to one
//! (for example `media_host_required` -> "connect a storage bucket").

use serde::{Serialize, Serializer};

use crate::providers::ProviderError;

/// Errors returned by the `Posta` facade.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Could not find {0}. It may have been deleted.")]
    NotFound(String),
    #[error("{}", sentence(.0))]
    Invalid(String),
    #[error(transparent)]
    Provider(#[from] ProviderError),
    #[error("Database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("File error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Could not use the system keychain: {0}")]
    Secret(String),
    #[error("Unexpected data: {0}")]
    Json(#[from] serde_json::Error),
    /// The post has media a platform fetches by URL and no storage bucket is
    /// set up. Addition.
    #[error("{}", sentence(.0))]
    MediaHostRequired(String),
    /// A browser sign-in did not complete (timed out, cancelled, declined,
    /// wrong state). Addition.
    #[error("{}", sentence(.0))]
    Connect(String),
    /// The platform signs in through Posta's sign-in page (it refuses
    /// `http://` redirects) and that page is turned off (an explicitly empty
    /// address). The
    /// message names the platform. Addition.
    #[error("Sign-in for {0} needs Posta's sign-in page, which is not set up yet.")]
    SignInPageMissing(String),
    /// An AI request failed or can't be made (addition 0.10). `code` is
    /// `ai_no_key`, `ai_wrong_key`, `ai_no_credit`, `ai_rate_limited`,
    /// `ai_model_not_found`, `ai_offline`, `ai_busy`, `ai_bad_answer`,
    /// `ai_refused`, `ai_not_allowed` or `ai_failed`. Never contains a key.
    #[error("{message}")]
    Ai { code: &'static str, message: String },
    /// The database was changed by a newer Posta (it has schema steps this
    /// build does not know). Nothing is changed; the data stays as it is.
    #[error("{}", NEWER_DATA_MESSAGE)]
    NewerData,
}

/// What [`Error::NewerData`] says.
pub const NEWER_DATA_MESSAGE: &str =
    "This data was last opened by a newer version of Posta. Update Posta to continue.";

impl Error {
    /// The database stayed locked by another program past the busy timeout.
    pub fn is_busy(&self) -> bool {
        matches!(self, Error::Db(e) if crate::db::is_busy(e))
    }

    /// Stable kind of the error: `not_found`, `invalid`, `provider`,
    /// `database`, `file`, `keychain`, `data`, `media_host_required`,
    /// `connect`, `sign_in_page_missing`, `newer_version`. Provider errors report the provider kind instead
    /// (`provider_refresh_token`, `provider_bad_body`, ...).
    pub fn code(&self) -> &'static str {
        match self {
            Error::NotFound(_) => "not_found",
            Error::Invalid(_) => "invalid",
            Error::Provider(p) => p.code(),
            Error::Db(_) => "database",
            Error::Io(_) => "file",
            Error::Secret(_) => "keychain",
            Error::Json(_) => "data",
            Error::MediaHostRequired(_) => "media_host_required",
            Error::Connect(_) => "connect",
            Error::SignInPageMissing(_) => "sign_in_page_missing",
            Error::Ai { code, .. } => code,
            Error::NewerData => "newer_version",
        }
    }
}

/// Capitalizes the first letter, so messages written in lower case by
/// providers and validators read as sentences.
pub fn sentence(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// Errors serialize as their message so they can cross the Tauri boundary.
impl Serialize for Error {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
