//! Alt text and video covers per media item (additions 0.13).
//!
//! Like Postiz's `saveMediaInformation` (media.repository.ts:99), the alt
//! text and the cover are kept on the media library entry; a post takes a
//! copy of them (`MediaRef`) when it is saved, and the scheduler hands the
//! copy to the platform (`MediaFile.alt`, `thumbnail`, `thumbnail_ms`).
//!
//! What each platform receives, as Postiz sends it (or as Posta's provider
//! already did before 0.13):
//!
//! | Platform | Alt text | Video cover |
//! |---|---|---|
//! | Bluesky | images: `alt` (bluesky.provider.ts:452) | not sent: Postiz sends none |
//! | Mastodon | `description` on the upload (mastodon.provider.ts:201) | not sent: Postiz sends none |
//! | Instagram (both sign-ins) | images, not stories: `alt_text`, at most 1000 (instagram.provider.ts:94, 851) | single Reel: `cover_url` (a picture) or `thumb_offset`; carousel video: `thumb_offset` (instagram.provider.ts:831-846); stories: none |
//! | Threads | images and videos: `alt_text`, at most 1000 (Posta's threads.rs, Threads reference) | not sent |
//! | LinkedIn | images: `altText` (Posta's linkedin.rs) | not sent: Postiz sends none |
//! | TikTok | none | direct posts: `video_cover_timestamp_ms` (tiktok.provider.ts:607) |
//! | Pinterest | `alt_text` of the pin, from its first picture or its video, at most 500 | a picture (`cover_image_data`) or a second (`cover_image_key_frame_time`); no video in the test area |
//! | X, Facebook | not sent: Postiz sends none | not sent |

use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::Posta;
use crate::db::{self, MEDIA_COLS};
use crate::error::{Error, Result};
use crate::types::Media;

/// The longest alt text Posta accepts on any platform: platforms that state
/// no limit still get a bounded text.
pub const MAX_ALT_ANY: usize = 5000;

/// What one platform takes per media item.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaSupport {
    /// Provider id.
    pub provider: String,
    /// Alt text reaches the platform (for images; Threads also videos).
    pub alt_text: bool,
    /// The platform's stated limit, when one is known.
    pub alt_max: Option<usize>,
    /// A video frame can be chosen as the cover.
    pub cover_frame: bool,
    /// A picture can be chosen as the cover.
    pub cover_image: bool,
    /// A plain sentence on what the platform does with these.
    pub note: String,
}

/// What to change on a media item; `None` leaves it as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaDetailsInput {
    /// The alt text; blank removes it.
    #[serde(default)]
    pub alt: Option<String>,
    /// For a video: `Some(Some(id))` an image as the cover, `Some(None)`
    /// removes it.
    #[serde(default, with = "double_option")]
    pub thumbnail_id: Option<Option<String>>,
    /// For a video: `Some(Some(ms))` a frame, `Some(None)` removes it.
    #[serde(default, with = "double_option")]
    pub thumbnail_ms: Option<Option<u64>>,
}

mod double_option {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<T: Serialize, S: Serializer>(
        v: &Option<Option<T>>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        match v {
            None => s.serialize_none(),
            Some(inner) => inner.serialize(s),
        }
    }

    pub fn deserialize<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Option<Option<T>>, D::Error> {
        Ok(Some(Option::deserialize(d)?))
    }
}

