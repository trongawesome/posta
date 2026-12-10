//! Media library: files are copied into `<data_dir>/media/`, the type is
//! sniffed from the first bytes (not the extension) and checked against an
//! allow-list, and image dimensions are read.
//!
//! Importing a file never reads it whole: the path is resolved (symbolic
//! links followed) and must be a regular file (not a device, FIFO or
//! socket), its size is checked against the cap for its type
//! ([`MAX_IMAGE_BYTES`], [`MAX_VIDEO_BYTES`]) before it is copied, and the
//! copy is streamed and stops at the cap.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};
use crate::messages::Msg;

/// Allowed types: (mime, file extension).
pub const ALLOWED: &[(&str, &str)] = &[
    ("image/jpeg", "jpg"),
    ("image/png", "png"),
    ("image/gif", "gif"),
    ("image/webp", "webp"),
    ("video/mp4", "mp4"),
];

/// File name extensions a file picker offers: the ones whose files can be
/// of an allowed type (`.m4v` files are MP4). The app's picker reads this
/// list from the core, so the two never disagree.
pub const PICKER_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "gif", "webp", "mp4", "m4v"];

/// Largest image taken into the library: the largest image Posta handles
/// anywhere (the same as [`crate::ai::MAX_AI_IMAGE_BYTES`]). Platform
/// limits are lower and are checked per post.
pub const MAX_IMAGE_BYTES: u64 = crate::ai::MAX_AI_IMAGE_BYTES;

/// Largest video taken into the library (1 GB). Platforms that take bigger
/// files exist, but publishing reads most uploads into memory, so this is
/// the most Posta handles safely; platform limits are checked per post.
pub const MAX_VIDEO_BYTES: u64 = 1024 * 1024 * 1024;

/// Bytes read to tell a file's type.
const SNIFF_BYTES: u64 = 8 * 1024;

/// The cap for a type ([`MAX_IMAGE_BYTES`] or [`MAX_VIDEO_BYTES`]).
pub fn max_bytes(mime: &str) -> u64 {
    if mime.starts_with("video/") {
        MAX_VIDEO_BYTES
    } else {
        MAX_IMAGE_BYTES
    }
}

fn mb(n: u64) -> u64 {
    n.div_ceil(1024 * 1024)
}

/// The sentence for a file over its cap.
pub fn too_large(mime: &str, size: u64) -> Error {
    let (size, max) = (mb(size), mb(max_bytes(mime)));
    if mime.starts_with("video/") {
        Msg::MediaTooLargeVideo { size, max }
    } else {
        Msg::MediaTooLargeImage { size, max }
    }
    .into()
}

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
            Msg::MediaUnsupportedType {
                mime: mime.to_string(),
            }
            .into()
        })
}

/// Opens `src` to read it: the path with symbolic links resolved must be a
/// regular file, checked before opening (so a FIFO or device is never
/// opened) and again on the opened file. Returns the file and its size.
pub fn open_regular_file(src: &Path) -> Result<(std::fs::File, u64)> {
    let unreadable = |e: std::io::Error| -> Error {
        Msg::MediaUnreadable {
            path: src.display().to_string(),
            error: e.to_string(),
        }
        .into()
    };
    let real = std::fs::canonicalize(src).map_err(unreadable)?;
    let meta = std::fs::metadata(&real).map_err(unreadable)?;
    if !meta.file_type().is_file() {
        return Err(not_a_file(src));
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // Never wait on a FIFO swapped in after the check above.
        opts.custom_flags(libc::O_NONBLOCK);
    }
    let file = opts.open(&real).map_err(unreadable)?;
    let meta = file.metadata().map_err(unreadable)?;
    if !meta.file_type().is_file() {
        return Err(not_a_file(src));
    }
    Ok((file, meta.len()))
}

fn not_a_file(src: &Path) -> Error {
    Msg::MediaNotAFile {
        path: src.display().to_string(),
    }
    .into()
}

