//! Media library: files are copied into `<data_dir>/media/`, the type is
//! sniffed from the bytes (not the extension) and checked against an
//! allow-list, and image dimensions are read.

use std::path::Path;

use crate::error::{Error, Result};

/// Allowed types: (mime, file extension).
pub const ALLOWED: &[(&str, &str)] = &[
    ("image/jpeg", "jpg"),
    ("image/png", "png"),
    ("image/gif", "gif"),
    ("image/webp", "webp"),
    ("video/mp4", "mp4"),
];

pub struct Imported {
    pub mime: String,
    pub size: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub stored_path: std::path::PathBuf,
}

/// Sniffs the type of `bytes`. Returns (mime, extension) if allowed.
pub fn sniff(bytes: &[u8]) -> Result<(&'static str, &'static str)> {
    let kind = infer::get(bytes);
    let mime = kind
        .map(|k| k.mime_type())
        .unwrap_or("application/octet-stream");
    // `infer` reports some MP4 brands as video/quicktime or video/x-m4v.
    let mime = match mime {
        "video/x-m4v" => "video/mp4",
        m => m,
    };
    ALLOWED
        .iter()
        .find(|(m, _)| *m == mime)
        .copied()
        .ok_or_else(|| {
            Error::Invalid(format!(
                "unsupported file type {mime}; allowed: JPEG, PNG, GIF, WebP, MP4"
            ))
        })
}

/// Copies `src` into `media_dir` as `<id>.<ext>`.
pub fn import(src: &Path, media_dir: &Path, id: &str) -> Result<Imported> {
    let bytes = std::fs::read(src)
        .map_err(|e| Error::Invalid(format!("could not read {}: {e}", src.display())))?;
    import_bytes(&bytes, media_dir, id)
}

/// Stores `bytes` in `media_dir` as `<id>.<ext>` after the same checks.
pub fn import_bytes(bytes: &[u8], media_dir: &Path, id: &str) -> Result<Imported> {
    let (mime, ext) = sniff(bytes)?;
    let (width, height) = if mime.starts_with("image/") {
        let fmt = image::ImageFormat::from_mime_type(mime);
        let reader = match fmt {
            Some(f) => image::ImageReader::with_format(std::io::Cursor::new(bytes), f),
            None => image::ImageReader::new(std::io::Cursor::new(bytes))
                .with_guessed_format()
                .map_err(Error::Io)?,
        };
        let (w, h) = reader
            .into_dimensions()
            .map_err(|e| Error::Invalid(format!("could not read the image: {e}")))?;
        (Some(w), Some(h))
    } else {
        (None, None)
    };
    std::fs::create_dir_all(media_dir)?;
    let stored_path = media_dir.join(format!("{id}.{ext}"));
    std::fs::write(&stored_path, bytes)?;
    Ok(Imported {
        mime: mime.into(),
        size: bytes.len() as u64,
        width,
        height,
        stored_path,
    })
}
