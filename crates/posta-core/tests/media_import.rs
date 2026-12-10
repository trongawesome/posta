//! Importing a file into the media library: regular files only, within the
//! size caps, read as a stream.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use posta_core::media;

/// A 1x1 PNG.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
];

/// Runs the import on another thread: a FIFO would block it forever.
fn import_within(src: PathBuf, media_dir: PathBuf, secs: u64) -> Option<posta_core::Result<()>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let r = media::import(&src, &media_dir, "m1").map(|_| ());
        let _ = tx.send(r);
    });
    rx.recv_timeout(Duration::from_secs(secs)).ok()
}

fn media_files(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .map(|d| {
            d.filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(unix)]
#[test]
fn a_fifo_is_refused_without_blocking() {
    let dir = tempfile::tempdir().unwrap();
    let fifo = dir.path().join("pipe.png");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap();
    assert!(made.success());
    let r = import_within(fifo, dir.path().join("media"), 5)
        .expect("importing a FIFO blocked instead of being refused");
    let e = r.unwrap_err().to_string();
    assert!(e.contains("not a regular file"), "{e}");
}

#[test]
fn a_file_over_the_cap_is_refused_before_it_is_read() {
    let dir = tempfile::tempdir().unwrap();
    let media_dir = dir.path().join("media");
    // A sparse file: a PNG header, then a size over the image cap.
    let big = dir.path().join("big.png");
    std::fs::write(&big, PNG).unwrap();
    let f = std::fs::OpenOptions::new().write(true).open(&big).unwrap();
    f.set_len(media::MAX_IMAGE_BYTES + 1).unwrap();
    drop(f);
    let r = import_within(big, media_dir.clone(), 20).expect("import did not finish");
    let e = r.unwrap_err().to_string();
    assert!(e.contains("MB"), "{e}");
    // Nothing is left behind.
    assert_eq!(media_files(&media_dir), Vec::<String>::new());
}

#[cfg(unix)]
#[test]
fn a_symlink_to_a_regular_file_is_read_and_a_directory_is_not() {
    let dir = tempfile::tempdir().unwrap();
    let media_dir = dir.path().join("media");
    let real = dir.path().join("real.png");
    std::fs::write(&real, PNG).unwrap();
    let link = dir.path().join("link.png");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let m = media::import(&link, &media_dir, "m1").unwrap();
    assert_eq!(m.mime, "image/png");
    assert_eq!(std::fs::read(&m.stored_path).unwrap(), PNG, "copied whole");
    let e = media::import(dir.path(), &media_dir, "m2")
        .map(|_| ())
        .expect_err("a directory is refused")
        .to_string();
    assert!(e.contains("not a regular file"), "{e}");
    // A file that is not an image or video is refused from its first bytes.
    let text = dir.path().join("notes.png");
    std::fs::write(&text, b"just some text").unwrap();
    assert!(media::import(&text, &media_dir, "m3").is_err());
    assert_eq!(media_files(&media_dir).len(), 1, "only the PNG is kept");
}