/// Size and type of a regular file, from its first bytes, without reading
/// the rest.
pub fn inspect(src: &Path) -> Result<(u64, &'static str, &'static str)> {
    let (file, size) = open_regular_file(src)?;
    let mut head = Vec::new();
    file.take(SNIFF_BYTES)
        .read_to_end(&mut head)
        .map_err(|e| -> Error {
            Msg::MediaUnreadable {
                path: src.display().to_string(),
                error: e.to_string(),
            }
            .into()
        })?;
    let (mime, ext) = sniff(&head)?;
    Ok((size, mime, ext))
}

/// Copies `src` into `media_dir` as `<id>.<ext>`: type from the first
/// bytes, size checked against the cap first, copied in a stream.
pub fn import(src: &Path, media_dir: &Path, id: &str) -> Result<Imported> {
    let (file, size) = open_regular_file(src)?;
    let read_err = |e: std::io::Error| -> Error {
        Msg::MediaUnreadable {
            path: src.display().to_string(),
            error: e.to_string(),
        }
        .into()
    };
    let mut reader = std::io::BufReader::new(file);
    let mut head = Vec::new();
    (&mut reader)
        .take(SNIFF_BYTES)
        .read_to_end(&mut head)
        .map_err(read_err)?;
    let (mime, ext) = sniff(&head)?;
    let cap = max_bytes(mime);
    if size > cap {
        return Err(too_large(mime, size));
    }
    std::fs::create_dir_all(media_dir)?;
    let stored_path = media_dir.join(format!("{id}.{ext}"));
    let part = media_dir.join(format!(".{id}.{ext}.part"));
    let copied = (|| -> Result<u64> {
        let mut out = std::fs::File::create(&part)?;
        out.write_all(&head)?;
        // One byte more than the cap is allowed through, to notice a file
        // that grew after it was checked.
        let rest = cap + 1 - head.len() as u64;
        let n = std::io::copy(&mut (&mut reader).take(rest), &mut out).map_err(read_err)?;
        out.sync_all()?;
        Ok(head.len() as u64 + n)
    })();
    let fail = |e: Error| {
        let _ = std::fs::remove_file(&part);
        e
    };
    let total = copied.map_err(fail)?;
    if total > cap {
        return Err(fail(too_large(mime, total)));
    }
    let (width, height) = if mime.starts_with("image/") {
        image_size(&part, mime).map_err(fail)?
    } else {
        (None, None)
    };
    std::fs::rename(&part, &stored_path).map_err(|e| fail(e.into()))?;
    Ok(Imported {
        mime: mime.into(),
        size: total,
        width,
        height,
        stored_path,
    })
}

/// Reads an image's dimensions from its header.
fn image_size(path: &PathBuf, mime: &str) -> Result<(Option<u32>, Option<u32>)> {
    let reader = std::io::BufReader::new(std::fs::File::open(path)?);
    let reader = match image::ImageFormat::from_mime_type(mime) {
        Some(f) => image::ImageReader::with_format(reader, f),
        None => image::ImageReader::new(reader)
            .with_guessed_format()
            .map_err(Error::Io)?,
    };
    let (w, h) = reader.into_dimensions().map_err(|e| -> Error {
        Msg::ImageUnreadable {
            error: e.to_string(),
        }
        .into()
    })?;
    Ok((Some(w), Some(h)))
}

/// Stores `bytes` in `media_dir` as `<id>.<ext>` after the same checks.
pub fn import_bytes(bytes: &[u8], media_dir: &Path, id: &str) -> Result<Imported> {
    let (mime, ext) = sniff(bytes)?;
    if bytes.len() as u64 > max_bytes(mime) {
        return Err(too_large(mime, bytes.len() as u64));
    }
    let (width, height) = if mime.starts_with("image/") {
        let fmt = image::ImageFormat::from_mime_type(mime);
        let reader = match fmt {
            Some(f) => image::ImageReader::with_format(std::io::Cursor::new(bytes), f),
            None => image::ImageReader::new(std::io::Cursor::new(bytes))
                .with_guessed_format()
                .map_err(Error::Io)?,
        };
        let (w, h) = reader.into_dimensions().map_err(|e| -> Error {
            Msg::ImageUnreadable {
                error: e.to_string(),
            }
            .into()
        })?;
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