/// The table above, per provider id.
pub fn media_support() -> Vec<MediaSupport> {
    let s = |provider: &str,
             alt_text: bool,
             alt_max: Option<usize>,
             cover_frame: bool,
             cover_image: bool,
             note: &str| MediaSupport {
        provider: provider.into(),
        alt_text,
        alt_max,
        cover_frame,
        cover_image,
        note: note.into(),
    };
    vec![
        s(
            "bluesky",
            true,
            None,
            false,
            false,
            "Alt text goes with pictures.",
        ),
        s(
            "mastodon",
            true,
            None,
            false,
            false,
            "Alt text goes with pictures and videos.",
        ),
        s(
            "instagram",
            true,
            Some(crate::providers::instagram::MAX_ALT),
            true,
            true,
            "Alt text goes with pictures, not stories. A video cover is used for Reels and carousel videos.",
        ),
        s(
            "instagram-facebook",
            true,
            Some(crate::providers::instagram::MAX_ALT),
            true,
            true,
            "Alt text goes with pictures, not stories. A video cover is used for Reels and carousel videos.",
        ),
        s(
            "instagram-unified",
            true,
            Some(crate::providers::instagram::MAX_ALT),
            true,
            true,
            "Alt text goes with pictures, not stories. A video cover is used for Reels and carousel videos.",
        ),
        s(
            "threads",
            true,
            Some(crate::providers::threads::MAX_ALT),
            false,
            false,
            "Alt text goes with pictures and videos.",
        ),
        s(
            "linkedin",
            true,
            None,
            false,
            false,
            "Alt text goes with pictures.",
        ),
        s(
            "tiktok",
            false,
            None,
            true,
            false,
            "TikTok takes a video frame as the cover when posting directly.",
        ),
        s(
            "youtube",
            false,
            None,
            false,
            true,
            "The cover picture is the video's thumbnail on YouTube.",
        ),
        s(
            "pinterest",
            true,
            Some(crate::providers::pinterest::MAX_ALT),
            true,
            true,
            "The pin takes the alt text of its first picture, or of its video.",
        ),
        s(
            "pinterest-sandbox",
            true,
            Some(crate::providers::pinterest::MAX_ALT),
            false,
            false,
            "The pin takes the alt text of its first picture.",
        ),
        s(
            "x",
            false,
            None,
            false,
            false,
            "Posta doesn't send alt text or covers to X yet.",
        ),
        s(
            "facebook",
            false,
            None,
            false,
            false,
            "Posta doesn't send alt text or covers to Facebook yet.",
        ),
    ]
}

impl Posta {
    /// Which platform takes alt text and video covers (see the table above).
    pub fn media_support(&self) -> Vec<MediaSupport> {
        media_support()
    }

    /// Sets a media item's alt text and video cover. Posts saved after this
    /// carry the new values; posts already saved keep their copy until they
    /// are saved again.
    pub async fn set_media_details(&self, id: &str, input: MediaDetailsInput) -> Result<Media> {
        let media = self.get_media(id).await?;
        let video = media.mime.starts_with("video/");
        let alt = match &input.alt {
            None => media.alt.clone(),
            Some(a) => {
                let a = a.trim();
                if a.chars().count() > MAX_ALT_ANY {
                    return Err(Error::Invalid(format!(
                        "alt text can be at most {MAX_ALT_ANY} characters"
                    )));
                }
                (!a.is_empty()).then(|| a.to_string())
            }
        };
        let thumbnail_id = match input.thumbnail_id {
            None => media.thumbnail_id.clone(),
            Some(None) => None,
            Some(Some(t)) => {
                if !video {
                    return Err(Error::Invalid("only a video can have a cover".into()));
                }
                if t == id {
                    return Err(Error::Invalid("a video can't be its own cover".into()));
                }
                let cover = self.get_media(&t).await?;
                if !matches!(cover.mime.as_str(), "image/jpeg" | "image/png") {
                    return Err(Error::Invalid(
                        "a video cover must be a JPEG or PNG picture".into(),
                    ));
                }
                Some(t)
            }
        };
        let thumbnail_ms = match input.thumbnail_ms {
            None => media.thumbnail_ms,
            Some(None) => None,
            Some(Some(ms)) => {
                if !video {
                    return Err(Error::Invalid("only a video can have a cover".into()));
                }
                Some(ms)
            }
        };
        self.db(|c| {
            c.execute(
                "UPDATE media SET alt = ?2, thumbnail_id = ?3, thumbnail_ms = ?4 WHERE id = ?1",
                params![id, alt, thumbnail_id, thumbnail_ms.map(|m| m as i64)],
            )?;
            Ok(())
        })?;
        self.changed();
        self.get_media(id).await
    }

    /// The chosen cover of a media item as the scheduler hands it to a
    /// provider: the picture, if its file is still there, and the frame.
    pub(crate) async fn media_thumbnail(
        &self,
        m: &crate::types::MediaRef,
    ) -> (Option<Box<crate::providers::MediaFile>>, Option<u64>) {
        let picture = match &m.thumbnail_id {
            Some(t) => self
                .db(|c| {
                    Ok(c.query_row(
                        &format!("SELECT {MEDIA_COLS} FROM media WHERE id = ?1"),
                        params![t],
                        db::media_row,
                    )?)
                })
                .ok()
                .filter(|x| std::path::Path::new(&x.path).exists())
                .map(|x| {
                    Box::new(crate::providers::MediaFile {
                        path: x.path.into(),
                        mime: x.mime,
                        width: x.width,
                        height: x.height,
                        ..Default::default()
                    })
                }),
            None => None,
        };
        (picture, m.thumbnail_ms)
    }
}
